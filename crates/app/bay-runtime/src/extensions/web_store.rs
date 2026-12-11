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

/// The document and profiles that own a store script's Remove request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreContext {
    pub tab_id: String,
    pub window_id: String,
    pub profile: String,
    pub page_profile: String,
    pub document: (u64, u64),
    url: String,
}

impl StoreContext {
    pub fn capture(b: &Browser, tab_id: &str, document: (u64, u64)) -> Option<Self> {
        let tab = b.tabs.get(tab_id)?;
        let window = b.windows.get(&tab.window_id)?;
        // A window may now show another space while the old tab still belongs to it.
        if window.space_id != tab.space_id {
            return None;
        }
        Some(Self {
            tab_id: tab_id.to_owned(),
            window_id: tab.window_id.clone(),
            profile: super::extension_profile(b, Some(&tab.window_id)),
            page_profile: super::page_profile(b, &tab.window_id),
            document,
            url: tab.url.clone(),
        })
    }
}

/// One evaluation of the store script. Reinjection always gets a new listener identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreRequest {
    pub context: StoreContext,
    generation: u64,
}

/// The store pages with a script waiting in their current document.
#[derive(Debug, Default)]
pub struct StorePages {
    listening: HashMap<String, StoreRequest>,
    generation: u64,
}

impl StorePages {
    pub fn follow(
        &mut self,
        b: &Browser,
        document: impl Fn(&str) -> Option<(u64, u64)>,
    ) -> Vec<StoreRequest> {
        let context = |id: &str| {
            if b.live.get(id).is_some_and(|l| l.is_loading) {
                return None;
            }
            StoreContext::capture(b, id, document(id)?)
        };
        self.listening
            .retain(|id, request| context(id).as_ref() == Some(&request.context));
        let mut due: Vec<_> = b
            .tabs
            .values()
            .filter(|t| is_store_page(&t.url) && t.unloaded != Some(true))
            .filter(|t| !self.listening.contains_key(&t.id))
            .filter_map(|t| context(&t.id))
            .collect();
        due.sort_by(|a, b| a.tab_id.cmp(&b.tab_id));
        due.into_iter()
            .map(|context| {
                self.generation += 1;
                let request = StoreRequest {
                    context,
                    generation: self.generation,
                };
                self.listening
                    .insert(request.context.tab_id.clone(), request.clone());
                request
            })
            .collect()
    }

    /// An old callback must not consume a newer listener, even for the same tab and URL.
    pub fn answered(&mut self, request: &StoreRequest, current: Option<&StoreContext>) -> bool {
        if self.listening.get(&request.context.tab_id) != Some(request) {
            return false;
        }
        self.listening.remove(&request.context.tab_id);
        current == Some(&request.context)
    }
}

/// The extension a page's Remove named.
pub fn removed_id(answer: Option<&str>) -> Option<String> {
    let value: Value = serde_json::from_str(answer?).ok()?;
    super::web_store_extension_id(value.as_str()?)
}
