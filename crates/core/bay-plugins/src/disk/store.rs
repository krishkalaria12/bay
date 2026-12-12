use super::*;
use crate::protocol::{MAX_STORAGE, MAX_STORED_VALUE};
use serde::{Deserialize, Serialize};

const MAX_LOG: usize = 16 * 1024;
const STORE: &str = "store.json";
const LOG: &str = "log.txt";

#[derive(Default, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    values: BTreeMap<String, Value>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    current: Snapshot,
    previous: Option<Snapshot>,
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && !key.chars().any(char::is_control)
}

impl Disk {
    pub(super) fn storage(&self, dir: &Dir, method: &str, args: &Value) -> Result<Value> {
        if matches!(method, "storage.append" | "storage.log") {
            let mut log = match plain(dir, LOG)? {
                Some(file) => String::from_utf8(read(file, MAX_LOG)?).map_err(|_| IO_ERROR)?,
                None => String::new(),
            };
            if method == "storage.log" {
                return Ok(Value::String(log));
            }
            let line = args["line"]
                .as_str()
                .filter(|s| s.len() <= 4096 && !s.contains(['\r', '\n']))
                .ok_or(INVALID)?;
            log.push_str(line);
            log.push('\n');
            if log.len() > MAX_LOG {
                return Err(QUOTA.into());
            }
            self.replace(dir, LOG, log.as_bytes())?;
            return Ok(true.into());
        }
        let mut store: Store = match plain(dir, STORE)? {
            Some(file) => {
                serde_json::from_slice(&read(file, 2 * MAX_STORAGE + 128)?).map_err(|_| IO_ERROR)?
            }
            None => Store::default(),
        };
        let key = || args["key"].as_str().filter(|s| valid_key(s)).ok_or(INVALID);
        let result = match method {
            "storage.get" => return Ok(store.current.values.remove(key()?).unwrap_or_default()),
            "storage.version" => return Ok(store.current.version.into()),
            "storage.delete" => {
                store.current.values.remove(key()?);
                Value::Bool(true)
            }
            "storage.set" => {
                store
                    .current
                    .values
                    .insert(key()?.into(), args.get("value").ok_or(INVALID)?.clone());
                Value::Bool(true)
            }
            "storage.migrate" => {
                if args["from"].as_u64() != Some(store.current.version.into()) {
                    return Err("Storage schema changed".into());
                }
                let version = store.current.version.checked_add(1).ok_or(INVALID)?;
                let values = serde_json::from_value(args["values"].clone()).map_err(|_| INVALID)?;
                store.previous = Some(std::mem::replace(
                    &mut store.current,
                    Snapshot { version, values },
                ));
                version.into()
            }
            "storage.rollback" => {
                store.current = store.previous.take().ok_or("No previous schema")?;
                store.current.version.into()
            }
            _ => return Err(INVALID.into()),
        };
        if store.current.values.len() > 1024
            || store
                .current
                .values
                .iter()
                .any(|(k, v)| !valid_key(k) || v.to_string().len() > MAX_STORED_VALUE)
            || serde_json::to_vec(&store.current)
                .map_err(|_| INVALID)?
                .len()
                > MAX_STORAGE
        {
            return Err(QUOTA.into());
        }
        let bytes = serde_json::to_vec(&store).map_err(|_| INVALID)?;
        // Reject over-deep input rather than persisting a store that cannot reopen.
        serde_json::from_slice::<Store>(&bytes).map_err(|_| INVALID)?;
        self.replace(dir, STORE, &bytes)?;
        Ok(result)
    }
}
