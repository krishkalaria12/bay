//! Firefox's saved logins (Zen's too) without NSS: the login key from key4.db, opened with the primary password (empty
//! when none is set), decrypts each field of logins.json.

use std::path::Path;

use aes::Aes256;
use base64::Engine;
use des::TdesEde3;
use hmac::{Hmac, KeyInit, Mac};
use serde::Deserialize;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

use crate::crypto::{cbc_decrypt_lenient, cbc_decrypt_pkcs7, pbkdf2_sha256};
use crate::dto::{Credential, to_value};
use crate::failure::{Failure, Result};
use crate::readers::Cancel;
use crate::snapshot::{Snapshot, blob};

const PBES2: &str = "1.2.840.113549.1.5.13";
const PBKDF2: &str = "1.2.840.113549.1.5.12";
const SHA1_AND_3DES: &str = "1.2.840.113549.1.12.5.1.3";
const AES256_CBC: &str = "2.16.840.1.101.3.4.1.42";
const DES3_CBC: &str = "1.2.840.113549.3.7";
const LOGIN_KEY_ID: [u8; 16] = [0xF8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x01];

struct Der {
    tag: u8,
    content: Vec<u8>,
    children: Vec<Der>,
}

impl Der {
    fn parse(data: &[u8]) -> Result<Der> {
        Self::read(data, &mut 0, 0)
    }

    fn read(data: &[u8], at: &mut usize, depth: usize) -> Result<Der> {
        let truncated = || Failure::new("unreadable", "Truncated DER");
        if depth >= 16 || *at + 2 > data.len() {
            return Err(truncated());
        }
        let (tag, mut len) = (data[*at], data[*at + 1] as usize);
        *at += 2;
        if len & 0x80 != 0 {
            let count = len & 0x7F;
            if count == 0 || count > 4 || *at + count > data.len() {
                return Err(Failure::new("unreadable", "Bad DER length"));
            }
            len = data[*at..*at + count]
                .iter()
                .fold(0, |v, &b| v << 8 | b as usize);
            *at += count;
        }
        if *at + len > data.len() {
            return Err(truncated());
        }
        let content = data[*at..*at + len].to_vec();
        *at += len;
        let mut children = Vec::new();
        if tag & 0x20 != 0 {
            let mut inner = 0;
            while inner < content.len() {
                children.push(Self::read(&content, &mut inner, depth + 1)?);
            }
        }
        Ok(Der {
            tag,
            content,
            children,
        })
    }

    fn child(&self, index: usize) -> Option<&Der> {
        self.children.get(index)
    }

    fn oid(&self) -> Option<String> {
        let (&first, rest) = self.content.split_first().filter(|_| self.tag == 0x06)?;
        let mut parts = vec![(first / 40) as u64, (first % 40) as u64];
        let mut val = 0u64;
        for &b in rest {
            val = (val << 7) | u64::from(b & 0x7F);
            if b & 0x80 == 0 {
                parts.push(val);
                val = 0;
            }
        }
        Some(
            parts
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join("."),
        )
    }

    fn integer(&self) -> usize {
        self.content.iter().fold(0, |v, &b| v << 8 | b as usize)
    }
}

fn password_hash(data: &[u8], salt_len: usize) -> Vec<u8> {
    match salt_len {
        32 => Sha256::digest(data).to_vec(),
        48 => Sha384::digest(data).to_vec(),
        64 => Sha512::digest(data).to_vec(),
        _ => Sha1::digest(data).to_vec(),
    }
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(msg);
    mac.finalize().into_bytes().to_vec()
}

fn legacy_3des_key(global_salt: &[u8], password: &[u8], entry_salt: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let hp = Sha1::digest([global_salt, password].concat());
    let mut pes = entry_salt.to_vec();
    pes.resize(entry_salt.len().max(20), 0);
    let chp = Sha1::digest([hp.as_slice(), entry_salt].concat());
    let k1 = hmac_sha1(&chp, &[pes.as_slice(), entry_salt].concat());
    let tk = hmac_sha1(&chp, &pes);
    let k2 = hmac_sha1(&chp, &[tk.as_slice(), entry_salt].concat());
    let k = [k1, k2].concat();
    (k[..24].to_vec(), k[k.len() - 8..].to_vec())
}

fn unexpected(what: &str) -> Failure {
    Failure::new("unreadable", format!("Unexpected {what}"))
}

fn decrypt_pbe(node: &Der, global_salt: &[u8], password: &[u8]) -> Result<Vec<u8>> {
    let alg = node.child(0).ok_or_else(|| unexpected("PBE structure"))?;
    let oid = alg
        .child(0)
        .and_then(Der::oid)
        .ok_or_else(|| unexpected("PBE structure"))?;
    let params = alg.child(1).ok_or_else(|| unexpected("PBE structure"))?;
    let cipher = &node
        .child(1)
        .ok_or_else(|| unexpected("PBE structure"))?
        .content;
    match oid.as_str() {
        PBES2 => {
            let kdf = params
                .child(0)
                .filter(|k| k.child(0).and_then(Der::oid).as_deref() == Some(PBKDF2))
                .and_then(|k| k.child(1))
                .filter(|k| k.children.len() >= 3)
                .ok_or_else(|| unexpected("PBES2 parameters"))?;
            let iv_tail = params
                .child(1)
                .and_then(|s| s.child(1))
                .ok_or_else(|| unexpected("PBES2 parameters"))?;
            let iterations = u32::try_from(kdf.children[1].integer()).unwrap_or(0);
            let key_len = kdf.children[2].integer();
            if iterations == 0 || key_len != 32 {
                return Err(Failure::new("unsupported", "Unsupported PBES2 key size"));
            }
            let hashed = password_hash(&[global_salt, password].concat(), global_salt.len());
            let key = pbkdf2_sha256(&hashed, &kdf.children[0].content, iterations, key_len);
            // NSS stores 14 IV bytes; the DER octet-string prefix supplies the missing two.
            let iv = [&[0x04, 0x0E][..], &iv_tail.content].concat();
            cbc_decrypt_lenient::<Aes256>(cipher, &key, &iv)
                .ok_or_else(|| Failure::new("locked", "PBES2 decryption failed"))
        }
        SHA1_AND_3DES => {
            let salt = &params
                .child(0)
                .ok_or_else(|| unexpected("3DES PBE parameters"))?
                .content;
            let (key, iv) = legacy_3des_key(global_salt, password, salt);
            cbc_decrypt_lenient::<TdesEde3>(cipher, &key, &iv)
                .ok_or_else(|| Failure::new("locked", "3DES PBE decryption failed"))
        }
        other => Err(Failure::new(
            "unsupported",
            format!("Unsupported PBE algorithm {other}"),
        )),
    }
}

/// The profile's login key: key4.db's, opened with the primary password.
pub fn firefox_master_key(key4: &Path, primary_password: &str) -> Result<Vec<u8>> {
    let db = Snapshot::open(key4)?;
    if !db.table("metaData")? || !db.table("nssPrivate")? {
        return Err(Failure::new(
            "unsupported",
            "key4.db has an unexpected layout",
        ));
    }
    let mut entry = None;
    db.query(
        "SELECT item1, item2 FROM metaData WHERE id = 'password'",
        |row| {
            entry = blob(row, 0).zip(blob(row, 1));
            Ok(false)
        },
    )?;
    let (global_salt, check) =
        entry.ok_or_else(|| Failure::new("unreadable", "key4.db has no password entry"))?;
    let pw = primary_password.as_bytes();
    if !Der::parse(&check)
        .and_then(|n| decrypt_pbe(&n, &global_salt, pw))
        .is_ok_and(|c| c.starts_with(b"password-check"))
    {
        return Err(Failure::new("locked", "Wrong Firefox primary password"));
    }
    let mut encrypted = None;
    db.query("SELECT a11, a102 FROM nssPrivate", |row| {
        if let Some(a11) = blob(row, 0) {
            let login = blob(row, 1).as_deref() == Some(&LOGIN_KEY_ID[..]);
            if encrypted.is_none() || login {
                encrypted = Some(a11);
            }
            return Ok(!login);
        }
        Ok(true)
    })?;
    let encrypted =
        encrypted.ok_or_else(|| Failure::new("unreadable", "key4.db holds no login key"))?;
    let key = decrypt_pbe(&Der::parse(&encrypted)?, &global_salt, pw)?;
    if key.len() < 24 {
        return Err(Failure::new("unreadable", "key4.db login key is malformed"));
    }
    Ok(key)
}

fn decrypt_field(text: &str, key: &[u8]) -> Option<String> {
    let clean: String = text.split_whitespace().collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    let node = Der::parse(&bytes).ok()?;
    let alg = node.child(1)?;
    let (iv, cipher) = (&alg.child(1)?.content, &node.child(2)?.content);
    let plain = match alg.child(0)?.oid()?.as_str() {
        DES3_CBC => cbc_decrypt_pkcs7::<TdesEde3>(cipher, key.get(..24)?, iv)?,
        AES256_CBC => cbc_decrypt_pkcs7::<Aes256>(cipher, key.get(..32)?, iv)?,
        _ => return None,
    };
    String::from_utf8(plain).ok()
}

#[derive(Deserialize)]
struct LoginsFile {
    logins: Vec<LoginRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoginRow {
    hostname: Option<String>,
    #[serde(rename = "formSubmitURL")]
    form_submit_url: Option<String>,
    http_realm: Option<String>,
    encrypted_username: Option<String>,
    encrypted_password: Option<String>,
    time_created: Option<f64>,
    time_last_used: Option<f64>,
    times_used: Option<i64>,
}

/// The credentials in logins.json, opened with the login key; a field that doesn't open skips its login.
pub fn firefox_logins_from_json(json: &str, key: &[u8], cancel: Cancel<'_>) -> Result<Value> {
    let file: LoginsFile = serde_json::from_str(json)
        .map_err(|_| Failure::new("unreadable", "logins.json is malformed"))?;
    let mut out = Vec::new();
    for row in file.logins {
        cancel.check()?;
        let (Some(host), Some(enc_user), Some(enc_pass)) =
            (row.hostname, row.encrypted_username, row.encrypted_password)
        else {
            continue;
        };
        let (Some(username), Some(password)) = (
            decrypt_field(&enc_user, key),
            decrypt_field(&enc_pass, key).filter(|p| !p.is_empty()),
        ) else {
            continue;
        };
        let url = row
            .form_submit_url
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| host.clone());
        let http_auth = row.http_realm.is_some().then_some(true);
        let realm = Some(row.http_realm.unwrap_or(host));
        out.push(Credential {
            url,
            username,
            password,
            realm,
            http_auth,
            created: row.time_created,
            last_used: row.time_last_used,
            times_used: row.times_used,
            ..Credential::default()
        });
    }
    Ok(to_value(out))
}

/// A Firefox (or Zen) profile's saved logins, opened with its primary password (empty when none is set).
pub fn firefox_logins(profile: &Path, primary_password: &str, cancel: Cancel<'_>) -> Result<Value> {
    let (logins, key4) = (profile.join("logins.json"), profile.join("key4.db"));
    if !logins.exists() {
        return Err(Failure::new("notFound", "No saved logins in this profile"));
    }
    if !key4.exists() {
        return Err(Failure::new("unsupported", "This profile has no key4.db"));
    }
    let key = firefox_master_key(&key4, primary_password)?;
    let json = std::fs::read_to_string(&logins)
        .map_err(|_| Failure::new("unreadable", "Could not read logins.json"))?;
    firefox_logins_from_json(&json, &key, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aes::cipher::{BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    static NOT_CANCELLED: AtomicBool = AtomicBool::new(false);

    #[test]
    fn seeded_der_lengths_and_pkcs7_padding_roundtrip() {
        const SEED: u64 = 0xde22_2026;
        let mut state = SEED;
        let (key, iv) = ([3u8; 32], [5u8; 16]);
        for case in 0..128 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let bytes: Vec<_> = (0..case % 64)
                .map(|i| (state >> (i % 8 * 8)) as u8)
                .collect();
            let mut encoded = vec![4, bytes.len() as u8];
            encoded.extend_from_slice(&bytes);
            assert_eq!(Der::parse(&encoded).unwrap().content, bytes);
            for length in 0..encoded.len() {
                assert!(Der::parse(&encoded[..length]).is_err());
            }
            let _ = Der::parse(&bytes);
            let mut buf = vec![0u8; bytes.len() + 16];
            buf[..bytes.len()].copy_from_slice(&bytes);
            let ct = cbc::Encryptor::<Aes256>::new(&key.into(), &iv.into())
                .encrypt_padded::<Pkcs7>(&mut buf, bytes.len())
                .unwrap()
                .to_vec();
            let pad = (16 - bytes.len() % 16) as u8;
            assert_eq!(cbc_decrypt_pkcs7::<Aes256>(&ct, &key, &iv), Some(bytes));
            let (mut bad, mut bad_iv) = (ct, iv);
            let n = bad.len();
            if n > 16 {
                bad[n - 17] ^= pad;
            } else {
                bad_iv[15] ^= pad;
            }
            assert!(cbc_decrypt_pkcs7::<Aes256>(&bad, &key, &bad_iv).is_none());
        }
    }

    fn read(profile: &Path, password: &str) -> Result<Value> {
        firefox_logins(profile, password, Cancel(&NOT_CANCELLED))
    }

    fn fixture(path: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../packages/import/fixtures")
            .join(path)
    }

    fn firefox(profile: &str) -> PathBuf {
        fixture("home/Library/Application Support/Firefox/Profiles").join(profile)
    }

    fn field(logins: &Value, name: &str) -> Vec<String> {
        let mut values: Vec<String> = logins
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l[name].as_str().unwrap().to_owned())
            .collect();
        values.sort();
        values
    }

    #[test]
    fn a_profile_without_a_primary_password_opens() {
        let logins = read(&firefox("abcd1234.default-release"), "").unwrap();
        assert_eq!(logins.as_array().unwrap().len(), 2);
    }

    #[test]
    fn http_authentication_is_marked_even_when_its_realm_is_empty_or_a_url() {
        let profile = firefox("abcd1234.default-release");
        let key = firefox_master_key(&profile.join("key4.db"), "").unwrap();
        let fixture: Value =
            serde_json::from_str(&std::fs::read_to_string(profile.join("logins.json")).unwrap())
                .unwrap();
        let rows: Vec<_> = [
            Value::Null,
            json!(""),
            json!("https://router.example/"),
            json!("Router"),
        ]
        .into_iter()
        .map(|realm| {
            let mut row = fixture["logins"][0].clone();
            row["httpRealm"] = realm;
            row
        })
        .collect();
        let logins = firefox_logins_from_json(
            &json!({"logins": rows}).to_string(),
            &key,
            Cancel(&NOT_CANCELLED),
        )
        .unwrap();
        assert_eq!(logins.as_array().unwrap().len(), 4);
        assert!(logins[0].get("httpAuth").is_none());
        assert_eq!(logins[0]["realm"], fixture["logins"][0]["hostname"]);
        for (i, realm) in ["", "https://router.example/", "Router"].iter().enumerate() {
            assert_eq!(logins[i + 1]["httpAuth"], true);
            assert_eq!(logins[i + 1]["realm"], *realm);
        }
    }

    #[test]
    fn a_primary_password_opens_its_profile_only() {
        let profile = firefox("zzzz9999.work");
        assert_eq!(read(&profile, "").unwrap_err().code, "locked");
        let logins = read(&profile, "hunter2").unwrap();
        assert_eq!(field(&logins, "password"), ["aes-protected"]);
    }

    #[test]
    fn a_sha384_salted_primary_password_opens() {
        let profile = fixture("zen-primary");
        let logins = read(&profile, "work-primary").unwrap();
        assert_eq!(
            field(&logins, "username"),
            ["work@corp.example", "work@corp.example"]
        );
        assert_eq!(
            field(&logins, "password"),
            ["figma-fake-5", "linear-fake-4"]
        );
        for wrong in ["nope", ""] {
            assert_eq!(read(&profile, wrong).unwrap_err().code, "locked");
        }
    }

    #[test]
    fn pbkdf2_matches_rfc_7914() {
        let key = pbkdf2_sha256(b"passwd", b"salt", 1, 64);
        assert_eq!(key[..8], [0x55, 0xac, 0x04, 0x6e, 0x56, 0xe3, 0x08, 0x9f]);
    }
}
