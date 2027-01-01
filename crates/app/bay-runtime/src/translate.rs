//! Translating a page with the Mac's own models (components/site/pageWorkService.ts, translateState.ts,
//! pageTranslator.ts): what language a page is in, the translation a tab runs and the token that ties it to one
//! document, the page's passages in batches, and what the app says of it. The app runs the job (bay-app translate);
//! everything here is plain and synchronous.

use std::collections::HashMap;

use serde_json::{Value, json};

/// Passages handed out at a time, and the characters they hold at most.
pub const BATCH: usize = 8;
pub const BATCH_CHARS: usize = 2000;
/// How often a translated page is read again for text that showed up since.
pub const FOLLOW_MS: u64 = 600;
/// Upper bound for adaptive idle follow polling on a visible, quiet translated tab.
pub const FOLLOW_MAX_MS: u64 = 30_000;
/// A translation that takes longer than this shows its progress.
pub const PROGRESS_AFTER_MS: u64 = 1200;
pub const PROGRESS_TOAST: &str = "translate-progress";

/// A progress toast belongs to one request and the window where it began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgressToast {
    pub window: String,
    pub key: String,
    generation: u64,
}

#[derive(Default)]
pub struct ProgressToasts(HashMap<String, ProgressToast>);

impl ProgressToasts {
    pub fn start(&mut self, tab: &str, window: &str, generation: u64) -> Option<ProgressToast> {
        self.0.insert(
            tab.to_owned(),
            ProgressToast {
                window: window.to_owned(),
                key: progress_key(tab, generation),
                generation,
            },
        )
    }

    /// A late completion cannot remove the next request's progress.
    pub fn finish(&mut self, tab: &str, generation: u64) -> Option<ProgressToast> {
        if self.get(tab, generation).is_some() {
            self.cancel(tab)
        } else {
            None
        }
    }

    pub fn get(&self, tab: &str, generation: u64) -> Option<&ProgressToast> {
        self.0.get(tab).filter(|p| p.generation == generation)
    }

    pub fn cancel(&mut self, tab: &str) -> Option<ProgressToast> {
        self.0.remove(tab)
    }

    pub fn closed(&mut self, open: impl Fn(&str) -> bool) -> Vec<ProgressToast> {
        let mut removed = Vec::new();
        self.0.retain(|tab, toast| {
            if open(tab) {
                true
            } else {
                removed.push(toast.clone());
                false
            }
        });
        removed
    }
}

pub fn progress_key(tab: &str, generation: u64) -> String {
    format!("{PROGRESS_TOAST}:{tab}:{generation}")
}
/// Text shorter than this is too little to tell a language by.
const DETECT_MIN_CHARS: usize = 40;

/// The translator the page runs (pageTranslator.ts): installed once per document, it hands out the page's passages,
/// puts translations in and takes them out again.
const INSTALL: &str = r##"const KEY = Symbol.for("bay.translator");
if (!window[KEY]) {
  const SKIP = "script,style,noscript,template,code,pre,kbd,samp,var,textarea,input,select,option,svg,math,iframe,[contenteditable]:not([contenteditable=false]),[translate=no],.notranslate";
  // What makes a passage: the text of one of these, minus the ones nested in it.
  const BLOCK = "p,li,dd,dt,td,th,caption,figcaption,blockquote,h1,h2,h3,h4,h5,h6,summary,legend,label,button,div,section,article,aside,header,footer,main,nav,form,fieldset,details,dialog,body";
  const LETTER = /\p{L}/u;
  const MAX_WATCHED = 20000;
  const MAX_TEXT = 2000;
  const MAX_PIECES = 40;
  // Text within this distance of the viewport counts as on screen.
  const MARGIN = 300;
  const skipCache = new WeakMap();
  const skipped = (el) => {
    if (!el) return true;
    let v = skipCache.get(el);
    if (v === undefined) skipCache.set(el, (v = !!el.closest(SKIP)));
    return v;
  };
  const blockCache = new WeakMap();
  const blockOf = (el) => {
    let b = blockCache.get(el);
    if (b === undefined) blockCache.set(el, (b = el.closest(BLOCK) || document.documentElement));
    return b;
  };
  const eligible = (n) => n.nodeType === 3 && n.nodeValue.length <= MAX_TEXT && LETTER.test(n.nodeValue) && !skipped(n.parentElement);
  const root = () => document.body || document.documentElement;
  const t = (window[KEY] = {
    active: false,
    token: null,
    seq: 0,
    done: 0,
    records: new Map(),
    byId: new Map(),
    queue: [],
    queued: new Set(),
    // Passages waiting to come near the viewport, and those that have.
    watched: new WeakSet(),
    shown: new WeakSet(),
    watchedCount: 0,
    observer: null,
    visibility: null,
    sample(probe, address) {
      if (address && address !== location.href) return null;
      if (probe) {
        // A same-document route change can leave an old translator installed.
        if (this.active && this.probe !== probe) this.revert();
        this.probe = probe;
        this.address = location.href;
      }
      const w = document.createTreeWalker(root(), NodeFilter.SHOW_TEXT);
      let text = "";
      for (let n = w.nextNode(), i = 0; n && text.length < 2500 && i < 20000; n = w.nextNode(), i++) if (eligible(n)) text += n.nodeValue.trim() + " ";
      return { lang: document.documentElement.lang || "", text, active: this.active };
    },
    enqueue(block) {
      if (this.queued.has(block)) return;
      this.queued.add(block);
      this.queue.push(block);
    },
    // Passages with text under 'node': queued now if on screen, else when they get there.
    track(node) {
      const blocks = new Set();
      if (node.nodeType === 3) {
        if (eligible(node)) blocks.add(blockOf(node.parentElement));
      } else if (node.nodeType === 1 && !skipped(node)) {
        const w = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
        for (let n = w.nextNode(); n; n = w.nextNode()) if (eligible(n)) blocks.add(blockOf(n.parentElement));
      }
      const top = -MARGIN, bottom = innerHeight + MARGIN;
      for (const b of blocks) {
        if (this.shown.has(b)) this.enqueue(b);
        else if (this.watched.has(b) || this.watchedCount >= MAX_WATCHED) continue;
        else {
          const r = b.getBoundingClientRect();
          if (r.bottom >= top && r.top <= bottom && (r.width || r.height)) {
            this.shown.add(b);
            this.enqueue(b);
          } else {
            this.watched.add(b);
            this.watchedCount++;
            this.visibility.observe(b);
          }
        }
      }
    },
    // A passage's text nodes that aren't translated yet (nested passages are their own).
    pieces(block) {
      const out = [];
      const w = document.createTreeWalker(block, NodeFilter.SHOW_TEXT);
      for (let n = w.nextNode(); n; n = w.nextNode()) if (eligible(n) && !this.records.has(n) && blockOf(n.parentElement) === block) out.push(n);
      return out;
    },
    start(token, probe) {
      if (probe && (probe !== this.probe || location.href !== this.address)) return false;
      if (this.active) return this.token === token;
      this.active = true;
      this.address = location.href.split("#")[0];
      this.token = token;
      this.visibility = new IntersectionObserver((entries) => {
        for (const e of entries) {
          if (!e.isIntersecting) continue;
          this.visibility.unobserve(e.target);
          this.watched.delete(e.target);
          this.shown.add(e.target);
          this.enqueue(e.target);
        }
      }, { rootMargin: MARGIN + "px 0px" });
      this.track(root());
      this.observer = new MutationObserver((mutations) => {
        for (const m of mutations) {
          if (m.type === "characterData") {
            const rec = this.records.get(m.target);
            if (rec && m.target.nodeValue === rec.applied) continue; // our own write
            if (rec) this.records.delete(m.target);
            this.track(m.target);
          } else for (const n of m.addedNodes) this.track(n);
        }
      });
      this.observer.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
      return true;
    },
    // Only for the translation that started here: a new document isn't translated behind your back.
    next(token, max, maxChars) {
      if (!this.active || this.identity() !== token) return { passages: [], more: false, gone: true, done: 0, total: 0 };
      const passages = [];
      let chars = 0;
      while (this.queue.length && passages.length < max && chars < maxChars) {
        const block = this.queue.shift();
        this.queued.delete(block);
        if (!block.isConnected) continue;
        const nodes = this.pieces(block);
        for (let i = 0; i < nodes.length; i += MAX_PIECES) {
          const pieces = [];
          for (const node of nodes.slice(i, i + MAX_PIECES)) {
            const id = ++this.seq;
            this.byId.set(id, node);
            this.records.set(node, { orig: node.nodeValue, applied: null });
            pieces.push([id, node.nodeValue]);
            chars += node.nodeValue.length;
          }
          passages.push([++this.seq, pieces]);
        }
      }
      this.done += passages.length;
      return { passages, more: this.queue.length > 0, gone: false, done: this.done, total: this.done + this.queue.length };
    },
    apply(results, token) {
      if (!this.active || this.identity() !== token) return false;
      let applied = false;
      for (const [id, text] of results) {
        const node = this.byId.get(id);
        this.byId.delete(id);
        const rec = node && this.records.get(node);
        if (!rec || !node.isConnected || node.nodeValue !== rec.orig || typeof text !== "string") continue;
        // The original's spacing at either end, else the translation's (which spaces pieces apart
        // where the source language had no spaces).
        const [, textLead, body, textTrail] = text.match(/^(\s*)([\s\S]*?)(\s*)$/);
        const origLead = rec.orig.match(/^\s*/)[0];
        const origTrail = rec.orig.match(/\s*$/)[0];
        rec.applied = (origLead || textLead) + body + (origTrail || textTrail);
        node.nodeValue = rec.applied;
        applied = true;
      }
      return applied ? true : null;
    },
    // The token this document's translation runs under. A document that was replaced has another one, or none.
    identity() {
      return location.href.split("#")[0] === this.address ? this.token : null;
    },
    revert() {
      this.active = false;
      this.token = null;
      if (this.observer) this.observer.disconnect();
      if (this.visibility) this.visibility.disconnect();
      this.observer = this.visibility = null;
      this.queue = [];
      this.queued = new Set();
      this.watched = new WeakSet();
      this.shown = new WeakSet();
      this.watchedCount = this.done = 0;
      for (const [node, rec] of this.records) if (rec.applied !== null && node.nodeValue === rec.applied) node.nodeValue = rec.orig;
      this.records.clear();
      this.byId.clear();
      return true;
    },
  });
}"##;

/// One of the translator's operations, with its arguments; installs the translator if absent and
/// answers with `post("result", json)`.
pub fn translator_call(op: &str, args: &[Value]) -> String {
    format!(
        "{INSTALL}\npost(\"result\", JSON.stringify(window[Symbol.for(\"bay.translator\")].{op}(...{})));",
        Value::Array(args.to_vec())
    )
}

/// Lightweight call to an already-installed page translator without resending `INSTALL`.
/// Answers `{"missing":true}` if the document navigated or never installed the translator.
pub fn translator_invoke(op: &str, args: &[Value]) -> String {
    format!(
        r#"const t=window[Symbol.for("bay.translator")];post("result",t?JSON.stringify(t.{op}(...{})):'{{"missing":true}}');"#,
        Value::Array(args.to_vec())
    )
}

/// Whether a `translator_invoke` reply reported that no translator is installed in the document.
pub fn is_missing(value: &Value) -> bool {
    value.get("missing").and_then(Value::as_bool) == Some(true)
}

/// Adaptive polling schedule for a translated tab following dynamic DOM additions or scrolling.
///
/// Active work resets the wait to [`FOLLOW_MS`]. Consecutive idle polls back off exponentially up
/// to [`FOLLOW_MAX_MS`]. Hidden (background) tabs pause completely until they become visible again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FollowSchedule {
    idle_streak: u32,
}

/// Next sleep strategy for a translated tab's follow loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowWait {
    /// Poll again after this many milliseconds (or earlier if woken by scroll, focus, or cancel).
    AfterMs(u64),
    /// Tab is hidden in the background: stay asleep until visibility changes or the job ends.
    Paused,
}

impl FollowSchedule {
    pub const fn new() -> Self {
        Self { idle_streak: 0 }
    }

    /// Record a poll that found and translated passages: return to the responsive base cadence.
    pub fn note_work(&mut self) {
        self.idle_streak = 0;
    }

    /// Record an empty poll: back off exponentially up to [`FOLLOW_MAX_MS`].
    pub fn note_idle(&mut self) {
        self.idle_streak = self.idle_streak.saturating_add(1);
    }

    /// Reset backoff when the user returns to or scrolls the tab.
    pub fn wake(&mut self) {
        self.idle_streak = 0;
    }

    /// Current poll delay in milliseconds for a visible tab.
    pub fn delay_ms(&self) -> u64 {
        let shift = self.idle_streak.min(10);
        FOLLOW_MS.saturating_mul(1u64 << shift).min(FOLLOW_MAX_MS)
    }

    /// Next wait action given whether the tab is currently visible in any window.
    pub fn next_wait(&self, visible: bool) -> FollowWait {
        if visible {
            FollowWait::AfterMs(self.delay_ms())
        } else {
            FollowWait::Paused
        }
    }
}

// MARK: Languages and sites

pub use bay_core::translation::{
    TranslationPlan, TranslationRules, site_of, translation_language as base_language,
};

/// The desktop uses its system language. Keep the rule controls in the phone catalog.
pub fn label(locale: &str, key: &str) -> String {
    let locale = bay_core::i18n::match_locale(Some(locale.to_owned()));
    bay_core::i18n::message(&locale, key).to_owned()
}

pub const PAIRS: &str = "translationPairs";

pub fn space_rules(browser: &bay_state::Browser, space: &str) -> TranslationRules {
    TranslationRules {
        pairs: browser
            .settings
            .value(PAIRS)
            .and_then(|v| v.get(space))
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        excluded_sites: Vec::new(),
    }
}

pub fn save_pairs(browser: &mut bay_state::Browser, space: &str, rules: &TranslationRules) {
    if bay_state::store::is_incognito_space(space) {
        return;
    }
    let mut all = browser
        .settings
        .value(PAIRS)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if rules.pairs.is_empty() {
        all.remove(space);
    } else {
        all.insert(space.to_owned(), json!(rules.pairs));
    }
    browser.update_settings([(PAIRS.to_owned(), Value::Object(all))]);
}

/// Whose list of never-translated sites a space uses: a private window follows the default space's.
fn list_owner<'a>(space_id: &'a str, default_space_id: &'a str) -> &'a str {
    if bay_state::store::is_incognito_space(space_id) {
        default_space_id
    } else {
        space_id
    }
}

/// Whether the person never wants this page's site translated (isNeverTranslated). `sites` is the
/// neverTranslateSites setting.
pub fn is_never_translated(
    sites: Option<&Value>,
    default_space_id: &str,
    space_id: &str,
    url: &str,
) -> bool {
    let host = site_of(url);
    !host.is_empty()
        && sites
            .and_then(|s| s.get(list_owner(space_id, default_space_id)))
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|h| h.as_str() == Some(&host)))
}

/// Whether this tab inherits a translation exclusion for its current site.
pub fn never_translate_tab(browser: &bay_state::Browser, tab: &str) -> bool {
    browser.tabs.get(tab).is_some_and(|t| {
        is_never_translated(
            browser.settings.value("neverTranslateSites"),
            browser.settings.str("defaultSpaceId").unwrap_or("default"),
            &t.space_id,
            &t.url,
        )
    })
}

/// The neverTranslateSites setting with the page's site added to the space's list, or taken off it
/// (setNeverTranslate). None for a private window or a page with no site.
pub fn never_translate_sites(
    sites: Option<&Value>,
    space_id: &str,
    url: &str,
    never: bool,
) -> Option<Value> {
    let host = site_of(url);
    if host.is_empty() || bay_state::store::is_incognito_space(space_id) {
        return None;
    }
    let mut all = sites
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut list: Vec<Value> = all
        .get(space_id)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|h| h.as_str() != Some(&host))
        .cloned()
        .collect();
    if never {
        list.push(json!(host));
    }
    all.insert(space_id.to_owned(), Value::Array(list));
    Some(Value::Object(all))
}

/// What a page says about itself: its declared language, some of its text, and whether it's being translated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub lang: String,
    pub text: String,
    pub active: bool,
}

impl Sample {
    pub fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            lang: value.get("lang")?.as_str().unwrap_or_default().to_owned(),
            text: value.get("text")?.as_str().unwrap_or_default().to_owned(),
            active: value
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    /// The text the Mac is asked to tell the language of, when there's enough of it.
    pub fn detectable(&self) -> Option<String> {
        (self.text.chars().count() >= DETECT_MIN_CHARS)
            .then(|| self.text.chars().take(3000).collect())
    }

    /// The page's language: the Mac's guess from its text, else what the page declares.
    pub fn language(&self, detected: Option<&str>) -> Option<String> {
        detected
            .filter(|d| !d.is_empty())
            .map(str::to_owned)
            .or_else(|| (!self.lang.is_empty()).then(|| self.lang.chars().take(20).collect()))
    }
}

/// The language to offer translating from: the page's, when the person doesn't read it.
pub fn source_language(language: Option<&str>, user_languages: &[String]) -> Option<String> {
    let language = language?;
    let base = base_language(language);
    (!user_languages.iter().any(|l| base_language(l) == base)).then(|| language.to_owned())
}

/// The language the app translates into unless the person picks another: the first one they read.
pub fn default_target(user_languages: &[String]) -> String {
    base_language(user_languages.first().map_or("en", String::as_str))
}

/// The languages to offer: one for each base language (its shortest id), by name.
pub fn language_options(ids: &[String], name: impl Fn(&str) -> String) -> Vec<(String, String)> {
    let mut best: Vec<(String, String)> = Vec::new();
    for id in ids {
        let key = base_language(id);
        match best.iter_mut().find(|(k, _)| *k == key) {
            Some((_, current)) if id.len() < current.len() => current.clone_from(id),
            Some(_) => {}
            None => best.push((key, id.clone())),
        }
    }
    let mut options: Vec<(String, String)> = best
        .into_iter()
        .map(|(_, id)| {
            let n = name(&id);
            (id, n)
        })
        .collect();
    options.sort_by_key(|a| a.1.to_lowercase());
    options
}

// MARK: Batches

/// A passage: its id and its pieces of text, each with the id the page knows it by.
pub type Passage = (u64, Vec<(u64, String)>);
pub type AppliedText = Vec<(u64, String)>;

/// The passages the page hands out, and how far it has come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub passages: Vec<Passage>,
    pub more: bool,
    /// The document that answered isn't the one the translation started on.
    pub gone: bool,
    pub done: u64,
    pub total: u64,
}

impl Batch {
    /// The page's answer, trusted no further than its shape: a few passages of a few strings each.
    pub fn parse(value: &Value) -> Option<Self> {
        let passages = value.get("passages")?.as_array()?;
        let passages = passages
            .iter()
            .take(BATCH * 4)
            .filter_map(|p| {
                let p = p.as_array()?;
                let id = p.first()?.as_u64()?;
                let pieces = p
                    .get(1)?
                    .as_array()?
                    .iter()
                    .filter_map(|x| {
                        let x = x.as_array()?;
                        Some((x.first()?.as_u64()?, x.get(1)?.as_str()?.to_owned()))
                    })
                    .take(40)
                    .collect();
                Some((id, pieces))
            })
            .collect();
        let number = |k: &str| value.get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Self {
            passages,
            more: value.get("more").and_then(Value::as_bool).unwrap_or(false),
            gone: value.get("gone").and_then(Value::as_bool).unwrap_or(false),
            done: number("done"),
            total: number("total"),
        })
    }

    /// Each passage's pieces, for the Mac to translate together.
    pub fn blocks(&self) -> Vec<Vec<String>> {
        self.passages
            .iter()
            .map(|(_, pieces)| pieces.iter().map(|(_, t)| t.clone()).collect())
            .collect()
    }

    /// The translations the Mac kept passage by passage, and the pieces it didn't (to translate one by one).
    pub fn split(&self, whole: &[Option<Vec<String>>]) -> (AppliedText, AppliedText) {
        let (mut out, mut loose) = (Vec::new(), Vec::new());
        for (i, (_, pieces)) in self.passages.iter().enumerate() {
            match whole.get(i).and_then(Option::as_ref) {
                Some(parts) if parts.len() == pieces.len() => {
                    out.extend(
                        pieces
                            .iter()
                            .zip(parts)
                            .map(|((id, _), t)| (*id, t.clone())),
                    );
                }
                _ => loose.extend(pieces.iter().cloned()),
            }
        }
        (out, loose)
    }
}

/// Atomic outcome of `next(token, max, maxChars)` on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum NextReply {
    /// Active document with matching token; `passages` may be empty when idle.
    Batch(Batch),
    /// Document navigated or another translation took over.
    Stale,
    /// `window[Symbol.for("bay.translator")]` is absent on the current document.
    Missing,
}

impl NextReply {
    pub fn parse(value: &Value) -> Option<Self> {
        if is_missing(value) {
            return Some(Self::Missing);
        }
        let batch = Batch::parse(value)?;
        if batch.gone {
            Some(Self::Stale)
        } else {
            Some(Self::Batch(batch))
        }
    }
}

/// Atomic outcome of `apply(results, token)` on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyReply {
    /// At least one text node was updated.
    Applied,
    /// Token matched, but the site replaced every node in this batch before apply ran.
    Unchanged,
    /// Token mismatched or translator became inactive.
    Stale,
    /// `window[Symbol.for("bay.translator")]` is absent on the current document.
    Missing,
}

impl ApplyReply {
    pub fn parse(value: &Value) -> Option<Self> {
        if is_missing(value) {
            return Some(Self::Missing);
        }
        match value {
            Value::Bool(true) => Some(Self::Applied),
            Value::Null => Some(Self::Unchanged),
            Value::Bool(false) => Some(Self::Stale),
            _ => None,
        }
    }
}

/// The Mac's per-passage answer (translate.blocks): an array of string arrays, null where a passage came apart.
pub fn parse_blocks(value: &Value) -> Vec<Option<Vec<String>>> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| {
            b.as_array().map(|parts| {
                parts
                    .iter()
                    .map(|p| p.as_str().unwrap_or_default().to_owned())
                    .collect()
            })
        })
        .collect()
}

/// The checks' stand-in for the Mac's models (BAY_FAKE_TRANSLATOR): the text, marked with the language it was put
/// into, its spacing kept.
pub fn fake_translation(text: &str, target: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return text.to_owned();
    }
    let lead = &text[..text.len() - text.trim_start().len()];
    let trail = &text[text.trim_end().len()..];
    format!("{lead}[{target}] {trimmed}{trail}")
}

// MARK: A tab's translation

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Translating,
    Translated,
}

/// What the app shows of a tab's translation (TranslateState).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TranslateState {
    /// The language the page is in, when it's one to offer translating from.
    pub source: Option<String>,
    pub status: Status,
    pub needs_download: bool,
    pub target: Option<String>,
    /// The token the running translation owns: a page translated again has another one.
    pub token: Option<String>,
}

impl TranslateState {
    /// Whether the address field offers Translate (or Show Original).
    pub fn offered(&self) -> bool {
        self.source.is_some() || self.status != Status::Idle
    }
}

/// What came of a translation the app asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Translated { target: String },
    Unsupported { source: String, target: String },
    SameLanguage { target: String },
    UnknownLanguage,
    Unavailable,
    Stopped,
    Failed { reason: String },
}

/// The toast for an outcome (translatePage), with `name` naming a language.
pub fn outcome_text(outcome: &Outcome, name: impl Fn(&str) -> String) -> Option<String> {
    Some(match outcome {
        Outcome::Translated { target } => format!("Translated to {}", name(target)),
        Outcome::Unsupported { source, target } => format!(
            "Translation error ({} to {} isn\u{2019}t available)",
            name(source),
            name(target)
        ),
        Outcome::SameLanguage { target } => {
            format!(
                "Translation error (the page is already in {})",
                name(target)
            )
        }
        Outcome::UnknownLanguage => {
            "Translation error (can\u{2019}t tell the page\u{2019}s language)".to_owned()
        }
        Outcome::Failed { reason } => format!("Translation error ({reason})"),
        Outcome::Unavailable | Outcome::Stopped => return None,
    })
}

/// The progress toast, once a translation has taken a while: its title and percentage.
pub fn progress_text(
    done: u64,
    total: u64,
    elapsed_ms: u64,
    target_name: &str,
) -> Option<(String, String)> {
    if elapsed_ms < PROGRESS_AFTER_MS || total == 0 {
        return None;
    }
    let percent = ((done as f64 / total as f64) * 100.).round().min(99.);
    Some((
        format!("Translating to {target_name}\u{2026}"),
        format!("{percent}%"),
    ))
}

/// What came of putting a page's own text back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reverted {
    pub source: Option<String>,
    pub translated: bool,
}

/// Every tab's translation, and the tokens that tie a running one to its document.
#[derive(Default)]
pub struct Translations {
    states: HashMap<String, TranslateState>,
    seq: u64,
}

impl Translations {
    pub fn state(&self, tab_id: &str) -> TranslateState {
        self.states.get(tab_id).cloned().unwrap_or_default()
    }

    fn entry(&mut self, tab_id: &str) -> &mut TranslateState {
        self.states.entry(tab_id.to_owned()).or_default()
    }

    /// The state still carries the job's token: a new translation, a revert or a closed tab ends the old one.
    pub fn ours(&self, tab_id: &str, token: &str) -> bool {
        self.states.get(tab_id).and_then(|s| s.token.as_deref()) == Some(token)
    }

    /// Whether the tab currently has an active (translating or translated) job.
    pub fn is_active(&self, tab_id: &str) -> bool {
        self.states
            .get(tab_id)
            .is_some_and(|s| s.status != Status::Idle)
    }

    /// A translation starts on the tab's document: its token, which the page keeps too.
    pub fn begin(&mut self, tab_id: &str, source: &str, target: &str, salt: u64) -> String {
        self.seq += 1;
        let token = format!("{:x}{:x}", salt, self.seq);
        *self.entry(tab_id) = TranslateState {
            source: Some(source.to_owned()),
            status: Status::Translating,
            needs_download: false,
            target: Some(target.to_owned()),
            token: Some(token.clone()),
        };
        token
    }

    /// The page's first run is translated: it's followed from now on.
    pub fn translated(&mut self, tab_id: &str, token: &str) {
        if self.ours(tab_id, token) {
            self.entry(tab_id).status = Status::Translated;
        }
    }

    /// The translation stopped, or its document was replaced: the tab is back to idle, its source kept.
    pub fn ended(&mut self, tab_id: &str, token: &str) {
        if self.ours(tab_id, token) {
            self.idle(tab_id);
        }
    }

    fn idle(&mut self, tab_id: &str) {
        let s = self.entry(tab_id);
        s.status = Status::Idle;
        s.target = None;
        s.token = None;
    }

    /// Puts the page's own text back: what it was translated from, and whether it was.
    pub fn revert(&mut self, tab_id: &str) -> Reverted {
        let before = self.state(tab_id);
        self.idle(tab_id);
        Reverted {
            source: before.source,
            translated: before.status != Status::Idle,
        }
    }

    /// Forgets the language a page was in, without touching the page.
    pub fn forget_source(&mut self, tab_id: &str) {
        self.entry(tab_id).source = None;
    }

    /// The tab shows no web page: nothing to offer.
    pub fn clear(&mut self, tab_id: &str) {
        self.states.remove(tab_id);
    }

    /// The page was read for its language after it loaded: a replaced document ends a translation, and an idle tab
    /// offers its language (None: nothing to offer).
    pub fn detected(&mut self, tab_id: &str, active: bool, source: Option<String>) {
        if !active && self.state(tab_id).status == Status::Translated {
            self.idle(tab_id);
        }
        if self.state(tab_id).status == Status::Idle {
            self.entry(tab_id).source = source;
        }
    }

    pub fn needs_download(&mut self, tab_id: &str, missing: bool) {
        self.entry(tab_id).needs_download = missing;
    }

    /// Forgets the tabs that closed.
    pub fn retain(&mut self, open: impl Fn(&str) -> bool) {
        self.states.retain(|id, _| open(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_uses_its_space_translation_exclusions() {
        use bay_state::store::{CreateWindow, NewTab, resolve_typed};
        let mut browser = bay_state::Browser::new(resolve_typed, crate::clock::now_ms);
        let window = browser.create_window(CreateWindow::default());
        let tab = browser
            .new_tab(
                &window,
                NewTab {
                    url: Some("https://www.example.org/news".into()),
                    ..Default::default()
                },
            )
            .expect("example tab");
        assert!(!never_translate_tab(&browser, &tab));
        let space = &browser.tabs[&tab].space_id;
        let sites = serde_json::json!({ (space): ["example.org"] });
        browser.update_settings([("neverTranslateSites".into(), sites)]);
        assert!(never_translate_tab(&browser, &tab));
        assert!(!never_translate_tab(&browser, "missing"));
    }

    #[test]
    fn translation_pairs_are_scoped_to_a_space_and_never_saved_for_private_tabs() {
        let mut browser =
            bay_state::Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let mut choices = TranslationRules::default();
        choices.set_pair("es", "fr", true);
        save_pairs(&mut browser, "work", &choices);
        save_pairs(&mut browser, "incognito:1", &choices);
        assert_eq!(space_rules(&browser, "work"), choices);
        assert!(space_rules(&browser, "home").pairs.is_empty());
        assert!(space_rules(&browser, "incognito:1").pairs.is_empty());
        browser.settings.forget_space("work", "home");
        assert!(space_rules(&browser, "work").pairs.is_empty());
    }

    #[test]
    fn a_language_is_its_base_and_chinese_keeps_its_script() {
        assert_eq!(base_language("fr-CA"), "fr");
        assert_eq!(base_language("EN_us"), "en");
        assert_eq!(base_language("zh-TW"), "zh-Hant");
        assert_eq!(base_language("zh-Hant-HK"), "zh-Hant");
        assert_eq!(base_language("zh"), "zh-Hans");
        assert_eq!(default_target(&[]), "en");
        assert_eq!(default_target(&["de-DE".into()]), "de");
    }

    #[test]
    fn only_web_pages_have_a_site() {
        assert_eq!(site_of("https://www.lemonde.fr/a"), "lemonde.fr");
        assert_eq!(site_of("http://a.example:8080/"), "a.example");
        assert_eq!(site_of("file:///tmp/a.html"), "");
        assert_eq!(site_of("bay://settings"), "");
    }
}
