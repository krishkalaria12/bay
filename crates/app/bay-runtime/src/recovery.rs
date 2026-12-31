//! Read-only recovery. Never hydrate a partial document or copy arbitrary session fields.
use bay_state::{Browser, DataDir, session::SESSION_VERSION, store::is_incognito_space};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::Path,
};

const LIMIT: u64 = 16 * 1024 * 1024;
const COPIES: [&str; 2] = ["session-recovery.json", "session-recovery-previous.json"];

/// A recovery copy can still contain an address from before a tab was archived.
pub(crate) fn forget(
    dir: &DataDir,
    urls: &HashSet<String>,
) -> Result<(), bay_state::DocumentError> {
    if urls.is_empty() {
        return Ok(());
    }
    // An older Space migration could have copied the inline archive.
    let backup = "session.before-space-isolation.json";
    if let Some(text) = dir.read(backup)?
        && let Ok(mut doc) = serde_json::from_str::<Value>(&text)
        && let Some(list) = doc.get_mut("cleanedTabs").and_then(Value::as_array_mut)
    {
        let len = list.len();
        list.retain(|entry| {
            entry["tab"]["url"]
                .as_str()
                .is_none_or(|url| !urls.contains(url))
        });
        if len != list.len() {
            dir.write(backup, &doc.to_string())?;
        }
    }
    for name in COPIES {
        if let Some(mut copy) = Preview::snapshot(dir, name) {
            let mut removed = false;
            copy.0.retain(|_, list| {
                let len = list.len();
                list.retain(|url| !urls.contains(url));
                removed |= list.len() != len;
                !list.is_empty()
            });
            if removed {
                Preview::write_private(&dir.root().join(name), &copy.export(), true).map_err(
                    |source| bay_state::DocumentError::Io {
                        name: name.into(),
                        source,
                    },
                )?;
            }
        }
    }
    Ok(())
}

fn valid_space(id: &str, name: &str) -> bool {
    !id.is_empty()
        && !is_incognito_space(id)
        && name.len() <= 1024
        && !name.trim().is_empty()
        && !name.contains(char::is_control)
}

/// Raw public tab snapshot captured cheaply on the launch thread so URL filtering,
/// JSON serialization, and `fsync` rotation can run on the background writer thread.
#[derive(Debug, Default)]
pub(crate) struct PendingPreview {
    spaces: Vec<String>,
    tabs: Vec<(usize, String)>,
}

impl PendingPreview {
    pub(crate) fn capture(b: &Browser) -> Self {
        let mut space_index = std::collections::HashMap::<&str, usize>::new();
        let mut spaces = Vec::new();
        let mut tabs = Vec::new();
        for tab in b.tabs.values() {
            if tab.peek_of.is_some()
                || b.windows
                    .get(&tab.window_id)
                    .is_some_and(|w| w.incognito || w.is_small())
            {
                continue;
            }
            let Some(space) = b.spaces.get(&tab.space_id) else {
                continue;
            };
            if !valid_space(&space.id, &space.name) {
                continue;
            }
            let index = *space_index.entry(space.id.as_str()).or_insert_with(|| {
                let idx = spaces.len();
                spaces.push(space.name.clone());
                idx
            });
            tabs.push((index, tab.url.clone()));
        }
        Self { spaces, tabs }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub(crate) fn into_preview(self) -> Preview {
        let mut out = Preview::default();
        for (space_idx, url) in self.tabs {
            if bay_core::portable_space::shareable(&url) {
                out.0
                    .entry(self.spaces[space_idx].clone())
                    .or_default()
                    .push(url);
            }
        }
        out
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Preview(pub BTreeMap<String, Vec<String>>);

impl Preview {
    pub fn current(b: &Browser) -> Self {
        PendingPreview::capture(b).into_preview()
    }

    fn add(&mut self, id: &str, name: &str, url: &str) {
        if valid_space(id, name) && bay_core::portable_space::shareable(url) {
            self.0
                .entry(name.to_owned())
                .or_default()
                .push(url.to_owned());
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let doc: Value = serde_json::from_str(text).ok()?;
        if doc["version"] != SESSION_VERSION {
            return None;
        }
        let mut out = Self::default();
        let excluded: HashSet<_> = doc["windows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["incognito"] == true || w["kind"] == "small")
            .filter_map(|w| w["id"].as_str())
            .collect();
        for tab in doc["tabs"].as_array()? {
            let Some(id) = tab["spaceId"].as_str() else {
                continue;
            };
            let space = &doc["spaces"][id];
            if space["id"] == id
                && tab["peekOf"].is_null()
                && !tab["windowId"]
                    .as_str()
                    .is_some_and(|id| excluded.contains(id))
                && let (Some(name), Some(url)) = (space["name"].as_str(), tab["url"].as_str())
            {
                out.add(id, name, url);
            }
        }
        (!out.0.is_empty()).then_some(out)
    }

    pub fn read(path: &Path) -> Option<Self> {
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > LIMIT {
            return None;
        }
        Self::parse(&std::fs::read_to_string(path).ok()?)
    }

    fn snapshot(dir: &DataDir, name: &str) -> Option<Self> {
        let path = dir.root().join(name);
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > LIMIT {
            return None;
        }
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        if doc["bayTabCopy"] != 1 {
            return None;
        }
        let mut preview = Self::default();
        for (name, urls) in doc["spaces"].as_object()? {
            for url in urls.as_array()? {
                preview.add("public", name, url.as_str()?);
            }
        }
        (!preview.0.is_empty()).then_some(preview)
    }

    pub fn backup(dir: &DataDir) -> Option<Self> {
        COPIES.iter().find_map(|name| Self::snapshot(dir, name))
    }

    /// Never replace an existing file, including the active session and preserved originals.
    pub fn save_copy(&self, path: &Path) -> std::io::Result<()> {
        Self::write_private(path, &self.export(), false)
    }

    // A same-directory temporary file keeps partial addresses out of the destination.
    // NamedTempFile starts owner-only on Unix, even in a shared export directory.
    fn write_private(path: &Path, text: &str, replace: bool) -> std::io::Result<()> {
        use std::io::Write;
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut draft = tempfile::NamedTempFile::new_in(parent)?;
        draft.write_all(text.as_bytes())?;
        draft.as_file().sync_all()?;
        if replace {
            draft.persist(path)
        } else {
            draft.persist_noclobber(path)
        }
        .map(|_| ())
        .map_err(|error| error.error)
    }

    pub fn export(&self) -> String {
        json!({"bayTabCopy":1,"spaces":self.0}).to_string()
    }

    /// Only rotate distinct, validated public tab sets from successfully loaded sessions.
    pub(crate) fn remember(&self, dir: &DataDir) {
        if self.0.is_empty() {
            return;
        }
        let text = self.export();
        if text.len() > LIMIT as usize {
            return;
        }
        if let Some(previous) = Self::snapshot(dir, COPIES[0])
            && (previous == *self
                || Self::write_private(&dir.root().join(COPIES[1]), &previous.export(), true)
                    .is_err())
        {
            return;
        }
        let _ = Self::write_private(&dir.root().join(COPIES[0]), &text, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::session::SESSION;
    fn sample(n: usize) -> String {
        json!({"version":2,"spaces":{"a":{"id":"a","name":"Work"},"incognito:x":{"id":"incognito:x","name":"Secret"}},
        "tabs":[{"spaceId":"a","url":format!("https://example.com/{n}")},{"spaceId":"incognito:x","url":"https://private.example/"},{"spaceId":"a","url":"javascript:alert(1)"},null]}).to_string()
    }
    #[test]
    fn recovery_copy_does_not_replace_original_or_include_private_tabs() {
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let original = source.path().join(SESSION);
        std::fs::write(&original, sample(1)).unwrap();
        let preview = Preview::read(&original).unwrap();
        assert!(preview.save_copy(&original).is_err());
        assert_eq!(std::fs::read_to_string(&original).unwrap(), sample(1));
        let copy = target.path().join("tabs.json");
        preview.save_copy(&copy).unwrap();
        assert_eq!(
            std::fs::read_to_string(copy).unwrap(),
            r#"{"bayTabCopy":1,"spaces":{"Work":["https://example.com/1"]}}"#
        );
    }

    #[test]
    fn recovery_excludes_private_window_and_signed_addresses_from_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = DataDir::new(dir.path());
        let mut doc: Value = serde_json::from_str(&sample(1)).unwrap();
        doc["windows"] = json!([{"id":"hidden","incognito":true}]);
        let tabs = doc["tabs"].as_array_mut().unwrap();
        tabs.push(json!({"spaceId":"a","windowId":"hidden","url":"https://example.com/hidden"}));
        tabs.push(json!({"spaceId":"a","url":"https://example.com/?access_token=sensitive"}));
        let preview = Preview::parse(&doc.to_string()).unwrap();
        preview.remember(&root);
        let export = root.root().join("export.json");
        preview.save_copy(&export).unwrap();
        for path in [export, root.root().join(COPIES[0])] {
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                r#"{"bayTabCopy":1,"spaces":{"Work":["https://example.com/1"]}}"#
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
            }
        }
    }

    #[test]
    fn partial_preview_is_read_only_and_bounded() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = DataDir::new(tmp.path());
        for n in 1..=3 {
            dir.write(SESSION, &sample(n)).unwrap();
            Preview::read(&dir.root().join(SESSION))
                .unwrap()
                .remember(&dir);
        }
        assert_eq!(
            dir.read(COPIES[1]).unwrap().unwrap(),
            Preview::parse(&sample(2)).unwrap().export()
        );
        assert_eq!(
            Preview::backup(&dir).unwrap().export(),
            r#"{"bayTabCopy":1,"spaces":{"Work":["https://example.com/3"]}}"#
        );
        let unknown = sample(4).replace("\"version\":2", "\"version\":99");
        dir.write(SESSION, &unknown).unwrap();

        assert!(Preview::read(&dir.root().join(SESSION)).is_none());
        assert_eq!(dir.read(SESSION).unwrap().unwrap(), unknown);
        assert_eq!(
            dir.read(COPIES[0]).unwrap().unwrap(),
            Preview::parse(&sample(3)).unwrap().export()
        );
    }
}
