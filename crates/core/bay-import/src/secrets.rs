//! Readers for what a browser keeps secret: Chromium's saved passwords, autofill (addresses, local cards) and cookies,
//! and Firefox's cookies.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto::decrypt_cbc;
use crate::dto::{
    Address, Card, Cookie, Credential, PartitionKey, card_digits_bytes, non_empty, to_value,
};
use crate::failure::{Failure, Result};
use crate::readers::{Cancel, chromium_time};
use crate::snapshot::{
    Snapshot, column, integer, is_null, named_blob, named_integer, named_text, text,
};

/// Plain bytes the host's opener gave, wiped when they go.
pub type Plain = Zeroizing<Vec<u8>>;

/// Opens a sealed value the given key can't: `None` when the host can't either.
pub type Opener<'a> = &'a mut dyn FnMut(&[u8]) -> Option<Plain>;

/// Takes a card number or cookie value and answers its index (`{"secret": n}` in the answer).
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> usize;

/// Where card numbers and cookie values go: into the answer as text, or to a host sink.
pub struct Secrets<'a>(pub Option<Sink<'a>>);

impl Secrets<'_> {
    fn hand(&mut self, plain: &[u8]) -> Value {
        match &mut self.0 {
            Some(sink) => json!({"secret": sink(plain)}),
            None => json!(String::from_utf8_lossy(plain)),
        }
    }
}

/// How a reader opens Chromium's encrypted values: macOS's unlocked `v10` key, the host's opener, or both.
pub struct Unlock<'a> {
    pub key: Option<Plain>,
    /// macOS: a value without the `v10` prefix was saved before Chromium encrypted anything, and is plain text.
    pub unsealed_is_plain: bool,
    pub opener: Option<Opener<'a>>,
}

impl Unlock<'_> {
    fn can_open(&self) -> bool {
        self.key.is_some() || self.opener.is_some()
    }

    fn open_login(&mut self, value: &[u8]) -> Option<Plain> {
        if self.unsealed_is_plain && !value.starts_with(b"v10") && !value.starts_with(b"v20") {
            return Some(Zeroizing::new(value.to_vec()));
        }
        self.open(value)
    }

    fn open(&mut self, value: &[u8]) -> Option<Plain> {
        if value.starts_with(b"v20") || (self.unsealed_is_plain && !value.starts_with(b"v10")) {
            return None;
        }
        if let Some(key) = &self.key
            && value.starts_with(b"v10")
            && let Some(plain) = decrypt_cbc(value, key)
        {
            return Some(Zeroizing::new(plain));
        }
        self.opener.as_mut().and_then(|open| open(value))
    }
}

fn nonzero_time(micros: i64) -> Option<f64> {
    let time = chromium_time(micros);
    (time > 0.0).then_some(time)
}

/// A Chromium profile's saved passwords ("Login Data" and "Login Data For Account"): `{"credentials": [...], "blocked": n}`.
pub fn chromium_logins(
    profile: &Path,
    unlock: &mut Unlock<'_>,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let files: Vec<_> = ["Login Data", "Login Data For Account"]
        .into_iter()
        .map(|n| profile.join(n))
        .filter(|f| f.exists())
        .collect();
    if files.is_empty() {
        return Err(Failure::new(
            "notFound",
            "No saved passwords in this profile",
        ));
    }
    let mut credentials = Vec::new();
    let mut seen = HashSet::new();
    let mut blocked = 0;
    for file in files {
        let db = Snapshot::open(&file)?;
        if !db.table("logins")? {
            return Err(Failure::new("unreadable", "Login Data has no logins table"));
        }
        db.query("SELECT * FROM logins", |row| {
            cancel.check()?;
            if named_integer(row, "blacklisted_by_user") != 0
                || named_integer(row, "blocked_by_user") != 0
            {
                return Ok(true);
            }
            let sealed = named_blob(row, "password_value");
            if sealed.is_empty() {
                return Ok(true);
            }
            let Some(password) = unlock
                .open_login(&sealed)
                .filter(|plain| std::str::from_utf8(plain).is_ok())
            else {
                blocked += 1;
                return Ok(true);
            };
            if password.is_empty() {
                return Ok(true);
            }
            let realm = named_text(row, "signon_realm");
            let origin = named_text(row, "origin_url");
            let url = if origin.is_empty() {
                realm.clone()
            } else {
                origin
            };
            let username = named_text(row, "username_value");
            let scheme = named_integer(row, "scheme");
            let id = format!(
                "{scheme}\0{}\0{username}",
                if realm.is_empty() { &url } else { &realm }
            );
            if !seen.insert(id) {
                return Ok(true);
            }
            credentials.push(Credential {
                url,
                username,
                password: String::from_utf8_lossy(&password).into_owned(),
                http_auth: (scheme != 0).then_some(true),
                realm: (!realm.is_empty()).then_some(realm),
                created: nonzero_time(named_integer(row, "date_created")),
                last_used: nonzero_time(named_integer(row, "date_last_used")),
                times_used: column(row, "times_used").map(|_| named_integer(row, "times_used")),
                ..Credential::default()
            });
            Ok(true)
        })?;
    }
    Ok(json!({"credentials": to_value(credentials), "blocked": blocked}))
}

fn join_parts(parts: &[Option<&str>], sep: &str) -> Option<String> {
    let kept: Vec<String> = parts
        .iter()
        .flatten()
        .filter_map(|p| non_empty(p))
        .collect();
    (!kept.is_empty()).then(|| kept.join(sep))
}

mod field {
    pub const NAME_FIRST: i64 = 3;
    pub const NAME_LAST: i64 = 5;
    pub const NAME_FULL: i64 = 7;
    pub const EMAIL: i64 = 9;
    pub const PHONE: i64 = 14;
    pub const LINE1: i64 = 30;
    pub const LINE2: i64 = 31;
    pub const CITY: i64 = 33;
    pub const STATE: i64 = 34;
    pub const ZIP: i64 = 35;
    pub const COUNTRY: i64 = 36;
    pub const COMPANY: i64 = 60;
    pub const STREET: i64 = 77;
}

fn token_addresses(
    db: &Snapshot,
    table: &str,
    tokens: &str,
    cancel: Cancel<'_>,
) -> Result<Vec<(String, Address)>> {
    let mut values: HashMap<String, HashMap<i64, String>> = HashMap::new();
    db.query(&format!("SELECT guid, type, value FROM {tokens}"), |row| {
        cancel.check()?;
        if let Some(val) = non_empty(&text(row, 2)) {
            values
                .entry(text(row, 0))
                .or_default()
                .insert(integer(row, 1), val);
        }
        Ok(true)
    })?;
    let mut out = Vec::new();
    db.query(&format!("SELECT guid FROM {table} ORDER BY rowid"), |row| {
        let guid = text(row, 0);
        if let Some(f) = values.get(&guid) {
            let get = |k: i64| f.get(&k).cloned();
            let s = |k: i64| f.get(&k).map(String::as_str);
            out.push((
                guid,
                Address {
                    name: get(field::NAME_FULL)
                        .or_else(|| join_parts(&[s(field::NAME_FIRST), s(field::NAME_LAST)], " ")),
                    organization: get(field::COMPANY),
                    street: get(field::STREET)
                        .or_else(|| join_parts(&[s(field::LINE1), s(field::LINE2)], "\n")),
                    city: get(field::CITY),
                    state: get(field::STATE),
                    postal_code: get(field::ZIP),
                    country: get(field::COUNTRY).map(|c| c.to_uppercase()),
                    phone: get(field::PHONE),
                    email: get(field::EMAIL),
                },
            ));
        }
        Ok(true)
    })?;
    Ok(out)
}

fn legacy_addresses(db: &Snapshot, cancel: Cancel<'_>) -> Result<Vec<(String, Address)>> {
    let first_of = |table: &str,
                    f: &dyn Fn(&rusqlite::Row<'_>) -> Option<String>|
     -> Result<HashMap<String, String>> {
        let mut out = HashMap::new();
        if db.table(table)? {
            db.query(&format!("SELECT * FROM {table} ORDER BY rowid"), |row| {
                let guid = named_text(row, "guid");
                if !out.contains_key(&guid)
                    && let Some(val) = f(row)
                {
                    out.insert(guid, val);
                }
                Ok(true)
            })?;
        }
        Ok(out)
    };
    let names = first_of("autofill_profile_names", &|r| {
        non_empty(&named_text(r, "full_name")).or_else(|| {
            let (a, b, c) = (
                named_text(r, "first_name"),
                named_text(r, "middle_name"),
                named_text(r, "last_name"),
            );
            join_parts(&[Some(&a), Some(&b), Some(&c)], " ")
        })
    })?;
    let emails = first_of("autofill_profile_emails", &|r| {
        non_empty(&named_text(r, "email"))
    })?;
    let phones = first_of("autofill_profile_phones", &|r| {
        non_empty(&named_text(r, "number"))
    })?;
    let mut out = Vec::new();
    db.query("SELECT * FROM autofill_profiles ORDER BY rowid", |row| {
        cancel.check()?;
        let guid = named_text(row, "guid");
        let get = |name: &str| non_empty(&named_text(row, name));
        let (l1, l2) = (
            named_text(row, "address_line_1"),
            named_text(row, "address_line_2"),
        );
        out.push((
            guid.clone(),
            Address {
                name: names.get(&guid).cloned(),
                organization: get("company_name"),
                street: get("street_address").or_else(|| join_parts(&[Some(&l1), Some(&l2)], "\n")),
                city: get("city"),
                state: get("state"),
                postal_code: get("zipcode"),
                country: get("country_code").map(|c| c.to_uppercase()),
                phone: phones.get(&guid).cloned(),
                email: emails.get(&guid).cloned(),
            },
        ));
        Ok(true)
    })?;
    Ok(out)
}

/// A Chromium profile's autofill ("Web Data"): `{"addresses": [...], "cards": [...], "blocked": n, "locked": n}`.
pub fn chromium_autofill(
    profile: &Path,
    unlock: &mut Unlock<'_>,
    secrets: &mut Secrets<'_>,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let file = profile.join("Web Data");
    if !file.exists() {
        return Err(Failure::new("notFound", "No autofill data in this profile"));
    }
    let db = Snapshot::open(&file)?;
    let mut any = false;
    for t in [
        "credit_cards",
        "addresses",
        "local_addresses",
        "contact_info",
        "autofill_profiles",
    ] {
        any |= db.table(t)?;
    }
    if !any {
        return Err(Failure::new(
            "unreadable",
            "Web Data has no autofill tables",
        ));
    }
    let mut found = Vec::new();
    for (table, tokens) in [
        ("addresses", "address_type_tokens"),
        ("local_addresses", "local_addresses_type_tokens"),
        ("contact_info", "contact_info_type_tokens"),
    ] {
        if db.table(table)? && db.table(tokens)? {
            found.extend(token_addresses(&db, table, tokens, cancel)?);
        }
    }
    if db.table("autofill_profiles")? {
        found.extend(legacy_addresses(&db, cancel)?);
    }
    let (mut guids, mut addresses) = (HashSet::new(), Vec::new());
    let empty = Address::default();
    for (guid, address) in found {
        if guids.insert(guid) && address != empty && !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    let (mut cards, mut blocked, mut locked) = (Vec::new(), 0, 0);
    if db.table("credit_cards")? {
        db.query("SELECT * FROM credit_cards", |row| {
            cancel.check()?;
            let sealed = named_blob(row, "card_number_encrypted");
            if sealed.is_empty() {
                return Ok(true);
            }
            if !unlock.can_open() {
                locked += 1;
                return Ok(true);
            }
            let Some(number) = unlock
                .open(&sealed)
                .and_then(|plain| card_digits_bytes(&plain))
            else {
                blocked += 1;
                return Ok(true);
            };
            let month = named_integer(row, "expiration_month");
            let year = named_integer(row, "expiration_year");
            cards.push(Card {
                number: secrets.hand(&number),
                name: non_empty(&named_text(row, "name_on_card")),
                nickname: non_empty(&named_text(row, "nickname")),
                exp_month: (1..=12).contains(&month).then_some(month),
                exp_year: (year > 0).then_some(if year < 100 { 2000 + year } else { year }),
            });
            Ok(true)
        })?;
    }
    Ok(json!({
        "addresses": to_value(addresses),
        "cards": to_value(cards),
        "blocked": blocked,
        "locked": locked,
    }))
}

fn partition_site(key: &str) -> Option<String> {
    let fields: Vec<&str> = key
        .strip_prefix('(')?
        .strip_suffix(')')?
        .split(',')
        .collect();
    if !(2..=3).contains(&fields.len()) || !matches!(fields[0], "https" | "http") {
        return None;
    }
    if fields.len() == 3
        && !fields[2]
            .parse::<u32>()
            .is_ok_and(|p| (1..=65535).contains(&p))
    {
        return None;
    }
    let host = fields[1].to_lowercase();
    let ok = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_');
    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || !host.chars().all(ok) {
        return None;
    }
    Some(format!("{}://{host}", fields[0]))
}

fn origin_attributes(suffix: &str) -> (bool, Option<String>) {
    let (mut isolated, mut partition) = (false, None);
    for pair in suffix
        .strip_prefix('^')
        .unwrap_or(suffix)
        .split('&')
        .filter(|p| !p.is_empty())
    {
        let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
        let val = percent_decode_str(val).decode_utf8_lossy();
        match key {
            "" => isolated = true,
            "userContextId" | "privateBrowsingId" => isolated |= !val.is_empty() && val != "0",
            "firstPartyDomain" | "geckoViewSessionContextId" => isolated |= !val.is_empty(),
            "partitionKey" => match partition_site(&val) {
                Some(site) => partition = Some(site),
                None => isolated = true,
            },
            _ => {}
        }
    }
    (isolated, partition)
}

fn same_site(value: i64, raw: Option<i64>, secure: bool) -> &'static str {
    if raw.is_some_and(|r| r != value) {
        return "unspecified";
    }
    match value {
        0 if secure => "none",
        1 => "lax",
        2 => "strict",
        _ => "unspecified",
    }
}

/// A Firefox profile's cookies.sqlite: `{"cookies": [...], "skipped": n}`.
pub fn firefox_cookies(
    database: &Path,
    secrets: &mut Secrets<'_>,
    now_ms: f64,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let db = Snapshot::open(database)?;
    if !db.table("moz_cookies")? {
        return Err(Failure::new("unreadable", "cookies.sqlite has no cookies"));
    }
    let (mut cookies, mut skipped) = (Vec::new(), 0);
    db.query("SELECT * FROM moz_cookies", |row| {
        cancel.check()?;
        let (Some(host_at), Some(name_at)) = (column(row, "host"), column(row, "name")) else {
            return Ok(true);
        };
        if is_null(row, host_at) || is_null(row, name_at) {
            return Ok(true);
        }
        let (isolated, partition) = origin_attributes(&named_text(row, "originAttributes"));
        if isolated {
            skipped += 1;
            return Ok(true);
        }
        let expiry = named_integer(row, "expiry");
        let expires = if expiry > 100_000_000_000 {
            expiry as f64
        } else {
            expiry as f64 * 1000.0
        };
        if expires > 0.0 && expires < now_ms {
            return Ok(true);
        }
        let secure = named_integer(row, "isSecure") != 0;
        let scheme_map = named_integer(row, "schemeMap");
        let path = named_text(row, "path");
        let raw = column(row, "rawSameSite").map(|at| integer(row, at));
        let value = Zeroizing::new(named_blob(row, "value"));
        let micros = |name: &str| {
            let m = named_integer(row, name);
            (m > 0).then(|| m as f64 / 1000.0)
        };
        cookies.push(Cookie {
            domain: text(row, host_at),
            name: text(row, name_at),
            value: secrets.hand(&value),
            path: if path.is_empty() { "/".into() } else { path },
            secure,
            http_only: named_integer(row, "isHttpOnly") != 0,
            same_site: same_site(named_integer(row, "sameSite"), raw, secure),
            priority: "medium",
            source_scheme: if scheme_map & 2 != 0 {
                "secure"
            } else if scheme_map & 1 != 0 {
                "nonSecure"
            } else {
                "unset"
            },
            source_port: -1,
            partition_key: partition.map(|site| PartitionKey {
                top_level_site: site,
                cross_site: false,
            }),
            expires: (expires > 0.0).then_some(expires),
            created: micros("creationTime"),
            last_access: micros("lastAccessed"),
        });
        Ok(true)
    })?;
    Ok(json!({"cookies": to_value(cookies), "skipped": skipped}))
}

fn webkit_time(micros: i64) -> Option<f64> {
    (micros > 0).then(|| (micros - 11_644_473_600_000_000) as f64 / 1000.0)
}

/// A Chromium profile's Cookies database: `{"cookies": [...], "blocked": n}`.
pub fn chromium_cookies(
    database: &Path,
    unlock: &mut Unlock<'_>,
    secrets: &mut Secrets<'_>,
    now_ms: f64,
    cancel: Cancel<'_>,
) -> Result<Value> {
    let db = Snapshot::open(database)?;
    if !db.table("cookies")? {
        return Err(Failure::new("unreadable", "Cookies has no cookies table"));
    }
    let mut version = 0;
    if db.table("meta")? {
        db.query(
            "SELECT CAST(value AS INTEGER) FROM meta WHERE key='version'",
            |row| {
                version = integer(row, 0);
                Ok(false)
            },
        )?;
    }
    let host_hashed = version >= 24;
    let (mut cookies, mut blocked) = (Vec::new(), 0);
    db.query("SELECT * FROM cookies", |row| {
        cancel.check()?;
        let (Some(host_at), Some(name_at)) = (column(row, "host_key"), column(row, "name")) else {
            return Ok(true);
        };
        if is_null(row, host_at) || is_null(row, name_at) {
            return Ok(true);
        }
        let host = text(row, host_at);
        let num = |n: &str| {
            column(row, n)
                .filter(|&at| !is_null(row, at))
                .map(|at| integer(row, at))
        };
        let flag = |names: &[&str]| names.iter().find_map(|n| num(n)).map(|v| v != 0);
        let persistent = flag(&["has_expires", "is_persistent", "persistent"]).unwrap_or(true);
        let expires = persistent
            .then(|| num("expires_utc").and_then(webkit_time))
            .flatten();
        if expires.is_some_and(|e| e < now_ms) {
            return Ok(true);
        }
        let plain = Zeroizing::new(named_blob(row, "value"));
        let sealed = named_blob(row, "encrypted_value");
        let value = if !plain.is_empty() && !sealed.is_empty() {
            blocked += 1;
            return Ok(true);
        } else if !sealed.is_empty() {
            let Some(opened) = unlock.open(&sealed) else {
                blocked += 1;
                return Ok(true);
            };
            if host_hashed {
                let hash = Sha256::digest(host.as_bytes());
                let Some(rest) = opened.strip_prefix(hash.as_slice()) else {
                    blocked += 1;
                    return Ok(true);
                };
                Zeroizing::new(rest.to_vec())
            } else {
                opened
            }
        } else {
            plain
        };
        let path = named_text(row, "path");
        let port = num("source_port").unwrap_or(-1);
        let top_frame = named_text(row, "top_frame_site_key");
        cookies.push(Cookie {
            domain: host,
            name: text(row, name_at),
            value: secrets.hand(&value),
            path: if path.is_empty() { "/".into() } else { path },
            secure: flag(&["is_secure", "secure"]).unwrap_or(false),
            http_only: flag(&["is_httponly", "httponly"]).unwrap_or(false),
            same_site: match num("samesite").or_else(|| num("firstpartyonly")) {
                Some(0) => "none",
                Some(1) => "lax",
                Some(2) => "strict",
                _ => "unspecified",
            },
            priority: match num("priority") {
                Some(0) => "low",
                Some(2) => "high",
                _ => "medium",
            },
            source_scheme: match num("source_scheme") {
                Some(1) => "nonSecure",
                Some(2) => "secure",
                _ => "unset",
            },
            source_port: if (0..=65535).contains(&port) {
                port
            } else {
                -1
            },
            partition_key: (!top_frame.is_empty()).then(|| PartitionKey {
                top_level_site: top_frame,
                cross_site: num("has_cross_site_ancestor").unwrap_or(0) != 0,
            }),
            expires,
            created: num("creation_utc").and_then(webkit_time),
            last_access: num("last_access_utc").and_then(webkit_time),
        });
        Ok(true)
    })?;
    Ok(json!({"cookies": to_value(cookies), "blocked": blocked}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    static NOT_CANCELLED: AtomicBool = AtomicBool::new(false);
    const KEY: [u8; 16] = [
        0xb4, 0x2c, 0xf0, 0x3a, 0x29, 0xcc, 0x14, 0xe8, 0x85, 0x85, 0x1f, 0x16, 0x4d, 0xd6, 0x59,
        0x4c,
    ];

    fn support(path: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../packages/import/fixtures/home/Library/Application Support")
            .join(path)
    }

    fn mac(key: Option<&[u8]>) -> Unlock<'static> {
        Unlock {
            key: key.map(|k| Zeroizing::new(k.to_vec())),
            unsealed_is_plain: true,
            opener: None,
        }
    }

    #[test]
    fn origin_attributes_keep_only_jars_chromium_has() {
        assert_eq!(origin_attributes(""), (false, None));
        assert_eq!(origin_attributes("^userContextId=2"), (true, None));
        assert_eq!(origin_attributes("^privateBrowsingId=0"), (false, None));
        assert_eq!(
            origin_attributes("^partitionKey=%28https%2CExample.com%2C8443%29"),
            (false, Some("https://example.com".into()))
        );
        assert!(origin_attributes("^partitionKey=%28ftp%2Cexample.com%29").0);
        assert!(origin_attributes("^=x").0);
        assert!(origin_attributes("^=").0);
        assert!(origin_attributes("^=1&userContextId=0").0);
    }

    #[test]
    fn macos_opens_only_v10_sealed_values() {
        let mut unlock = mac(Some(&[7; 16]));
        assert!(unlock.open(b"v11garbage-but-printable").is_none());
        assert!(unlock.open(b"v10\x01\x02\x03").is_none());
        assert!(unlock.open(b"plain").is_none());
        assert_eq!(
            unlock.open_login(b"plain").as_deref().map(Vec::as_slice),
            Some(&b"plain"[..])
        );
    }

    #[test]
    fn same_site_and_card_numbers_and_app_bound() {
        assert_eq!(same_site(0, None, true), "none");
        assert_eq!(same_site(0, None, false), "unspecified");
        assert_eq!(same_site(1, Some(0), true), "unspecified");
        assert_eq!(same_site(2, Some(2), false), "strict");
        assert_eq!(same_site(256, None, true), "unspecified");
        assert_eq!(
            card_digits_bytes(b"4111 1111-1111 1111")
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"4111111111111111"[..])
        );
        assert!(card_digits_bytes(b"4111").is_none());
        assert!(card_digits_bytes(b"4111x111111111111").is_none());

        let mut opened = 0;
        let mut opener = |_: &[u8]| {
            opened += 1;
            Some(Zeroizing::new(b"plain".to_vec()))
        };
        let mut unlock = Unlock {
            key: None,
            unsealed_is_plain: false,
            opener: Some(&mut opener),
        };
        assert!(unlock.open(b"v20sealed").is_none());
        assert_eq!(
            unlock.open(b"v10sealed").as_deref().map(Vec::as_slice),
            Some(&b"plain"[..])
        );
        drop(unlock);
        assert_eq!(opened, 1);
    }

    #[test]
    fn logins_open_and_merge_the_account_store() {
        let answer = chromium_logins(
            &support("Google/Chrome/Default"),
            &mut mac(Some(&KEY)),
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        let pairs: Vec<String> = answer["credentials"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                format!(
                    "{}@{}={}",
                    c["username"].as_str().unwrap(),
                    c["url"].as_str().unwrap(),
                    c["password"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(
            pairs,
            [
                "alex@example.com@https://accounts.example.com/login=correct horse",
                "alex@https://shop.example/=pässwörd 🔑",
                "alex@android://hash@com.example.app/=from-android",
                "old@https://legacy.example/=plain-legacy",
                "sam@https://account-only.example/=only-in-account",
            ]
        );
        assert_eq!(answer["blocked"], 1);
        let first = &answer["credentials"][0];
        assert_eq!(first["realm"], "https://accounts.example.com/");
        assert_eq!(first["timesUsed"], 12);
        assert_eq!(
            first["lastUsed"],
            json!((1788220800_i64 - 3600) as f64 * 1000.0)
        );
        assert_eq!(
            first["created"],
            json!((1788220800_i64 - 86400 * 30) as f64 * 1000.0)
        );
    }

    #[test]
    fn non_html_login_schemes_are_marked_without_shadowing_html_credentials() {
        let profile = tempfile::tempdir().unwrap();
        let db = rusqlite::Connection::open(profile.path().join("Login Data")).unwrap();
        db.execute_batch(
            "CREATE TABLE logins (origin_url TEXT, signon_realm TEXT, username_value TEXT,
                password_value BLOB, scheme INTEGER);",
        )
        .unwrap();
        for scheme in 0..=4 {
            db.execute(
                "INSERT INTO logins VALUES (?1, ?2, 'admin', ?3, ?4)",
                rusqlite::params![
                    "https://router.example/login",
                    "https://router.example/",
                    b"fixture-password".as_slice(),
                    scheme
                ],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO logins VALUES (?1, ?1, 'admin', ?2, 0)",
            rusqlite::params![
                "android://hash@com.example.app/",
                b"fixture-android".as_slice()
            ],
        )
        .unwrap();
        let result =
            chromium_logins(profile.path(), &mut mac(None), Cancel(&NOT_CANCELLED)).unwrap();
        let creds = result["credentials"].as_array().unwrap();
        assert_eq!(creds.len(), 6);
        assert!(creds[0].get("httpAuth").is_none());
        assert!(creds[1..5].iter().all(|r| r["httpAuth"] == true));
        assert!(creds[5].get("httpAuth").is_none());
        assert_eq!(creds[5]["url"], "android://hash@com.example.app/");
        assert_eq!(result["blocked"], 0);
    }

    #[test]
    fn autofill_reads_addresses_without_a_key_and_cards_with_it() {
        let profile = support("Google/Chrome/Default");
        let open = chromium_autofill(
            &profile,
            &mut mac(Some(&KEY)),
            &mut Secrets(None),
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        assert_eq!(
            open["addresses"][0],
            json!({"name": "Alex Example", "organization": "Bay Ltd", "street": "1 Example Way\nSuite 2",
                   "city": "Cupertino", "state": "CA", "postalCode": "95014", "country": "US",
                   "phone": "+14155550100", "email": "alex@example.com"})
        );
        assert_eq!(open["addresses"].as_array().unwrap().len(), 3);
        assert_eq!(
            open["cards"],
            json!([
                {"name": "Alex Example", "number": "4111111111111111", "expMonth": 4, "expYear": 2030, "nickname": "Travel"},
                {"number": "5555555555554444", "expMonth": 12, "expYear": 2031},
            ])
        );
        assert_eq!(open["blocked"], 1);
        let locked = chromium_autofill(
            &profile,
            &mut mac(None),
            &mut Secrets(None),
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        assert_eq!(locked["addresses"].as_array().unwrap().len(), 3);
        assert_eq!(locked["cards"], json!([]));
        assert_eq!(locked["locked"], 3);
    }

    #[test]
    fn chromium_cookies_hand_their_values_out_byte_for_byte() {
        let mut values: Vec<Vec<u8>> = Vec::new();
        let mut sink = |plain: &[u8]| {
            values.push(plain.to_vec());
            values.len() - 1
        };
        let answer = chromium_cookies(
            &support("Google/Chrome/Default/Network/Cookies"),
            &mut mac(Some(&KEY)),
            &mut Secrets(Some(&mut sink)),
            1_000.0,
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        assert_eq!(answer["blocked"], 3);
        let value = |name: &str| {
            let cookie = answer["cookies"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["name"] == name)
                .unwrap();
            values[cookie["value"]["secret"].as_u64().unwrap() as usize].clone()
        };
        assert_eq!(value("sid"), b"s3ss10n");
        assert_eq!(value("pref"), b"dark");
        assert_eq!(value("bin"), [0xFF, 0xFE]);
    }

    #[test]
    fn firefox_cookies_leave_out_other_jars() {
        let answer = firefox_cookies(
            &support("Firefox/Profiles/abcd1234.default-release/cookies.sqlite"),
            &mut Secrets(None),
            crate::dto::now_ms(),
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        assert_eq!(answer["cookies"].as_array().unwrap().len(), 6);
    }
}
