//! Moving pages between Chromium and WebKit (lib/pageEngines.ts; bay_state's engines say which a tab is in). A move
//! reloads the page in the other engine's view (`Pages` keys a tab's view by its engine); each engine keeps its own
//! sign-ins. What waits for the page, the person or an engine is the app's (bay-app's page_engines).

pub mod sign_ins;
pub mod visits;

use std::collections::{BTreeMap, HashMap, HashSet};

use bay_core::input::url::parse_url;
use bay_state::Browser;
use bay_state::store::{CHROMIUM, Settings, WEBKIT, site_domain_of, site_of, tab_pick};
use serde_json::Value;

use sign_ins::{PageStorage, write_storage_script};
use visits::Visits;

use crate::capture::page_key;

/// How long a switch waits for the site's cookies to reach the other engine.
pub const CARRY_DEADLINE_MS: u64 = 1500;
/// How long the app waits for a page to say whether it holds unsaved work.
pub const UNSAVED_WORK_TIMEOUT_MS: u64 = 1500;
/// A redirect chain across sites with different engines can't bounce a tab between them.
const SITE_MOVE_SPACING_MS: f64 = 10_000.;
const SCROLL_TIMEOUT_MS: u32 = 3000;
/// The moves left for tabs awake in the background, beside the session: one Bay quits before survives.
pub const MOVES_DOC: &str = "engine-moves.json";

/// Whether the page holds input a reload would lose (pageWorkService.ts UNSAVED_WORK).
pub const UNSAVED_WORK: &str = r#"(() => {
  const fields = Array.from(document.querySelectorAll("input:not([type=hidden]):not([type=password]):not([type=submit]):not([type=button]), textarea, select"));
  const changed = (f) => f.type === "checkbox" || f.type === "radio" ? f.checked !== f.defaultChecked : f.tagName === "SELECT" ? Array.from(f.options).some((o) => o.selected !== o.defaultSelected) : f.value !== f.defaultValue;
  const editing = document.activeElement && document.activeElement.isContentEditable;
  post("result", JSON.stringify(fields.some(changed) || !!editing));
})()"#;

/// Where the page is scrolled.
pub const READ_SCROLL: &str =
    r#"post("result", JSON.stringify([window.scrollX, window.scrollY]));"#;

/// What opening a tab's page in an engine comes to.
#[derive(Clone, Debug, PartialEq)]
pub enum Opening {
    /// It's there already.
    There,
    /// It can't go there (no page, or one only Chromium shows).
    No,
    /// It moves, from this address.
    From(String),
}

pub fn opening(b: &Browser, tab_id: &str, engine: &str) -> Opening {
    let url = b.shown_address(tab_id);
    if !b.can_use_webkit(url) {
        Opening::No
    } else if b.tab_engine(tab_id) == engine {
        Opening::There
    } else {
        Opening::From(url.to_owned())
    }
}

/// A page moving: what a switch does with its cookies, storage, scroll and picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Carry {
    pub from: String,
    pub to: String,
    pub profile: String,
    /// The registrable domain the cookies are of.
    pub site: String,
    pub origin: String,
}

/// What moves with the tab's page from the engine it's in, when sign-ins come along and it isn't private.
pub fn carry_of(b: &Browser, tab_id: &str, from: &str, to: &str) -> Option<Carry> {
    if b.settings.value("engineSwitchCarriesSignIns") != Some(&Value::Bool(true)) {
        return None;
    }
    let t = b.tabs.get(tab_id)?;
    let url = b.shown_address(tab_id);
    let profile = b.engine_profile(&t.space_id);
    (!profile.starts_with("incognito")).then_some(())?;
    Some(Carry {
        from: from.to_owned(),
        to: to.to_owned(),
        profile,
        site: site_domain_of(url)?,
        origin: site_of(url).unwrap_or_default(),
    })
}

/// "netflix.com" for "https://www.netflix.com".
pub fn host_label(site: &str) -> String {
    let host = parse_url(site).map_or_else(|| site.to_owned(), |p| p.host);
    host.strip_prefix("www.").unwrap_or(&host).to_owned()
}

/// A Chromium page's protected video couldn't play: what the app does.
#[derive(Clone, Debug, PartialEq)]
pub enum ProtectedVideo {
    Nothing,
    /// Stay in Chromium and point the person to the component status.
    Explain,
    /// "Play <host> in WebKit?"
    Offer(String),
    Move {
        site: String,
    },
}

/// What the person answers "Play <host> in WebKit?": stay this time, open it there, or keep the site in Chromium.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfferAnswer {
    Stay,
    Open,
    Never,
}

/// What a page's navigation report leads to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigated {
    /// It went to another page: what was offered over the one before goes.
    pub new_page: bool,
    /// Run in the page, in order: its storage, then its scroll position.
    pub scripts: Vec<String>,
    /// The page has loaded: a picture held over it goes once it has painted.
    pub loaded: bool,
    /// The link's site opens in this engine: the page moves there, Back leading to this address.
    pub follow: Option<(String, String)>,
}

/// What a change to Settings › Advanced, or a tab coming on screen, leads to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Follow {
    /// Pages on screen that move now, asked about together.
    pub moves: Vec<(String, String)>,
    /// Pages coming on screen that move now, each asked about by itself.
    pub shown: Vec<(String, String)>,
    /// Sleeping tabs that took the other engine: their sites' sign-ins go along.
    pub carries: Vec<Carry>,
    /// The moves document changed.
    pub save: bool,
    /// The store changed.
    pub changed: bool,
}

struct Restoring {
    engine: String,
    x: f64,
    y: f64,
}

struct CarriedStorage {
    engine: String,
    origin: String,
    storage: PageStorage,
}

/// The engine moves' own state.
#[derive(Default)]
pub struct PageEngines {
    pub visits: Visits,
    /// Sites whose move was turned down to keep unsaved work: not moved again this run.
    declined: HashSet<String>,
    /// Reopen in Chromium can match the default, in which case the store needs no engine pick.
    /// Remember that explicit choice for fallback until this tab leaves the site.
    reopened_in_chromium: HashMap<String, String>,
    moving: HashSet<String>,
    site_moves: HashMap<String, f64>,
    /// Awake tabs in the background whose engine a settings change moved: they move when next shown, so a big session
    /// doesn't reload at once.
    pending: BTreeMap<String, String>,
    shown: HashSet<String>,
    restoring: HashMap<String, Restoring>,
    storage: HashMap<String, CarriedStorage>,
    /// Each view's page, by tab, with the view it's of.
    last_page: HashMap<String, (u64, String)>,
    prefs: Option<Settings>,
    webkit_on: bool,
}

const PREFS: [&str; 4] = [
    "engineMode",
    "defaultEngine",
    "siteEngines",
    "streamingInWebKit",
];

fn prefs_of(settings: &Settings) -> Settings {
    Settings(
        PREFS
            .iter()
            .filter_map(|key| Some(((*key).to_owned(), settings.value(key)?.clone())))
            .collect(),
    )
}

impl PageEngines {
    /// The moves left from the last run: a tab still wanting that engine takes it, asleep as every tab is at launch.
    pub fn start(&mut self, b: &mut Browser, document: Option<&str>) -> bool {
        self.prefs = Some(prefs_of(&b.settings));
        self.webkit_on = b.webkit_on();
        let moves: BTreeMap<String, String> = document
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_default();
        for (id, engine) in &moves {
            if b.tabs.contains_key(id)
                && b.wanted_engine(id) == *engine
                && b.tab_engine(id) != *engine
            {
                b.take_engine(id, engine);
            }
        }
        !moves.is_empty()
    }

    pub fn moves_document(&self) -> String {
        serde_json::to_string(&self.pending).unwrap_or_default()
    }

    /// Open tabs follow a change to Settings › Advanced: a tab in the engine the old settings wanted moves to the one the
    /// new settings want. A tab in another engine for a reason of its own (an opener's engine, a pick) stays. A sleeping
    /// tab just takes the new engine; a shown one moves now; one awake in the background moves when shown.
    pub fn follow(
        &mut self,
        b: &mut Browser,
        awake: &dyn Fn(&str) -> bool,
        shown: HashSet<String>,
    ) -> Follow {
        let mut out = Follow::default();
        let before = self.pending.len();
        let here = |id: &String| b.tabs.contains_key(id);
        self.pending.retain(|id, _| here(id));
        self.restoring.retain(|id, _| here(id));
        self.storage.retain(|id, _| here(id));
        self.last_page.retain(|id, _| here(id));
        self.site_moves.retain(|id, _| here(id));
        self.reopened_in_chromium.retain(|id, _| here(id));
        out.save = self.pending.len() != before;
        for id in self.visits.tabs() {
            if !b.tabs.contains_key(&id) {
                self.visits.close(&id);
            }
        }
        // WebKit switched off: its pages reopen in Chromium.
        if self.webkit_on && !b.webkit_on() {
            let webkit: Vec<String> = b
                .tabs
                .values()
                .filter(|t| t.engine.as_deref() == Some(WEBKIT))
                .map(|t| t.id.clone())
                .collect();
            out.changed = !webkit.is_empty();
            for id in webkit {
                b.take_engine(&id, CHROMIUM);
            }
        }
        self.webkit_on = b.webkit_on();
        let came: Vec<String> = shown.difference(&self.shown).cloned().collect();
        self.shown = shown;
        let prefs = prefs_of(&b.settings);
        if self.prefs.as_ref() != Some(&prefs) {
            if let Some(was) = self.prefs.replace(prefs) {
                self.settings_changed(b, &was, awake, &mut out);
            }
            return out;
        }
        for id in came {
            let Some(engine) = self.pending.remove(&id) else {
                continue;
            };
            out.save = true;
            // Only if nothing has moved it since.
            if b.wanted_engine(&id) == engine && b.tab_engine(&id) != engine {
                out.shown.push((id, engine));
            }
        }
        out
    }

    fn settings_changed(
        &mut self,
        b: &mut Browser,
        before: &Settings,
        awake: &dyn Fn(&str) -> bool,
        out: &mut Follow,
    ) {
        let ids: Vec<String> = b.tabs.keys().cloned().collect();
        for id in ids {
            let was = b.wanted_engine_under(before, &id);
            let wanted = b.wanted_engine(&id);
            if was == wanted || b.tabs[&id].engine.as_deref() != Some(was.as_str()) {
                continue;
            }
            if !awake(&id) {
                out.carries.extend(carry_of(b, &id, &was, &wanted));
                b.take_engine(&id, &wanted);
                out.changed = true;
            } else if self.shown.contains(&id) {
                out.moves.push((id, wanted));
            } else {
                self.pending.insert(id, wanted);
                out.save = true;
            }
        }
    }

    /// A page leaving for the other engine: where it's scrolled and what it stored, for when the other engine has loaded
    /// it.
    pub fn carry_page(
        &mut self,
        tab_id: &str,
        engine: &str,
        origin: &str,
        scroll: Option<(f64, f64)>,
        storage: Option<PageStorage>,
    ) {
        if let Some((x, y)) = scroll.filter(|(x, y)| *x > 0. || *y > 0.) {
            let restoring = Restoring {
                engine: engine.to_owned(),
                x,
                y,
            };
            self.restoring.insert(tab_id.to_owned(), restoring);
        }
        if let Some(storage) = storage.filter(|s| !s.is_empty()) {
            let carried = CarriedStorage {
                engine: engine.to_owned(),
                origin: origin.to_owned(),
                storage,
            };
            self.storage.insert(tab_id.to_owned(), carried);
        }
    }

    /// The tab's view (`token`, in `engine`) reported its page.
    pub fn navigated(
        &mut self,
        b: &Browser,
        tab_id: &str,
        token: u64,
        engine: &str,
        url: &str,
        is_loading: bool,
    ) -> Navigated {
        let mut out = Navigated::default();
        if url.is_empty() || url == "about:blank" {
            return out;
        }
        if let Some(domain) = self.reopened_in_chromium.get(tab_id)
            && (engine != CHROMIUM || site_domain_of(url).as_ref() != Some(domain))
        {
            self.reopened_in_chromium.remove(tab_id);
        }
        if !is_loading {
            out.loaded = true;
            if self.storage.get(tab_id).is_some_and(|s| s.engine == engine)
                && let Some(carried) = self.storage.remove(tab_id)
                && site_of(b.shown_address(tab_id)).as_deref() == Some(carried.origin.as_str())
            {
                out.scripts.push(write_storage_script(&carried.storage));
            }
            if self
                .restoring
                .get(tab_id)
                .is_some_and(|r| r.engine == engine)
                && let Some(at) = self.restoring.remove(tab_id)
            {
                out.scripts.push(scroll_script(at.x, at.y));
            }
        }
        let page = page_key(url).to_owned();
        let last = self
            .last_page
            .insert(tab_id.to_owned(), (token, page.clone()))
            .filter(|(view, _)| *view == token)
            .map(|(_, page)| page);
        if let Some(last) = last.filter(|last| *last != page) {
            out.new_page = true;
            let peek = b.tabs.get(tab_id).is_some_and(|t| t.peek_of.is_some());
            if !peek {
                out.follow = self
                    .site_choice(b, tab_id, engine, url, &last)
                    .map(|chosen| (chosen, last));
            }
        }
        out
    }

    /// A link followed in the tab to a site that needs another engine (a streaming site): the engine, at most once every
    /// ten seconds. Tabs a page opened keep their opener's engine.
    fn site_choice(
        &mut self,
        b: &Browser,
        tab_id: &str,
        engine: &str,
        url: &str,
        previous: &str,
    ) -> Option<String> {
        let site = site_of(url)?;
        if Some(&site) == site_of(previous).as_ref() || b.tabs.get(tab_id)?.opener_id.is_some() {
            return None;
        }
        // A subdomain change must not undo an explicit tab pick within the same site.
        if tab_pick(b.tabs.get(tab_id)?, url).is_some() {
            return None;
        }
        let chosen = b.chosen_engine(url).filter(|chosen| chosen != engine)?;
        let now = b.now();
        if self
            .site_moves
            .get(tab_id)
            .is_some_and(|at| now - at < SITE_MOVE_SPACING_MS)
        {
            return None;
        }
        self.site_moves.insert(tab_id.to_owned(), now);
        Some(chosen)
    }

    pub fn reopened(&mut self, tab_id: &str, engine: &str, domain: &str) {
        if engine == CHROMIUM {
            self.reopened_in_chromium
                .insert(tab_id.to_owned(), domain.to_owned());
        } else {
            self.reopened_in_chromium.remove(tab_id);
        }
    }

    /// A Chromium page's protected video couldn't play: it moves to WebKit, or offers to, as Settings › Advanced › Streaming sites › When
    /// protected video won't play says. A site or tab the person put in Chromium stays there.
    pub fn protected_video(&self, b: &Browser, tab_id: &str) -> ProtectedVideo {
        if self.moving.contains(tab_id) {
            return ProtectedVideo::Nothing;
        }
        self.video_policy(b, tab_id)
    }

    /// Recheck preferences while a move waits on an unsaved-work prompt or a storage transfer.
    pub fn allow_video_move(&self, b: &Browser, tab_id: &str, accepted: bool) -> bool {
        match self.video_policy(b, tab_id) {
            ProtectedVideo::Move { .. } => true,
            ProtectedVideo::Offer(_) => accepted,
            _ => false,
        }
    }

    fn video_policy(&self, b: &Browser, tab_id: &str) -> ProtectedVideo {
        let Some(t) = b.tabs.get(tab_id) else {
            return ProtectedVideo::Nothing;
        };
        let fallback = b.settings.str("protectedVideoFallback").unwrap_or("move");
        let Some(site) = site_of(&t.url) else {
            return ProtectedVideo::Nothing;
        };
        if b.tab_engine_str(tab_id) == WEBKIT || self.declined.contains(&site) {
            return ProtectedVideo::Nothing;
        }
        if !b.can_use_webkit(&t.url)
            || b.settings.engine_mode() == CHROMIUM
            || fallback == "stay"
            || b.site_rule(&t.url).as_deref() == Some(CHROMIUM)
            || tab_pick(t, &t.url) == Some(CHROMIUM)
            || self
                .reopened_in_chromium
                .get(tab_id)
                .is_some_and(|domain| site_domain_of(&t.url).as_ref() == Some(domain))
        {
            ProtectedVideo::Explain
        } else if fallback == "ask" {
            ProtectedVideo::Offer(host_label(&site))
        } else {
            ProtectedVideo::Move { site }
        }
    }

    /// The move for protected video is under way.
    pub fn video_moving(&mut self, tab_id: &str) -> bool {
        self.moving.insert(tab_id.to_owned())
    }

    /// It's over; one turned down isn't asked about again this run.
    pub fn video_finished(&mut self, tab_id: &str, site: &str, declined: bool) {
        self.moving.remove(tab_id);
        if declined {
            self.declined.insert(site.to_owned());
        }
    }

    /// The offer's answer: the site to open in WebKit now, if it was Open. Never also makes a rule for the site.
    pub fn offer_answered(
        &mut self,
        b: &Browser,
        tab_id: &str,
        answer: OfferAnswer,
    ) -> Option<String> {
        let site = site_of(&b.tabs.get(tab_id)?.url)?;
        if answer == OfferAnswer::Open {
            return Some(site);
        }
        self.declined.insert(site);
        None
    }
}

/// Scrolls the page back; one that builds itself after load isn't tall enough at once, so it tries for a few seconds.
fn scroll_script(x: f64, y: f64) -> String {
    format!(
        "(() => {{ const x = {x}, y = {y}, until = Date.now() + {SCROLL_TIMEOUT_MS}; const go = () => {{ window.scrollTo(x, y); if (Math.abs(window.scrollY - y) > 2 && Date.now() < until) setTimeout(go, 100); }}; go(); }})()"
    )
}

/// The question before a page moves with input that would be lost (mayLeavePage): its title, message and button.
pub fn leaving_question(engine: &str, back: bool) -> (String, String, String) {
    let name = bay_state::store::engine_name(engine);
    if back {
        return (
            "Go back to the previous page?".into(),
            format!("It opens in {name}, so changes you made on this page may not be saved."),
            "Go Back".into(),
        );
    }
    (
        format!("Open this page in {name}?"),
        format!("The page reloads in {name}, so changes you made on it may not be saved."),
        format!("Open in {name}"),
    )
}

/// The question when a settings change moves pages on screen that hold unsaved work: title, message, button and cancel.
pub fn settings_question(titles: &[String]) -> (String, String, &'static str, &'static str) {
    let list: Vec<String> = titles.iter().map(|t| format!("• {t}")).collect();
    let (title, them, action, cancel) = if titles.len() == 1 {
        (
            "Reload this page in the other engine?".to_owned(),
            "it",
            "Reload Page",
            "Keep It as It Is",
        )
    } else {
        (
            format!("Reload {} pages in other engines?", titles.len()),
            "them",
            "Reload Pages",
            "Keep Them as They Are",
        )
    };
    let message = format!(
        "Your Engines settings now open {them} elsewhere, which reloads {them}, so changes you made may not be saved:\n{}",
        list.join("\n")
    );
    (title, message, action, cancel)
}
