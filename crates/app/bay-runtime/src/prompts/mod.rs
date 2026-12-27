//! The page's prompts (components/site/PermissionPrompts.tsx, permissions.ts, permissionRequests.ts,
//! DeviceChooser.tsx, components/AppDialog.tsx): what the engine asks of a tab, held per tab until answered, and the
//! answers to send back. JavaScript dialogs, sign-in for HTTP auth, file choosers and certificate errors are Chrome's
//! own (its tab-modal windows and interstitials), in both apps.

pub mod chooser;
pub mod dialog;
pub mod forms;
pub mod permission;

use std::collections::HashMap;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use chooser::{ChooserBody, ChooserEvent, ChooserState, Choosers, DeviceChooser, DeviceOption};
pub use dialog::{DialogAnswer, DialogKind, DialogRequest, Dialogs};
pub use forms::{AutofillAnswer, AutofillPrompt, PasswordAnswer, PasswordPrompt, PasswordState};
pub use permission::{
    PermissionAnswer, PermissionDescription, PermissionQueue, PermissionRequest, PermissionResult,
};

/// A report's payload, what's missing in it empty.
pub fn read<T: DeserializeOwned + Default>(payload: &Value) -> T {
    T::deserialize(payload).unwrap_or_default()
}

/// A site's name in a prompt: its host without "www.", else the origin as given.
pub fn host_of(origin: &str) -> String {
    url::Url::parse(origin)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| origin.to_owned())
}

/// An address's host as written, lowercased; empty without one (TabPageCard's hostOf).
fn raw_host(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else {
        return String::new();
    };
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    {
        return String::new();
    }
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// "Open “Codex”?": a site (or an OAuth redirect) sent the tab to another app's link (the page's "externalApp" event).
/// `app` is None when no app here opens it, which `message` says; `remember` is None when the choice can't be kept.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ExternalAppRequest {
    pub id: String,
    pub url: String,
    pub scheme: String,
    pub origin: Option<String>,
    pub app: Option<String>,
    pub app_path: Option<String>,
    /// The app's icon, as a data: URL.
    pub icon: Option<String>,
    pub message: Option<String>,
    pub remember: Option<String>,
}

impl ExternalAppRequest {
    pub fn title(&self) -> String {
        match &self.app {
            Some(app) => format!("Open {app}?"),
            None => "No app opens this link".to_owned(),
        }
    }

    /// Who asks; without an app, what's missing.
    pub fn message(&self) -> String {
        if self.app.is_none() {
            return self.message.clone().unwrap_or_default();
        }
        let who = self.site().unwrap_or_else(|| "This page".to_owned());
        format!("{who} wants to open this app.")
    }

    /// The box that keeps the answer, when it can be kept.
    pub fn always(&self) -> Option<String> {
        self.remember.as_ref()?;
        Some(format!("Always open links like this from {}", self.site()?))
    }

    fn site(&self) -> Option<String> {
        self.origin.as_deref().map(host_of)
    }
}

/// An external app prompt being shown, with its "always allow" box.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalAppState {
    pub request: ExternalAppRequest,
    pub always: bool,
}

/// The answer for the engine (resolveExternalApp).
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalAppAnswer {
    pub id: String,
    pub open: bool,
    pub remember: bool,
}

/// A pop-up the engine stopped (the page's "popupBlocked" event).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockedPopup {
    pub id: String,
    pub url: String,
    pub origin: String,
}

impl BlockedPopup {
    /// Its row's title: the address without its scheme.
    pub fn title(&self) -> String {
        let bare = self
            .url
            .strip_prefix("https://")
            .or_else(|| self.url.strip_prefix("http://"))
            .unwrap_or(&self.url);
        if bare.is_empty() {
            "about:blank".to_owned()
        } else {
            bare.to_owned()
        }
    }
}

/// How many pop-ups the prompt lists, the latest.
pub const POPUP_ROWS: usize = 5;

/// A tab's blocked pop-ups and whether their prompt is open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PopupsState {
    pub popups: Vec<BlockedPopup>,
    pub open: bool,
    pending_setting: Option<String>,
}

impl PopupsState {
    /// The rows the prompt lists, and how many more there are.
    pub fn rows(&self) -> (&[BlockedPopup], usize) {
        let more = self.popups.len().saturating_sub(POPUP_ROWS);
        (&self.popups[more..], more)
    }

    pub fn site(&self) -> String {
        self.popups
            .first()
            .map(|p| host_of(&p.origin))
            .unwrap_or_default()
    }

    pub fn message(&self) -> String {
        match self.popups.len() {
            1 => "Bay blocked a pop-up. You can still open it here.".to_owned(),
            count => format!("Bay blocked {count} pop-ups. You can still open them here."),
        }
    }
}

/// What a page going to another address leaves to answer (TabPageCard's onNavigation).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigated {
    pub permissions: Vec<PermissionAnswer>,
    /// An open-app prompt stays within a site, as Chrome's tab-modal dialogs do: one for another site is answered no.
    pub external_app: Option<ExternalAppAnswer>,
}

/// The kinds of prompt a page's pane shows, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptKind {
    Popups,
    Chooser,
    Permission,
    ExternalApp,
    Password,
    Autofill,
}

/// Every tab's prompts.
#[derive(Debug, Default)]
pub struct PagePrompts {
    pub permissions: PermissionQueue,
    pub choosers: Choosers,
    pub passwords: HashMap<String, PasswordState>,
    pub autofill: HashMap<String, AutofillPrompt>,
    pub external: HashMap<String, ExternalAppState>,
    pub popups: HashMap<String, PopupsState>,
    last_page: HashMap<String, String>,
}

impl PagePrompts {
    /// Chrome's password bubble for the tab (showPasswordPrompt).
    pub fn password_prompt(&mut self, tab_id: &str, prompt: PasswordPrompt) {
        match prompt.shown() {
            Some(state) => {
                self.passwords.insert(tab_id.to_owned(), state);
            }
            None => {
                self.passwords.remove(tab_id);
            }
        }
    }

    /// The answer to the tab's password prompt: what to send (the action and, for Save and Update, the username).
    pub fn answer_password(
        &mut self,
        tab_id: &str,
        answer: PasswordAnswer,
    ) -> Option<(PasswordAnswer, Option<String>)> {
        let state = self.passwords.remove(tab_id)?;
        let username = answer.sends_username().then(|| state.username().to_owned());
        Some((answer, username))
    }

    /// Chrome's address or card offer for the tab, or its closing (`prompt` None) once offer `id` went
    /// (showAutofillPrompt).
    pub fn autofill_prompt(&mut self, tab_id: &str, prompt: Option<AutofillPrompt>, id: i64) {
        match prompt {
            Some(prompt) => {
                self.autofill.insert(tab_id.to_owned(), prompt);
            }
            None => {
                if self.autofill.get(tab_id).is_some_and(|p| p.id == id) {
                    self.autofill.remove(tab_id);
                }
            }
        }
    }

    /// The answer to the tab's address or card offer: its id.
    pub fn answer_autofill(&mut self, tab_id: &str) -> Option<i64> {
        self.autofill.remove(tab_id).map(|p| p.id)
    }

    pub fn external_app(&mut self, tab_id: &str, request: ExternalAppRequest) {
        self.external.insert(
            tab_id.to_owned(),
            ExternalAppState {
                request,
                always: false,
            },
        );
    }

    /// Open or Cancel (answerExternalApp): "always" counts only with Open.
    pub fn answer_external_app(&mut self, tab_id: &str, open: bool) -> Option<ExternalAppAnswer> {
        let state = self.external.remove(tab_id)?;
        Some(ExternalAppAnswer {
            id: state.request.id,
            open,
            remember: open && state.always && state.request.remember.is_some(),
        })
    }

    /// A pop-up the engine stopped: true for the tab's first, when the prompt may open (if the site's pop-ups setting
    /// is still the default).
    pub fn popup_blocked(&mut self, tab_id: &str, popup: BlockedPopup) -> bool {
        let state = self.popups.entry(tab_id.to_owned()).or_default();
        if state.popups.is_empty() {
            state.pending_setting = Some(popup.id.clone());
        }
        state.popups.push(popup);
        state.popups.len() == 1
    }

    pub fn show_popups(&mut self, tab_id: &str, open: bool) {
        if let Some(state) = self.popups.get_mut(tab_id) {
            state.pending_setting = None;
            state.open = open && !state.popups.is_empty();
        }
    }

    /// Only the first blocked popup's outstanding lookup may open its prompt.
    pub fn popup_setting(&mut self, tab_id: &str, popup_id: &str, is_default: bool) {
        if let Some(state) = self.popups.get_mut(tab_id)
            && state.pending_setting.as_deref() == Some(popup_id)
        {
            state.pending_setting = None;
            state.open = is_default && !state.popups.is_empty();
        }
    }

    /// Always Deny, Only Once or Always Allow: every pop-up of the tab, which go with the prompt.
    pub fn take_popups(&mut self, tab_id: &str) -> Vec<BlockedPopup> {
        self.popups
            .remove(tab_id)
            .map(|s| s.popups)
            .unwrap_or_default()
    }

    /// One pop-up's row opened: it goes, and the prompt with the last.
    pub fn take_popup(&mut self, tab_id: &str, id: &str) -> Option<BlockedPopup> {
        let state = self.popups.get_mut(tab_id)?;
        let at = state.popups.iter().position(|p| p.id == id)?;
        state.pending_setting = None;
        let popup = state.popups.remove(at);
        if state.popups.is_empty() {
            self.popups.remove(tab_id);
        }
        Some(popup)
    }

    /// The tab's page reported its address: a new page (not a fragment) dismisses its permission requests and drops
    /// its pop-ups and password offer; an open-app prompt from another site is answered no.
    pub fn navigated(&mut self, tab_id: &str, url: &str) -> Navigated {
        let key = crate::capture::page_key(url).to_owned();
        let Some(last) = self.last_page.insert(tab_id.to_owned(), key.clone()) else {
            return Navigated::default();
        };
        if last == key {
            return Navigated::default();
        }
        let leaves_site = raw_host(url) != raw_host(&last);
        let external_app = if leaves_site {
            self.answer_external_app(tab_id, false)
        } else {
            None
        };
        self.popups.remove(tab_id);
        self.passwords.remove(tab_id);
        Navigated {
            permissions: self.permissions.dismiss_all(tab_id),
            external_app,
        }
    }

    /// The tab went: what it was asking is dismissed.
    pub fn tab_closed(&mut self, tab_id: &str) -> Navigated {
        self.last_page.remove(tab_id);
        self.passwords.remove(tab_id);
        self.autofill.remove(tab_id);
        self.popups.remove(tab_id);
        self.choosers.retain_tabs(|t| t != tab_id);
        Navigated {
            permissions: self.permissions.dismiss_all(tab_id),
            external_app: self.answer_external_app(tab_id, false),
        }
    }

    /// The prompt over the tab's page. The rest wait for it, what the page itself is waiting on before what's only
    /// offered.
    pub fn showing(&self, tab_id: &str) -> Option<PromptKind> {
        if self.popups.get(tab_id).is_some_and(|p| p.open) {
            Some(PromptKind::Popups)
        } else if self.choosers.get(tab_id).is_some() {
            Some(PromptKind::Chooser)
        } else if self.permissions.showing(tab_id).is_some() {
            Some(PromptKind::Permission)
        } else if self.external.contains_key(tab_id) {
            Some(PromptKind::ExternalApp)
        } else if self.passwords.contains_key(tab_id) {
            Some(PromptKind::Password)
        } else if self.autofill.contains_key(tab_id) {
            Some(PromptKind::Autofill)
        } else {
            None
        }
    }

    /// The tabs with anything held here.
    pub fn tabs(&self) -> Vec<String> {
        let mut tabs: Vec<String> = self
            .passwords
            .keys()
            .chain(self.autofill.keys())
            .chain(self.external.keys())
            .chain(self.popups.keys())
            .chain(self.last_page.keys())
            .chain(self.choosers.tabs().map(|(t, _)| t))
            .chain(self.permissions.tabs())
            .cloned()
            .collect();
        tabs.sort();
        tabs.dedup();
        tabs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn external(remember: bool) -> ExternalAppRequest {
        ExternalAppRequest {
            id: "x1".into(),
            url: "codex://open".into(),
            scheme: "codex".into(),
            origin: Some("https://www.a.test".into()),
            app: Some("Codex".into()),
            message: Some("https://www.a.test wants to open this application.".into()),
            remember: remember.then(|| "Always allow".into()),
            ..Default::default()
        }
    }

    #[test]
    fn another_app_is_asked_for_by_name_and_site() {
        let mut request = external(true);
        assert_eq!(request.title(), "Open Codex?");
        assert_eq!(request.message(), "a.test wants to open this app.");
        assert_eq!(
            request.always().as_deref(),
            Some("Always open links like this from a.test")
        );
        assert!(external(false).always().is_none());
        request.origin = None;
        assert_eq!(request.message(), "This page wants to open this app.");
        assert!(request.always().is_none());
        request.app = None;
        request.message = Some("Your Mac doesn’t have an app for “x:” links.".into());
        assert_eq!(request.title(), "No app opens this link");
        assert_eq!(
            request.message(),
            "Your Mac doesn’t have an app for “x:” links."
        );
    }

    fn popup(id: &str) -> BlockedPopup {
        BlockedPopup {
            id: id.into(),
            url: format!("https://ads.example/{id}"),
            origin: "https://www.news.example".into(),
        }
    }

    #[test]
    fn hosts_drop_www_and_fall_back_to_the_origin() {
        assert_eq!(host_of("https://www.a.example:8080/x"), "a.example");
        assert_eq!(host_of("http://127.0.0.1:8765"), "127.0.0.1");
        assert_eq!(host_of("file:///tmp/x"), "file:///tmp/x");
        assert_eq!(raw_host("https://A.example/x?y"), "a.example");
        assert_eq!(raw_host("about:blank"), "");
    }

    #[test]
    fn always_allow_counts_only_with_open_and_where_it_can_be_kept() {
        let mut p = PagePrompts::default();
        p.external_app("t", external(true));
        p.external.get_mut("t").unwrap().always = true;
        assert_eq!(
            p.answer_external_app("t", true),
            Some(ExternalAppAnswer {
                id: "x1".into(),
                open: true,
                remember: true
            })
        );
        assert!(p.answer_external_app("t", true).is_none());
        p.external_app("t", external(true));
        p.external.get_mut("t").unwrap().always = true;
        assert!(!p.answer_external_app("t", false).unwrap().remember);
        p.external_app("t", external(false));
        p.external.get_mut("t").unwrap().always = true;
        assert!(!p.answer_external_app("t", true).unwrap().remember);
    }

    #[test]
    fn a_tab_shows_one_prompt_and_the_others_wait() {
        let mut p = PagePrompts::default();
        assert_eq!(p.showing("t"), None);
        p.external_app("t", external(false));
        assert_eq!(p.showing("t"), Some(PromptKind::ExternalApp));
        p.permissions.request(
            Some("t"),
            PermissionRequest {
                id: "p1".into(),
                ..Default::default()
            },
        );
        assert_eq!(p.showing("t"), Some(PromptKind::Permission));
        p.popup_blocked("t", popup("one"));
        assert_eq!(p.showing("t"), Some(PromptKind::Permission), "not open yet");
        p.show_popups("t", true);
        assert_eq!(p.showing("t"), Some(PromptKind::Popups));
        p.show_popups("t", false);
        p.permissions.dismiss_all("t");
        assert_eq!(p.showing("t"), Some(PromptKind::ExternalApp));
        assert_eq!(p.showing("other"), None);
    }

    #[test]
    fn a_new_page_clears_its_prompts_and_an_open_app_prompt_stays_within_its_site() {
        let mut p = PagePrompts::default();
        assert_eq!(p.navigated("t", "https://a.test/one"), Navigated::default());
        p.permissions.request(
            Some("t"),
            PermissionRequest {
                id: "p1".into(),
                ..Default::default()
            },
        );
        p.external_app("t", external(false));
        p.popup_blocked("t", popup("1"));
        // A fragment is the same page.
        assert_eq!(
            p.navigated("t", "https://a.test/one#top"),
            Navigated::default()
        );
        assert!(p.permissions.showing("t").is_some() && p.popups.contains_key("t"));
        let n = p.navigated("t", "https://a.test/two");
        assert_eq!(n.permissions.len(), 1);
        assert!(n.external_app.is_none());
        assert!(p.external.contains_key("t") && !p.popups.contains_key("t"));
        let n = p.navigated("t", "https://b.test/");
        assert_eq!(n.external_app.map(|a| a.open), Some(false));
        assert_eq!(p.showing("t"), None);
    }

    #[test]
    fn the_first_blocked_popup_asks_and_rows_list_the_latest_five() {
        let mut p = PagePrompts::default();
        assert!(p.popup_blocked("t", popup("1")));
        for i in 2..=7 {
            assert!(!p.popup_blocked("t", popup(&i.to_string())));
        }
        p.show_popups("t", true);
        let state = &p.popups["t"];
        assert!(state.open);
        assert_eq!(state.site(), "news.example");
        let (rows, more) = state.rows();
        assert_eq!((rows.len(), more), (5, 2));
        assert_eq!(rows[0].title(), "ads.example/3");
        assert_eq!(p.take_popup("t", "3").map(|x| x.id), Some("3".into()));
        assert_eq!(p.take_popups("t").len(), 6);
        assert_eq!(p.showing("t"), None);
        let blank = BlockedPopup::default();
        assert_eq!(blank.title(), "about:blank");
    }

    #[test]
    fn popup_setting_replies_cannot_open_replaced_or_dismissed_prompts() {
        let mut p = PagePrompts::default();
        p.popup_blocked("t", popup("old"));
        p.take_popups("t");
        p.popup_blocked("t", popup("new"));
        p.popup_setting("t", "old", true);
        assert!(!p.popups["t"].open);
        p.show_popups("t", false);
        p.popup_setting("t", "new", true);
        assert!(!p.popups["t"].open);
    }

    #[test]
    fn only_the_current_pages_first_popup_reply_can_change_the_prompt_once() {
        // bd7fb3b53. Deliver older lookups on either side of the current answer.
        for stale_before in 0..8 {
            for manual in [None, Some(true), Some(false)] {
                for default in [false, true] {
                    let mut p = PagePrompts::default();
                    let old = ["a", "b", "c"];
                    for id in old.into_iter().chain(["current"]) {
                        p.navigated("t", &format!("https://news.example/{id}"));
                        assert!(p.popup_blocked("t", popup(id)));
                    }
                    assert!(!p.popup_blocked("t", popup("later")));
                    if let Some(open) = manual {
                        p.show_popups("t", open);
                    }
                    for (i, id) in old.iter().enumerate() {
                        if stale_before & (1 << i) != 0 {
                            p.popup_setting("t", id, !manual.unwrap_or(false));
                        }
                    }
                    assert_eq!(p.popups["t"].open, manual.unwrap_or(false));
                    p.popup_setting("t", "current", default);
                    let expected = manual.unwrap_or(default);
                    assert_eq!(p.popups["t"].open, expected);
                    for (i, id) in old.iter().enumerate() {
                        if stale_before & (1 << i) == 0 {
                            p.popup_setting("t", id, !expected);
                        }
                    }
                    p.popup_setting("t", "later", !expected);
                    p.popup_setting("t", "current", !expected);
                    assert_eq!(p.popups["t"].open, expected);
                }
            }
        }
    }

    #[test]
    fn closing_and_reopening_the_popup_prompt_keeps_its_pending_rows() {
        let mut p = PagePrompts::default();
        p.popup_blocked("t", popup("1"));
        p.show_popups("t", true);
        p.show_popups("t", false);
        assert!(!p.popups["t"].open);
        assert_eq!(p.popups["t"].popups.len(), 1);
        p.show_popups("t", true);
        assert!(p.popups["t"].open);
        p.take_popup("t", "1");
        p.show_popups("t", true);
        assert!(!p.popups.contains_key("t"));
    }

    #[test]
    fn password_answers_send_the_chosen_username_only_to_save() {
        let mut p = PagePrompts::default();
        let prompt = PasswordPrompt {
            state: "update".into(),
            username: "ada".into(),
            usernames: vec!["ada".into(), "bo".into()],
            ..Default::default()
        };
        p.password_prompt("t", prompt.clone());
        p.passwords.get_mut("t").unwrap().chosen = Some("bo".into());
        assert_eq!(
            p.answer_password("t", PasswordAnswer::Update),
            Some((PasswordAnswer::Update, Some("bo".into())))
        );
        p.password_prompt("t", prompt.clone());
        assert_eq!(
            p.answer_password("t", PasswordAnswer::Nope),
            Some((PasswordAnswer::Nope, None))
        );
        p.password_prompt("t", prompt);
        p.password_prompt(
            "t",
            PasswordPrompt {
                state: "saved".into(),
                ..Default::default()
            },
        );
        assert!(p.passwords.is_empty());
    }

    #[test]
    fn an_offer_closes_only_by_its_own_id() {
        let mut p = PagePrompts::default();
        let offer = AutofillPrompt {
            id: 2,
            ..Default::default()
        };
        p.autofill_prompt("t", Some(offer), 2);
        p.autofill_prompt("t", None, 1);
        assert!(p.autofill.contains_key("t"));
        p.autofill_prompt("t", None, 2);
        assert!(p.answer_autofill("t").is_none());
    }

    #[test]
    fn a_closed_tab_dismisses_everything_it_asked() {
        let mut p = PagePrompts::default();
        p.permissions.request(
            Some("t"),
            PermissionRequest {
                id: "p1".into(),
                ..Default::default()
            },
        );
        p.external_app("t", external(true));
        let n = p.tab_closed("t");
        assert_eq!(n.permissions[0].result, PermissionResult::Dismiss);
        assert_eq!(n.external_app.map(|a| a.open), Some(false));
        assert!(p.tabs().is_empty());
    }
}
