//! Per-tab page prompts (permissions, choosers, passwords, autofill, external apps, blocked pop-ups).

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

pub fn read<T: DeserializeOwned + Default>(payload: &Value) -> T {
    T::deserialize(payload).unwrap_or_default()
}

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

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ExternalAppRequest {
    pub id: String,
    pub url: String,
    pub scheme: String,
    pub origin: Option<String>,
    pub app: Option<String>,
    pub app_path: Option<String>,
    pub icon: Option<String>,
    pub title: String,
    pub message: Option<String>,
    pub remember: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalAppState {
    pub request: ExternalAppRequest,
    pub always: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalAppAnswer {
    pub id: String,
    pub open: bool,
    pub remember: bool,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct BlockedPopup {
    pub id: String,
    pub url: String,
    pub origin: String,
}

impl BlockedPopup {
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

pub const POPUP_ROWS: usize = 5;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PopupsState {
    pub popups: Vec<BlockedPopup>,
    pub open: bool,
    pending_setting: Option<String>,
}

impl PopupsState {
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Navigated {
    pub permissions: Vec<PermissionAnswer>,
    pub external_app: Option<ExternalAppAnswer>,
}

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

    pub fn answer_password(
        &mut self,
        tab_id: &str,
        answer: PasswordAnswer,
    ) -> Option<(PasswordAnswer, Option<String>)> {
        let state = self.passwords.remove(tab_id)?;
        Some((
            answer,
            answer.sends_username().then(|| state.username().to_owned()),
        ))
    }

    pub fn autofill_prompt(&mut self, tab_id: &str, prompt: Option<AutofillPrompt>, id: i64) {
        match prompt {
            Some(p) => {
                self.autofill.insert(tab_id.to_owned(), p);
            }
            None if self.autofill.get(tab_id).is_some_and(|p| p.id == id) => {
                self.autofill.remove(tab_id);
            }
            None => {}
        }
    }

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

    pub fn answer_external_app(&mut self, tab_id: &str, open: bool) -> Option<ExternalAppAnswer> {
        let state = self.external.remove(tab_id)?;
        Some(ExternalAppAnswer {
            id: state.request.id,
            open,
            remember: open && state.always && state.request.remember.is_some(),
        })
    }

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

    pub fn popup_setting(&mut self, tab_id: &str, popup_id: &str, is_default: bool) {
        if let Some(state) = self.popups.get_mut(tab_id)
            && state.pending_setting.as_deref() == Some(popup_id)
        {
            state.pending_setting = None;
            state.open = is_default && !state.popups.is_empty();
        }
    }

    pub fn take_popups(&mut self, tab_id: &str) -> Vec<BlockedPopup> {
        self.popups
            .remove(tab_id)
            .map(|s| s.popups)
            .unwrap_or_default()
    }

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

    pub fn navigated(&mut self, tab_id: &str, url: &str) -> Navigated {
        let key = crate::capture::page_key(url).to_owned();
        let Some(last) = self.last_page.insert(tab_id.to_owned(), key.clone()) else {
            return Navigated::default();
        };
        if last == key {
            return Navigated::default();
        }
        let external_app = (raw_host(url) != raw_host(&last))
            .then(|| self.answer_external_app(tab_id, false))
            .flatten();
        self.popups.remove(tab_id);
        self.passwords.remove(tab_id);
        Navigated {
            permissions: self.permissions.dismiss_all(tab_id),
            external_app,
        }
    }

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

    pub fn has_any(&self, tab_id: &str) -> bool {
        self.permissions.showing(tab_id).is_some()
            || self.choosers.get(tab_id).is_some()
            || self.passwords.contains_key(tab_id)
            || self.autofill.contains_key(tab_id)
            || self.external.contains_key(tab_id)
            || self.popups.get(tab_id).is_some_and(|p| p.open)
    }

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

    fn ext(remember: bool) -> ExternalAppRequest {
        ExternalAppRequest {
            id: "x1".into(),
            url: "codex://open".into(),
            scheme: "codex".into(),
            app: Some("Codex".into()),
            title: "Open “Codex”?".into(),
            remember: remember.then(|| "Always allow".into()),
            ..Default::default()
        }
    }

    fn popup(id: &str) -> BlockedPopup {
        BlockedPopup {
            id: id.into(),
            url: format!("https://ads.example/{id}"),
            origin: "https://www.news.example".into(),
        }
    }

    #[test]
    fn hosts_external_app_and_navigation_lifecycle() {
        assert_eq!(host_of("https://www.a.example:8080/x"), "a.example");
        assert_eq!(host_of("http://127.0.0.1:8765"), "127.0.0.1");
        assert_eq!(host_of("file:///tmp/x"), "file:///tmp/x");
        assert_eq!(
            (raw_host("https://A.example/x?y"), raw_host("about:blank")),
            ("a.example".into(), "".into())
        );

        let mut p = PagePrompts::default();
        p.external_app("t", ext(true));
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
        p.external_app("t", ext(true));
        p.external.get_mut("t").unwrap().always = true;
        assert!(!p.answer_external_app("t", false).unwrap().remember);
        p.external_app("t", ext(false));
        p.external.get_mut("t").unwrap().always = true;
        assert!(!p.answer_external_app("t", true).unwrap().remember);

        assert_eq!(p.navigated("t", "https://a.test/one"), Navigated::default());
        p.permissions.request(
            Some("t"),
            PermissionRequest {
                id: "p1".into(),
                ..Default::default()
            },
        );
        p.external_app("t", ext(false));
        p.popup_blocked("t", popup("1"));
        assert_eq!(
            p.navigated("t", "https://a.test/one#top"),
            Navigated::default()
        );
        let n = p.navigated("t", "https://a.test/two");
        assert!(
            n.permissions.len() == 1
                && n.external_app.is_none()
                && p.external.contains_key("t")
                && !p.popups.contains_key("t")
        );
        assert_eq!(
            p.navigated("t", "https://b.test/")
                .external_app
                .map(|a| a.open),
            Some(false)
        );
        assert!(!p.has_any("t"));
    }

    #[test]
    fn popups_passwords_autofill_and_tab_close() {
        let mut p = PagePrompts::default();
        assert!(p.popup_blocked("t", popup("1")));
        for i in 2..=7 {
            assert!(!p.popup_blocked("t", popup(&i.to_string())));
        }
        p.show_popups("t", true);
        assert_eq!(
            (
                p.popups["t"].site().as_str(),
                p.popups["t"].rows().0.len(),
                p.popups["t"].rows().1
            ),
            ("news.example", 5, 2)
        );
        assert_eq!(p.popups["t"].rows().0[0].title(), "ads.example/3");
        assert_eq!(p.take_popup("t", "3").map(|x| x.id), Some("3".into()));
        assert_eq!(p.take_popups("t").len(), 6);
        assert_eq!(BlockedPopup::default().title(), "about:blank");

        p.popup_blocked("t", popup("old"));
        p.take_popups("t");
        p.popup_blocked("t", popup("new"));
        p.popup_setting("t", "old", true);
        assert!(!p.popups["t"].open);
        p.show_popups("t", false);
        p.popup_setting("t", "new", true);
        assert!(!p.popups["t"].open);

        let pw = PasswordPrompt {
            state: "update".into(),
            username: "ada".into(),
            usernames: vec!["ada".into(), "bo".into()],
            ..Default::default()
        };
        p.password_prompt("t", pw.clone());
        p.passwords.get_mut("t").unwrap().chosen = Some("bo".into());
        assert_eq!(
            p.answer_password("t", PasswordAnswer::Update),
            Some((PasswordAnswer::Update, Some("bo".into())))
        );
        p.password_prompt("t", pw.clone());
        assert_eq!(
            p.answer_password("t", PasswordAnswer::Nope),
            Some((PasswordAnswer::Nope, None))
        );
        p.password_prompt(
            "t",
            PasswordPrompt {
                state: "saved".into(),
                ..Default::default()
            },
        );
        assert!(p.passwords.is_empty());

        p.autofill_prompt(
            "t",
            Some(AutofillPrompt {
                id: 2,
                ..Default::default()
            }),
            2,
        );
        p.autofill_prompt("t", None, 1);
        assert!(p.autofill.contains_key("t"));
        p.autofill_prompt("t", None, 2);
        assert!(p.answer_autofill("t").is_none());

        p.permissions.request(
            Some("t"),
            PermissionRequest {
                id: "p1".into(),
                ..Default::default()
            },
        );
        p.external_app("t", ext(true));
        let n = p.tab_closed("t");
        assert_eq!(n.permissions[0].result, PermissionResult::Dismiss);
        assert_eq!(n.external_app.map(|a| a.open), Some(false));
        assert!(p.tabs().is_empty());
    }
}
