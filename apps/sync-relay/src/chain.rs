//! One sync chain: the sealed files of each of its scopes, under the names Bay's sync gives them. The relay can't read
//! them (each is AES-GCM sealed with a key only the chain's devices hold) nor tell what a scope is (its name is an
//! HMAC of it). It keeps the files, lists them and hands them back, as a shared folder would.
//!
//! Whoever writes first claims the chain with its auth secret (derived from the chain's key on each device); the chain
//! keeps only the secret's SHA-256, and every later request must carry the same secret.

use serde::Deserialize;
use serde_json::json;
use worker::*;

use crate::protocol::{self, Ids};
use crate::util;

/// A file larger than this isn't a sync file: snapshots of 90 days of history stay well under it.
pub const MAX_FILE: usize = 8 * 1024 * 1024;

/// A chain larger than this is full: a person's bookmarks, history and tabs, many times over.
pub const MAX_CHAIN: i64 = 512 * 1024 * 1024;

/// SQLite keeps a value of at most 2 MB: files are kept in parts this size.
const PART: usize = 1024 * 1024;

/// One read answers at most this many bytes of files; the rest come in the next.
const MAX_READ: i64 = 8 * 1024 * 1024;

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
struct TotalRow {
    total: Option<i64>,
}

pub fn params(values: Vec<SqlStorageValue>) -> Option<Vec<SqlStorageValue>> {
    Some(values)
}

pub fn text(value: &str) -> SqlStorageValue {
    SqlStorageValue::String(value.to_owned())
}

#[durable_object]
pub struct Chain {
    state: State,
    #[allow(dead_code)]
    env: Env,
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

    fn bump(&self) -> Result<()> {
        self.state.storage().sql().exec(
      "INSERT INTO meta (key, value) VALUES ('version', 1) ON CONFLICT (key) DO UPDATE SET value = value + 1",
      None,
    )?;

        Ok(())
    }

    fn size(&self) -> Result<i64> {
        let row = self
            .state
            .storage()
            .sql()
            .exec("SELECT SUM(size) AS total FROM files", None)?
            .one::<TotalRow>()?;

        Ok(row.total.unwrap_or(0))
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
                params(vec![text(scope), text(id)]),
            )?
            .to_array::<IdRow>()?
            .is_empty())
    }

    /// A new file's bytes, in parts. The caller checks its name and quota immediately before this synchronous write.
    fn write(&self, scope: &str, id: &str, data: &[u8]) -> Result<()> {
        let sql = self.state.storage().sql();

        for (n, part) in data.chunks(PART).enumerate() {
            sql.exec(
                "INSERT OR REPLACE INTO parts (scope, id, n, data) VALUES (?, ?, ?, ?)",
                params(vec![
                    text(scope),
                    text(id),
                    SqlStorageValue::Integer(n as i64),
                    SqlStorageValue::Blob(part.to_vec()),
                ]),
            )?;
        }

        sql.exec(
            "INSERT INTO files (scope, id, size, at) VALUES (?, ?, ?, ?)",
            params(vec![
                text(scope),
                text(id),
                SqlStorageValue::Integer(data.len() as i64),
                SqlStorageValue::Integer(Date::now().as_millis() as i64),
            ]),
        )?;

        self.bump()
    }

    fn read(&self, scope: &str, ids: &[String]) -> Result<protocol::ReadAnswer> {
        let sql = self.state.storage().sql();
        let mut files = Vec::with_capacity(ids.len());
        let mut missing = Vec::new();
        let mut later = Vec::new();
        let mut bytes: i64 = 0;

        for id in ids {
            let size = sql
                .exec(
                    "SELECT size FROM files WHERE scope = ? AND id = ?",
                    params(vec![text(scope), text(id)]),
                )?
                .to_array::<SizeRow>()?
                .first()
                .map(|row| row.size);

            let Some(size) = size else {
                missing.push(id.clone());
                continue;
            };

            // Always at least one file, however large; then only while the answer stays under MAX_READ.
            if !files.is_empty() && bytes + size > MAX_READ {
                later.push(id.clone());
                continue;
            }

            let mut data = vec![0u8; size as usize];
            let mut at = 0usize;

            for row in sql
                .exec(
                    "SELECT data FROM parts WHERE scope = ? AND id = ? ORDER BY n",
                    params(vec![text(scope), text(id)]),
                )?
                .raw()
            {
                let columns = row?;

                if let Some(SqlStorageValue::Blob(part)) = columns.first() {
                    data[at..at + part.len()].copy_from_slice(part);
                    at += part.len();
                }
            }

            files.push(protocol::ReadFile {
                id: id.clone(),
                data: protocol::base64(&data),
            });
            bytes += size;
        }

        Ok(protocol::ReadAnswer {
            files,
            missing,
            later,
        })
    }

    fn remove(&self, scope: &str, ids: &[String]) -> Result<()> {
        let sql = self.state.storage().sql();
        let mut removed = 0;

        for id in ids {
            removed += sql
                .exec(
                    "DELETE FROM files WHERE scope = ? AND id = ?",
                    params(vec![text(scope), text(id)]),
                )?
                .rows_written();
            sql.exec(
                "DELETE FROM parts WHERE scope = ? AND id = ?",
                params(vec![text(scope), text(id)]),
            )?;
        }

        if removed > 0 {
            self.bump()?;
        }

        Ok(())
    }
}

impl DurableObject for Chain {
    fn new(state: State, env: Env) -> Self {
        let chain = Self { state, env };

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
                    params(vec![text(scope)]),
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
            return util::json(&self.read(scope, &body.ids)?);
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
                    params(vec![text(&hash)]),
                )?;
            }

            self.write(scope, rest[3], &data)?;

            return util::empty();
        }

        util::fail(404, "not-found", None)
    }
}
