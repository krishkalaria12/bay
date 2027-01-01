//! One sync chain: the sealed files of each of its scopes, under the names Bay's sync gives them. The relay can't read
//! them (each is AES-GCM sealed with a key only the chain's devices hold) nor tell what a scope is (its name is an
//! HMAC of it). It keeps the files, lists them and hands them back, as a shared folder would.
//!
//! Whoever writes first claims the chain with its auth secret (derived from the chain's key on each device); the chain
//! keeps only the secret's SHA-256, and every later request must carry the same secret.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use serde::Deserialize;
use serde_json::json;
use worker::*;

use crate::protocol::{self, Ids, MAX_FILE};
use crate::util;

/// A chain larger than this is full: a person's bookmarks, history and tabs, many times over.
pub const MAX_CHAIN: i64 = 512 * 1024 * 1024;

/// SQLite keeps a value of at most 2 MB: files are kept in parts this size.
const PART: usize = 1024 * 1024;

/// One read answers at most this many bytes of files; the rest come in the next.
const MAX_READ: i64 = 8 * 1024 * 1024;

/// Max IDs per batched `IN (...)` query: 1 scope + 64 IDs = 65 <= Cloudflare DO SQLite's 100 bind-parameter limit.
const SQL_CHUNK: usize = 64;

const VERSION_KEY: &str = "version";
const TOTAL_BYTES_KEY: &str = "total_bytes";

#[derive(Deserialize)]
struct HashRow {
    hash: String,
}

#[derive(Deserialize)]
struct IdRow {
    id: String,
}

#[derive(Deserialize)]
struct ValueRow {
    value: i64,
}

#[derive(Deserialize)]
struct SizeRow {
    size: i64,
}

#[derive(Deserialize)]
struct IdSizeRow {
    id: String,
    size: i64,
}

pub fn text(value: &str) -> SqlStorageValue {
    SqlStorageValue::String(value.to_owned())
}

fn placeholders(count: usize) -> String {
    debug_assert!(count > 0);
    let mut out = String::with_capacity(count * 2 - 1);
    for i in 0..count {
        if i > 0 {
            out.push(',');
        }
        out.push('?');
    }
    out
}

fn scope_and_ids(scope: &str, ids: &[&str]) -> Vec<SqlStorageValue> {
    let mut values = Vec::with_capacity(1 + ids.len());
    values.push(text(scope));
    values.extend(ids.iter().map(|id| text(id)));
    values
}

fn unique_ids(ids: &[String]) -> Vec<&str> {
    let mut seen = HashSet::with_capacity(ids.len());
    let mut unique = Vec::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id.as_str()) {
            unique.push(id.as_str());
        }
    }
    unique
}

/// Narrow SQL surface used by `Chain`'s hot paths so the exact SQL batching, parameter chunking,
/// `MAX_READ` accounting, and `total_bytes` cache can be unit-tested off-WASM.
trait ChainSql {
    fn exec_none(&self, query: &str, bindings: Option<Vec<SqlStorageValue>>) -> Result<usize>;
    fn query_i64_opt(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Option<i64>>;
    fn query_id_sizes(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Vec<(String, i64)>>;
    fn query_sizes(&self, query: &str, bindings: Option<Vec<SqlStorageValue>>) -> Result<Vec<i64>>;
    fn query_id_blobs(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Vec<(String, Vec<u8>)>>;
}

struct WorkerSql<'a>(&'a SqlStorage);

impl ChainSql for WorkerSql<'_> {
    fn exec_none(&self, query: &str, bindings: Option<Vec<SqlStorageValue>>) -> Result<usize> {
        Ok(self.0.exec(query, bindings)?.rows_written())
    }

    fn query_i64_opt(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Option<i64>> {
        Ok(self
            .0
            .exec(query, bindings)?
            .to_array::<ValueRow>()?
            .first()
            .map(|row| row.value))
    }

    fn query_id_sizes(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Vec<(String, i64)>> {
        Ok(self
            .0
            .exec(query, bindings)?
            .to_array::<IdSizeRow>()?
            .into_iter()
            .map(|row| (row.id, row.size))
            .collect())
    }

    fn query_sizes(&self, query: &str, bindings: Option<Vec<SqlStorageValue>>) -> Result<Vec<i64>> {
        Ok(self
            .0
            .exec(query, bindings)?
            .to_array::<SizeRow>()?
            .into_iter()
            .map(|row| row.size)
            .collect())
    }

    fn query_id_blobs(
        &self,
        query: &str,
        bindings: Option<Vec<SqlStorageValue>>,
    ) -> Result<Vec<(String, Vec<u8>)>> {
        let mut rows = Vec::new();
        for row in self.0.exec(query, bindings)?.raw() {
            let mut columns = row?.into_iter();
            if let (Some(SqlStorageValue::String(id)), Some(SqlStorageValue::Blob(part))) =
                (columns.next(), columns.next())
            {
                rows.push((id, part));
            }
        }
        Ok(rows)
    }
}

fn bump_version(sql: &impl ChainSql) -> Result<()> {
    sql.exec_none(
        "INSERT INTO meta (key, value) VALUES (?, 1) ON CONFLICT (key) DO UPDATE SET value = value + 1",
        Some(vec![text(VERSION_KEY)]),
    )?;
    Ok(())
}

/// Cached chain byte total in `meta`, lazily backfilled once from `files` for pre-existing DOs.
fn chain_size(sql: &impl ChainSql) -> Result<i64> {
    if let Some(total) = sql.query_i64_opt(
        "SELECT value FROM meta WHERE key = ?",
        Some(vec![text(TOTAL_BYTES_KEY)]),
    )? {
        return Ok(total);
    }

    let total = sql
        .query_i64_opt("SELECT COALESCE(SUM(size), 0) AS value FROM files", None)?
        .unwrap_or(0);
    sql.exec_none(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?, ?)",
        Some(vec![text(TOTAL_BYTES_KEY), SqlStorageValue::Integer(total)]),
    )?;
    Ok(total)
}

fn write_file(sql: &impl ChainSql, scope: &str, id: &str, data: &[u8], now_ms: i64) -> Result<()> {
    for (n, part) in data.chunks(PART).enumerate() {
        sql.exec_none(
            "INSERT OR REPLACE INTO parts (scope, id, n, data) VALUES (?, ?, ?, ?)",
            Some(vec![
                text(scope),
                text(id),
                SqlStorageValue::Integer(n as i64),
                SqlStorageValue::Blob(part.to_vec()),
            ]),
        )?;
    }

    let len = data.len() as i64;
    sql.exec_none(
        "INSERT INTO files (scope, id, size, at) VALUES (?, ?, ?, ?)",
        Some(vec![
            text(scope),
            text(id),
            SqlStorageValue::Integer(len),
            SqlStorageValue::Integer(now_ms),
        ]),
    )?;

    // If `total_bytes` is already cached in `meta`, keep it in sync in O(1); if absent (pre-backfill),
    // updating 0 rows leaves it absent so the next `chain_size` computes the exact SUM(size).
    sql.exec_none(
        "UPDATE meta SET value = value + ? WHERE key = ?",
        Some(vec![SqlStorageValue::Integer(len), text(TOTAL_BYTES_KEY)]),
    )?;

    bump_version(sql)
}

fn read_scope(sql: &impl ChainSql, scope: &str, ids: &[String]) -> Result<Vec<u8>> {
    let unique = unique_ids(ids);
    let mut sizes: HashMap<String, i64> = HashMap::with_capacity(unique.len());
    for chunk in unique.chunks(SQL_CHUNK) {
        let query = format!(
            "SELECT id, size FROM files WHERE scope = ? AND id IN ({})",
            placeholders(chunk.len())
        );
        for (id, size) in sql.query_id_sizes(&query, Some(scope_and_ids(scope, chunk)))? {
            sizes.insert(id, size);
        }
    }

    let mut selected: Vec<(&str, usize)> = Vec::with_capacity(ids.len());
    let mut missing = Vec::new();
    let mut later = Vec::new();
    let mut bytes: i64 = 0;

    for id in ids {
        let Some(&size) = sizes.get(id.as_str()) else {
            missing.push(id.clone());
            continue;
        };

        // Always at least one file, however large; then only while the answer stays under MAX_READ.
        if !selected.is_empty() && bytes + size > MAX_READ {
            later.push(id.clone());
            continue;
        }

        selected.push((id.as_str(), size as usize));
        bytes += size;
    }

    // Write the ReadAnswer wire format directly into one reserved response.
    // Keep SQL parts in their original allocations and release each file as
    // it is encoded. Base64's alphabet needs no JSON escaping.
    let capacity = selected
        .iter()
        .map(|(_, size)| size.div_ceil(3) * 4)
        .sum::<usize>()
        + ids.len() * (protocol::TAG_LEN + 32)
        + 64;
    let mut body = Vec::with_capacity(capacity);
    body.extend_from_slice(br#"{"files":["#);
    let mut encoded: HashMap<&str, std::ops::Range<usize>> = HashMap::new();
    let mut remaining = selected.as_slice();
    while !remaining.is_empty() {
        // Keep small files batched, but avoid materializing a full 8 MiB
        // result set when each row is itself a large blob.
        let mut count = 1;
        let mut size = remaining[0].1;
        while count < remaining.len().min(SQL_CHUNK) && size + remaining[count].1 <= PART {
            size += remaining[count].1;
            count += 1;
        }
        let (chunk, rest) = remaining.split_at(count);
        remaining = rest;
        let wanted: Vec<_> = chunk
            .iter()
            .map(|&(id, _)| id)
            .filter(|id| !encoded.contains_key(id))
            .collect();
        let mut raw_files: HashMap<String, Vec<Vec<u8>>> = HashMap::new();
        if !wanted.is_empty() {
            let query = format!(
                "SELECT id, data FROM parts WHERE scope = ? AND id IN ({}) ORDER BY id, n",
                placeholders(wanted.len())
            );
            for (id, part) in sql.query_id_blobs(&query, Some(scope_and_ids(scope, &wanted)))? {
                raw_files.entry(id).or_default().push(part);
            }
        }
        for &(id, size) in chunk {
            if !encoded.is_empty() {
                body.push(b',');
            }
            if let Some(range) = encoded.get(id) {
                body.extend_from_within(range.clone());
                continue;
            }
            let start = body.len();
            body.extend_from_slice(br#"{"id":"#);
            serde_json::to_writer(&mut body, id)?;
            body.extend_from_slice(br#","data":""#);
            let mut encoder = base64::write::EncoderWriter::new(
                &mut body,
                &base64::engine::general_purpose::STANDARD,
            );
            let mut left = size;
            for part in raw_files.remove(id).unwrap_or_default() {
                let n = left.min(part.len());
                encoder.write_all(&part[..n])?;
                left -= n;
            }
            // Preserve the old zero padding for an incomplete multipart file.
            if left != 0 {
                encoder.write_all(&vec![0; left])?;
            }
            encoder.finish()?;
            drop(encoder);
            body.extend_from_slice(br#""}"#);
            encoded.insert(id, start..body.len());
        }
    }
    body.extend_from_slice(br#"],"missing":"#);
    serde_json::to_writer(&mut body, &missing)?;
    body.extend_from_slice(br#","later":"#);
    serde_json::to_writer(&mut body, &later)?;
    body.push(b'}');
    Ok(body)
}

fn remove_scope(sql: &impl ChainSql, scope: &str, ids: &[String]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }

    let unique = unique_ids(ids);
    let mut removed = 0usize;
    let mut freed: i64 = 0;

    for chunk in unique.chunks(SQL_CHUNK) {
        let ph = placeholders(chunk.len());
        let deleted_sizes = sql.query_sizes(
            &format!("DELETE FROM files WHERE scope = ? AND id IN ({ph}) RETURNING size"),
            Some(scope_and_ids(scope, chunk)),
        )?;
        if !deleted_sizes.is_empty() {
            removed += deleted_sizes.len();
            freed += deleted_sizes.iter().sum::<i64>();
            sql.exec_none(
                &format!("DELETE FROM parts WHERE scope = ? AND id IN ({ph})"),
                Some(scope_and_ids(scope, chunk)),
            )?;
        }
    }

    if freed > 0 {
        sql.exec_none(
            "UPDATE meta SET value = MAX(0, value - ?) WHERE key = ?",
            Some(vec![SqlStorageValue::Integer(freed), text(TOTAL_BYTES_KEY)]),
        )?;
    }

    if removed > 0 {
        bump_version(sql)?;
    }

    Ok(())
}

#[durable_object]
pub struct Chain {
    state: State,
}

impl Chain {
    /// The tables; again after a deletion, which takes them with it.
    fn create_tables(&self) -> Result<()> {
        let sql = self.state.storage().sql();

        sql.exec("CREATE TABLE IF NOT EXISTS auth (id INTEGER PRIMARY KEY CHECK (id = 1), hash TEXT NOT NULL)", None)?;
        sql.exec(
            "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value INTEGER NOT NULL)",
            None,
        )?;
        sql.exec(
      "CREATE TABLE IF NOT EXISTS files (scope TEXT NOT NULL, id TEXT NOT NULL, size INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (scope, id))",
      None,
    )?;
        sql.exec(
      "CREATE TABLE IF NOT EXISTS parts (scope TEXT NOT NULL, id TEXT NOT NULL, n INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (scope, id, n))",
      None,
    )?;

        Ok(())
    }

    fn version(&self) -> Result<i64> {
        let rows = self
            .state
            .storage()
            .sql()
            .exec("SELECT value FROM meta WHERE key = 'version'", None)?
            .to_array::<ValueRow>()?;

        Ok(rows.first().map_or(0, |row| row.value))
    }

    fn size(&self) -> Result<i64> {
        let sql = self.state.storage().sql();
        chain_size(&WorkerSql(&sql))
    }

    fn owner(&self) -> Result<Option<String>> {
        Ok(self
            .state
            .storage()
            .sql()
            .exec("SELECT hash FROM auth", None)?
            .to_array::<HashRow>()?
            .into_iter()
            .next()
            .map(|row| row.hash))
    }

    fn authorized(&self, hash: &str) -> Result<bool> {
        Ok(self
            .owner()?
            .is_none_or(|owner| protocol::same_digest(&owner, hash)))
    }

    fn contains(&self, scope: &str, id: &str) -> Result<bool> {
        Ok(!self
            .state
            .storage()
            .sql()
            .exec(
                "SELECT id FROM files WHERE scope = ? AND id = ?",
                Some(vec![text(scope), text(id)]),
            )?
            .to_array::<IdRow>()?
            .is_empty())
    }

    /// A new file's bytes, in parts. The caller checks its name and quota immediately before this synchronous write.
    fn write(&self, scope: &str, id: &str, data: &[u8]) -> Result<()> {
        let sql = self.state.storage().sql();
        write_file(
            &WorkerSql(&sql),
            scope,
            id,
            data,
            Date::now().as_millis() as i64,
        )
    }

    fn read(&self, scope: &str, ids: &[String]) -> Result<Vec<u8>> {
        let sql = self.state.storage().sql();
        read_scope(&WorkerSql(&sql), scope, ids)
    }

    fn remove(&self, scope: &str, ids: &[String]) -> Result<()> {
        let sql = self.state.storage().sql();
        remove_scope(&WorkerSql(&sql), scope, ids)
    }
}

impl DurableObject for Chain {
    fn new(state: State, _env: Env) -> Self {
        let chain = Self { state };

        let _ = chain.create_tables();

        chain
    }

    async fn fetch(&self, mut request: Request) -> Result<Response> {
        let path = request.path();
        let rest: Vec<&str> = path.split('/').skip(4).collect();
        let header = request.headers().get("authorization")?;

        let Some(secret) = protocol::bearer(header.as_deref()) else {
            return util::fail(401, "auth", None);
        };

        if !protocol::is_secret(secret) {
            return util::fail(401, "auth", None);
        }

        let hash = protocol::sha256_hex(secret);
        let claimed = self.owner()?;

        if let Some(claimed) = &claimed
            && !protocol::same_digest(claimed, &hash)
        {
            return util::fail(403, "auth", None);
        }

        // GET /v1/chains/{chain}: whether it exists, how much it holds, and a version that changes with every write.
        if rest.is_empty() && request.method() == Method::Get {
            if claimed.is_none() {
                return util::fail(404, "none", None);
            }

            return util::json(&json!({ "version": self.version()?, "size": self.size()? }));
        }

        // DELETE /v1/chains/{chain}: every file and the claim, so the chain can start again.
        if rest.is_empty() && request.method() == Method::Delete {
            if claimed.is_some() {
                self.state.storage().delete_all().await?;
                self.create_tables()?;
            }

            return util::empty();
        }

        let Some(scope) = rest.get(1).filter(|scope| protocol::is_tag(scope)) else {
            return util::fail(404, "not-found", None);
        };

        if rest.first() != Some(&"scopes") {
            return util::fail(404, "not-found", None);
        }

        // GET …/scopes/{scope}: the scope's file names.
        if rest.len() == 2 && request.method() == Method::Get {
            let ids: Vec<String> = self
                .state
                .storage()
                .sql()
                .exec(
                    "SELECT id FROM files WHERE scope = ? ORDER BY id",
                    Some(vec![text(scope)]),
                )?
                .to_array::<IdRow>()?
                .into_iter()
                .map(|row| row.id)
                .collect();
            let version = if claimed.is_some() {
                self.version()?
            } else {
                0
            };

            return util::json(&json!({ "ids": ids, "version": version }));
        }

        // POST …/scopes/{scope}/read {ids}: the files, base64, up to MAX_READ bytes; `later` names the rest.
        if rest.len() == 3 && rest[2] == "read" && request.method() == Method::Post {
            let body = match util::read_body::<Ids>(&mut request, protocol::MAX_IDS_BODY).await {
                Ok(body) if body.valid() => body,
                Ok(_) => return util::fail(400, "bad", Some("ids")),
                Err(error) => return error.response(Some("ids")),
            };

            if !self.authorized(&hash)? {
                return util::fail(403, "auth", None);
            }
            let response = Response::from_bytes(self.read(scope, &body.ids)?)?;
            response.headers().set("content-type", "application/json")?;
            return Ok(response);
        }

        // POST …/scopes/{scope}/remove {ids}
        if rest.len() == 3 && rest[2] == "remove" && request.method() == Method::Post {
            let body = match util::read_body::<Ids>(&mut request, protocol::MAX_IDS_BODY).await {
                Ok(body) if body.valid() => body,
                Ok(_) => return util::fail(400, "bad", Some("ids")),
                Err(error) => return error.response(Some("ids")),
            };

            if !self.authorized(&hash)? {
                return util::fail(403, "auth", None);
            }
            self.remove(scope, &body.ids)?;

            return util::empty();
        }

        // PUT …/scopes/{scope}/files/{id}: a sealed file. A file's name is random and its contents never change, so
        // writing a name that's there already (a retry) keeps the first.
        if rest.len() == 4
            && rest[2] == "files"
            && protocol::is_tag(rest[3])
            && request.method() == Method::Put
        {
            let data = match util::read_bytes(&mut request, MAX_FILE).await {
                Ok(data) => data,
                Err(error) => return error.response(None),
            };

            // Reading the body yields to other requests, which can claim or delete and reclaim this chain.
            let claimed = self.owner()?;
            if claimed
                .as_ref()
                .is_some_and(|owner| !protocol::same_digest(owner, &hash))
            {
                return util::fail(403, "auth", None);
            }

            if data.is_empty() {
                return util::fail(400, "bad", Some("empty"));
            }

            // An immutable name is an idempotent success even when the chain has no space for a new file.
            if self.contains(scope, rest[3])? {
                return util::empty();
            }

            if self.size()? + data.len() as i64 > MAX_CHAIN {
                return util::fail(413, "full", None);
            }

            if claimed.is_none() {
                self.state.storage().sql().exec(
                    "INSERT INTO auth (id, hash) VALUES (1, ?)",
                    Some(vec![text(&hash)]),
                )?;
            }

            self.write(scope, rest[3], &data)?;

            return util::empty();
        }

        util::fail(404, "not-found", None)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    use super::*;

    const DO_MAX_BIND_PARAMS: usize = 100;

    #[derive(Default)]
    struct MockDb {
        meta: BTreeMap<String, i64>,
        files: BTreeMap<(String, String), i64>,
        parts: BTreeMap<(String, String, i64), Vec<u8>>,
        queries: usize,
        full_table_scans: usize,
        max_params_seen: usize,
    }

    #[derive(Default)]
    struct MockSql {
        db: RefCell<MockDb>,
    }

    impl MockSql {
        fn reset_counters(&self) {
            let mut db = self.db.borrow_mut();
            db.queries = 0;
            db.full_table_scans = 0;
        }

        fn queries(&self) -> usize {
            self.db.borrow().queries
        }

        fn full_table_scans(&self) -> usize {
            self.db.borrow().full_table_scans
        }

        fn max_params_seen(&self) -> usize {
            self.db.borrow().max_params_seen
        }

        fn record(&self, query: &str, bindings: &Option<Vec<SqlStorageValue>>) {
            let count = bindings.as_ref().map_or(0, Vec::len);
            let placeholders = query.bytes().filter(|&b| b == b'?').count();
            assert_eq!(
                placeholders, count,
                "placeholder mismatch for query: {query}"
            );
            assert!(
                count <= DO_MAX_BIND_PARAMS,
                "exceeded Cloudflare DO 100 bind param limit ({count}) for query: {query}"
            );
            let mut db = self.db.borrow_mut();
            db.queries += 1;
            db.max_params_seen = db.max_params_seen.max(count);
        }
    }

    fn as_str(v: &SqlStorageValue) -> &str {
        match v {
            SqlStorageValue::String(s) => s.as_str(),
            other => panic!("expected String, got {other:?}"),
        }
    }

    fn as_i64(v: &SqlStorageValue) -> i64 {
        match v {
            SqlStorageValue::Integer(n) => *n,
            other => panic!("expected Integer, got {other:?}"),
        }
    }

    fn as_blob(v: &SqlStorageValue) -> Vec<u8> {
        match v {
            SqlStorageValue::Blob(b) => b.clone(),
            other => panic!("expected Blob, got {other:?}"),
        }
    }

    impl ChainSql for MockSql {
        fn exec_none(&self, query: &str, bindings: Option<Vec<SqlStorageValue>>) -> Result<usize> {
            self.record(query, &bindings);
            let args = bindings.unwrap_or_default();
            let mut db = self.db.borrow_mut();
            if query.starts_with("INSERT OR REPLACE INTO parts ") {
                let key = (
                    as_str(&args[0]).to_owned(),
                    as_str(&args[1]).to_owned(),
                    as_i64(&args[2]),
                );
                db.parts.insert(key, as_blob(&args[3]));
                Ok(1)
            } else if query.starts_with("INSERT INTO files ") {
                let key = (as_str(&args[0]).to_owned(), as_str(&args[1]).to_owned());
                assert!(
                    !db.files.contains_key(&key),
                    "duplicate primary key in files: {key:?}"
                );
                db.files.insert(key, as_i64(&args[2]));
                Ok(1)
            } else if query.starts_with("INSERT OR REPLACE INTO meta ") {
                db.meta
                    .insert(as_str(&args[0]).to_owned(), as_i64(&args[1]));
                Ok(1)
            } else if query.starts_with("INSERT INTO meta (key, value) VALUES (?, 1) ON CONFLICT") {
                *db.meta.entry(as_str(&args[0]).to_owned()).or_insert(0) += 1;
                Ok(1)
            } else if query.starts_with("UPDATE meta SET value = value + ? WHERE key = ?") {
                let delta = as_i64(&args[0]);
                let key = as_str(&args[1]);
                if let Some(slot) = db.meta.get_mut(key) {
                    *slot += delta;
                    Ok(1)
                } else {
                    Ok(0)
                }
            } else if query.starts_with("UPDATE meta SET value = MAX(0, value - ?) WHERE key = ?") {
                let delta = as_i64(&args[0]);
                let key = as_str(&args[1]);
                if let Some(slot) = db.meta.get_mut(key) {
                    *slot = (*slot - delta).max(0);
                    Ok(1)
                } else {
                    Ok(0)
                }
            } else if query.starts_with("DELETE FROM parts WHERE scope = ? AND id IN (") {
                let scope = as_str(&args[0]);
                let ids: HashSet<&str> = args[1..].iter().map(as_str).collect();
                let before = db.parts.len();
                db.parts
                    .retain(|(s, id, _), _| !(s == scope && ids.contains(id.as_str())));
                Ok(before - db.parts.len())
            } else {
                panic!("unexpected exec_none SQL: {query}");
            }
        }

        fn query_i64_opt(
            &self,
            query: &str,
            bindings: Option<Vec<SqlStorageValue>>,
        ) -> Result<Option<i64>> {
            self.record(query, &bindings);
            let args = bindings.unwrap_or_default();
            let mut db = self.db.borrow_mut();
            if query == "SELECT value FROM meta WHERE key = ?" {
                Ok(db.meta.get(as_str(&args[0])).copied())
            } else if query == "SELECT COALESCE(SUM(size), 0) AS value FROM files" {
                db.full_table_scans += 1;
                Ok(Some(db.files.values().copied().sum()))
            } else {
                panic!("unexpected query_i64_opt SQL: {query}");
            }
        }

        fn query_id_sizes(
            &self,
            query: &str,
            bindings: Option<Vec<SqlStorageValue>>,
        ) -> Result<Vec<(String, i64)>> {
            self.record(query, &bindings);
            assert!(query.starts_with("SELECT id, size FROM files WHERE scope = ? AND id IN ("));
            let args = bindings.unwrap_or_default();
            let scope = as_str(&args[0]);
            let ids: HashSet<&str> = args[1..].iter().map(as_str).collect();
            let db = self.db.borrow();
            Ok(db
                .files
                .iter()
                .filter(|((s, id), _)| s == scope && ids.contains(id.as_str()))
                .map(|((_, id), &size)| (id.clone(), size))
                .collect())
        }

        fn query_sizes(
            &self,
            query: &str,
            bindings: Option<Vec<SqlStorageValue>>,
        ) -> Result<Vec<i64>> {
            self.record(query, &bindings);
            assert!(
                query.starts_with("DELETE FROM files WHERE scope = ? AND id IN (")
                    && query.ends_with(") RETURNING size")
            );
            let args = bindings.unwrap_or_default();
            let scope = as_str(&args[0]);
            let ids: HashSet<&str> = args[1..].iter().map(as_str).collect();
            let mut db = self.db.borrow_mut();
            let to_delete: Vec<(String, String)> = db
                .files
                .keys()
                .filter(|(s, id)| s == scope && ids.contains(id.as_str()))
                .cloned()
                .collect();
            let mut sizes = Vec::with_capacity(to_delete.len());
            for key in to_delete {
                if let Some(size) = db.files.remove(&key) {
                    sizes.push(size);
                }
            }
            Ok(sizes)
        }

        fn query_id_blobs(
            &self,
            query: &str,
            bindings: Option<Vec<SqlStorageValue>>,
        ) -> Result<Vec<(String, Vec<u8>)>> {
            self.record(query, &bindings);
            assert!(
                query.starts_with("SELECT id, data FROM parts WHERE scope = ? AND id IN (")
                    && query.ends_with(") ORDER BY id, n")
            );
            let args = bindings.unwrap_or_default();
            let scope = as_str(&args[0]);
            let ids: HashSet<&str> = args[1..].iter().map(as_str).collect();
            let db = self.db.borrow();
            // BTreeMap<(scope, id, n), data> iterates in exact (scope, id, n) order.
            Ok(db
                .parts
                .iter()
                .filter(|((s, id, _), _)| s == scope && ids.contains(id.as_str()))
                .map(|((_, id, _), data)| (id.clone(), data.clone()))
                .collect())
        }
    }

    fn decoded(sql: &MockSql, scope: &str, ids: &[String]) -> Result<protocol::ReadAnswer> {
        Ok(serde_json::from_slice(&read_scope(sql, scope, ids)?)?)
    }

    fn tag(n: usize) -> String {
        format!("file{n:022}")
    }

    #[test]
    fn read_and_remove_500_files_batch_sql_queries() {
        let sql = MockSql::default();
        assert_eq!(chain_size(&sql).unwrap(), 0);

        // Seed 500 files in scope-a + 1 untouched file in scope-b.
        let mut ids = Vec::with_capacity(500);
        for i in 0..500 {
            let id = tag(i);
            let payload = format!("payload-{i:04}").into_bytes();
            write_file(&sql, "scope-a", &id, &payload, i as i64).unwrap();
            ids.push(id);
        }
        write_file(&sql, "scope-b", &tag(999), b"keep-other-scope", 999).unwrap();

        // Request in reverse order to prove exact caller order is preserved across chunks.
        let requested: Vec<String> = ids.iter().rev().cloned().collect();
        sql.reset_counters();
        let answer = decoded(&sql, "scope-a", &requested).unwrap();
        let read_queries = sql.queries();

        assert_eq!(answer.files.len(), 500);
        assert!(answer.missing.is_empty());
        assert!(answer.later.is_empty());
        for (idx, file) in answer.files.iter().enumerate() {
            let orig = 499 - idx;
            assert_eq!(file.id, tag(orig));
            assert_eq!(
                STANDARD.decode(&file.data).unwrap(),
                format!("payload-{orig:04}").as_bytes()
            );
        }
        // 500 IDs / 64 per chunk = 8 SELECT files + 8 SELECT parts = 16 queries (down from 1,000!).
        assert_eq!(read_queries, 16);
        assert!(sql.max_params_seen() <= 65);

        // Remove all 500 files in one call.
        sql.reset_counters();
        remove_scope(&sql, "scope-a", &ids).unwrap();
        let remove_queries = sql.queries();

        // 8 DELETE files RETURNING size + 8 DELETE parts + 1 total_bytes UPDATE + 1 version bump = 18 queries (down from 1,001!).
        assert_eq!(remove_queries, 18);
        assert_eq!(sql.full_table_scans(), 0);
        assert_eq!(chain_size(&sql).unwrap(), b"keep-other-scope".len() as i64);
        assert_eq!(sql.full_table_scans(), 0);

        // Scope-b remained intact, scope-a is empty.
        let leftover = decoded(&sql, "scope-b", &[tag(999)]).unwrap();
        assert_eq!(leftover.files.len(), 1);
        assert_eq!(
            STANDARD.decode(&leftover.files[0].data).unwrap(),
            b"keep-other-scope"
        );
        let gone = decoded(&sql, "scope-a", &ids).unwrap();
        assert!(gone.files.is_empty());
        assert_eq!(gone.missing.len(), 500);
        // Only 8 size lookups (0 parts queries because nothing existed).
        assert_eq!(sql.db.borrow().parts.len(), 1);
    }

    #[test]
    fn read_preserves_max_read_budget_missing_later_multipart_and_duplicates() {
        let sql = MockSql::default();
        let five_mb: Vec<u8> = (0..(5 * 1024 * 1024)).map(|i| (i % 251) as u8).collect();
        let four_mb = vec![0x44u8; 4 * 1024 * 1024];
        let two_mb_a: Vec<u8> = (0..(2 * 1024 * 1024)).map(|i| (i % 199) as u8).collect();
        let two_mb_b = vec![0x22u8; 2 * 1024 * 1024];

        write_file(&sql, "s", &tag(1), &five_mb, 1).unwrap();
        write_file(&sql, "s", &tag(2), &four_mb, 2).unwrap();
        write_file(&sql, "s", &tag(3), &two_mb_a, 3).unwrap();
        write_file(&sql, "s", &tag(4), &two_mb_b, 4).unwrap();

        // 5 MB fits; missing1 -> missing; 4 MB overflows 8 MB -> later;
        // 2 MB_a fits (5 + 2 = 7 <= 8); missing2 -> missing; 2 MB_b overflows (7 + 2 > 8) -> later.
        let req = vec![tag(1), tag(91), tag(2), tag(3), tag(92), tag(4)];
        let ans = decoded(&sql, "s", &req).unwrap();
        assert_eq!(
            ans.files.iter().map(|f| f.id.clone()).collect::<Vec<_>>(),
            vec![tag(1), tag(3)]
        );
        assert_eq!(STANDARD.decode(&ans.files[0].data).unwrap(), five_mb);
        assert_eq!(STANDARD.decode(&ans.files[1].data).unwrap(), two_mb_a);
        assert_eq!(ans.missing, vec![tag(91), tag(92)]);
        assert_eq!(ans.later, vec![tag(2), tag(4)]);

        let duplicates = decoded(&sql, "s", &[tag(3), tag(4), tag(3)]).unwrap();
        assert_eq!(duplicates.files.len(), 3);
        assert_eq!(duplicates.files[0], duplicates.files[2]);
        assert_eq!(
            STANDARD.decode(&duplicates.files[1].data).unwrap(),
            two_mb_b
        );

        // Empty read executes 0 queries.
        sql.reset_counters();
        let empty = decoded(&sql, "s", &[]).unwrap();
        assert_eq!(empty, protocol::ReadAnswer::default());
        assert_eq!(sql.queries(), 0);

        // Always at least one file even if larger than MAX_READ (simulate a 9 MB file).
        let nine_mb = vec![0x99u8; 9 * 1024 * 1024];
        write_file(&sql, "big", &tag(10), &nine_mb, 10).unwrap();
        write_file(&sql, "big", &tag(11), b"tiny", 11).unwrap();
        let big_ans = decoded(&sql, "big", &[tag(10), tag(11)]).unwrap();
        assert_eq!(big_ans.files.len(), 1);
        assert_eq!(big_ans.files[0].id, tag(10));
        assert_eq!(
            STANDARD.decode(&big_ans.files[0].data).unwrap().len(),
            nine_mb.len()
        );
        assert_eq!(big_ans.later, vec![tag(11)]);
    }

    #[test]
    fn total_bytes_cache_handles_legacy_backfill_writes_and_removes() {
        let sql = MockSql::default();
        // Simulate a legacy Durable Object database with pre-existing files and NO `total_bytes` in `meta`.
        {
            let mut db = sql.db.borrow_mut();
            db.files.insert(("s".into(), tag(1)), 1_000);
            db.parts.insert(("s".into(), tag(1), 0), vec![1u8; 1_000]);
            db.files.insert(("s".into(), tag(2)), 2_500);
            db.parts.insert(("s".into(), tag(2), 0), vec![2u8; 2_500]);
        }

        // Write before first `chain_size` must not poison the uninitialized cache.
        write_file(&sql, "s", &tag(3), &[3u8; 500], 3).unwrap();
        assert!(!sql.db.borrow().meta.contains_key(TOTAL_BYTES_KEY));

        // First `chain_size` does exactly 1 lazy SUM(size) backfill and caches 4,000.
        assert_eq!(chain_size(&sql).unwrap(), 4_000);
        assert_eq!(sql.full_table_scans(), 1);

        // Subsequent reads and writes stay O(1) with 0 full-table scans.
        assert_eq!(chain_size(&sql).unwrap(), 4_000);
        write_file(&sql, "s", &tag(4), &[4u8; 750], 4).unwrap();
        assert_eq!(chain_size(&sql).unwrap(), 4_750);
        assert_eq!(sql.full_table_scans(), 1);

        // Removing duplicates + missing IDs subtracts each deleted file's size exactly once.
        remove_scope(&sql, "s", &[tag(2), tag(2), tag(99)]).unwrap();
        assert_eq!(chain_size(&sql).unwrap(), 2_250);
        assert_eq!(sql.full_table_scans(), 1);
        assert_eq!(sql.db.borrow().meta.get(VERSION_KEY).copied(), Some(3));
    }
}
