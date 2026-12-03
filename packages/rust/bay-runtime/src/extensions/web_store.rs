//! The Chrome Web Store's pages (bridge.ts startWebStoreIntegration): their buttons say Bay, and Remove asks the app, not
//! Chrome's own dialog.

use std::collections::HashMap;

use bay_state::Browser;
use serde_json::Value;

/// Relabels the store's buttons and waits for a Remove: it posts the extension's id as JSON text. Run again for the
/// next one.
pub const STORE_SCRIPT: &str = r#"
const g = window;
if (!g.__bayStore) {
  const store = (g.__bayStore = { waiting: null, queued: [] });
  const request = (id) => {
    if (!id) return;
    if (store.waiting) { const w = store.waiting; store.waiting = null; w(id); } else store.queued.push(id);
  };
  // "Remove from Chrome" would bring up Chrome's own dialog.
  const mg = g.chrome && g.chrome.management;
  if (mg && typeof mg.uninstall === "function") {
    Object.defineProperty(mg, "uninstall", { configurable: true, writable: true, value: (id, options, callback) => {
      request(id);
      const done = typeof options === "function" ? options : callback;
      if (typeof done === "function") { setTimeout(done); return; }
      return Promise.resolve();
    } });
  }
  const relabel = () => {
    for (const el of document.querySelectorAll("button, button *")) {
      if (el.childElementCount) continue;
      const t = el.textContent;
      if (t === "Add to Chrome") el.textContent = "Add to Bay";
      else if (t === "Remove from Chrome") el.textContent = "Remove from Bay";
    }
  };
  relabel();
  new MutationObserver(relabel).observe(document.documentElement, { subtree: true, childList: true, characterData: true });
}
const store = g.__bayStore;
if (store.queued.length) post("result", JSON.stringify(store.queued.shift()));
else store.waiting = (id) => post("result", JSON.stringify(id));
"#;

pub fn is_store_page(url: &str) -> bool {
    url.starts_with("https://chromewebstore.google.com/")
}

/// The store pages with the script waiting in them, by tab: the address each was at.
#[derive(Debug, Default)]
pub struct StorePages {
    listening: HashMap<String, String>,
}

impl StorePages {
    /// The tabs to run the script in now: loaded store pages not waiting yet. A tab that left its page or loads it
    /// again is forgotten, for the script to run anew.
    pub fn follow(&mut self, b: &Browser) -> Vec<String> {
        let loading = |id: &str| b.live.get(id).is_some_and(|l| l.is_loading);
        self.listening
            .retain(|id, url| b.tabs.get(id).is_some_and(|t| t.url == *url) && !loading(id));
        let mut due: Vec<String> = b
            .tabs
            .values()
            .filter(|t| is_store_page(&t.url) && t.unloaded != Some(true) && !loading(&t.id))
            .filter(|t| !self.listening.contains_key(&t.id))
            .map(|t| t.id.clone())
            .collect();
        due.sort();
        for id in &due {
            self.listening.insert(id.clone(), b.tabs[id].url.clone());
        }
        due
    }

    /// The script answered for a tab (or its page went): whether it still counts, and the script may run again.
    pub fn answered(&mut self, tab_id: &str) -> bool {
        self.listening.remove(tab_id).is_some()
    }
}

/// The extension a page's Remove named.
pub fn removed_id(answer: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_str(answer?).ok()?;
    super::web_store_extension_id(value.as_str()?)
}
