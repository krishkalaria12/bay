//! Chrome's offers after a form is sent (components/site/PermissionPrompts.tsx PasswordPrompt and AutofillPrompt): save
//! or update a password, an address or a card, in Chrome's words, and the answers the page view takes back.

use serde::Deserialize;
use serde_json::Value;

use super::host_of;

/// Chrome's password bubble (the page's "passwordPrompt" event): `state` is "save", "update" or "saved".
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PasswordPrompt {
    pub state: String,
    pub origin: String,
    pub username: String,
    pub password_length: u32,
    pub federation: String,
    pub usernames: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasswordAnswer {
    Save,
    Update,
    /// Never on This Site.
    Never,
    /// An update's Not Now.
    Nope,
    /// A save's Not Now, or the ✕.
    Dismiss,
}

impl PasswordAnswer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Update => "update",
            Self::Never => "never",
            Self::Nope => "nope",
            Self::Dismiss => "dismiss",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "save" => Self::Save,
            "update" => Self::Update,
            "never" => Self::Never,
            "nope" => Self::Nope,
            "dismiss" => Self::Dismiss,
            _ => return None,
        })
    }

    /// Save and Update send the username chosen with them.
    pub fn sends_username(self) -> bool {
        matches!(self, Self::Save | Self::Update)
    }
}

/// A password prompt being shown, with the username picked from an update's list.
#[derive(Clone, Debug, PartialEq)]
pub struct PasswordState {
    pub prompt: PasswordPrompt,
    pub chosen: Option<String>,
}

impl PasswordPrompt {
    /// What showPasswordPrompt keeps: nothing once Chrome says it saved.
    pub fn shown(self) -> Option<PasswordState> {
        (self.state != "saved").then_some(PasswordState {
            prompt: self,
            chosen: None,
        })
    }

    pub fn is_update(&self) -> bool {
        self.state == "update"
    }

    pub fn title(&self) -> String {
        if self.is_update() {
            "Update saved password?".to_owned()
        } else {
            format!("Save password for {}?", host_of(&self.origin))
        }
    }

    pub fn message(&self) -> String {
        if self.is_update() {
            format!("It will be auto-filled on {}", host_of(&self.origin))
        } else {
            "That way, it'll be auto-filled next time".to_owned()
        }
    }

    pub fn width(&self) -> f32 {
        if self.is_update() { 310. } else { 350. }
    }

    /// An update offered for one of several saved usernames: the list to pick from.
    pub fn choices(&self) -> &[String] {
        if self.is_update() && self.usernames.len() > 1 {
            &self.usernames
        } else {
            &[]
        }
    }

    /// The well's dots for the password (at most 16).
    pub fn dots(&self) -> String {
        "•".repeat(self.password_length.min(16) as usize)
    }

    /// The buttons, left to right, the last the primary one.
    pub fn buttons(&self) -> Vec<(&'static str, PasswordAnswer)> {
        if self.is_update() {
            vec![
                ("Not Now", PasswordAnswer::Nope),
                ("Update", PasswordAnswer::Update),
            ]
        } else {
            vec![
                ("Never on This Site", PasswordAnswer::Never),
                ("Not Now", PasswordAnswer::Dismiss),
                ("Save", PasswordAnswer::Save),
            ]
        }
    }
}

impl PasswordState {
    pub fn username(&self) -> &str {
        self.chosen.as_deref().unwrap_or(&self.prompt.username)
    }

    /// The well's first line: the username, else who it signed in with, else "No username".
    pub fn shown_username(&self) -> String {
        let name = self.username();
        if !name.is_empty() {
            name.to_owned()
        } else if !self.prompt.federation.is_empty() {
            format!("Signed in with {}", host_of(&self.prompt.federation))
        } else {
            "No username".to_owned()
        }
    }
}

/// One field an address update changes.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutofillChange {
    pub field: String,
    pub from: String,
    pub to: String,
}

/// Chrome's offer to save or update an address or card (the page's "autofillPrompt" event). `lines` is what gets
/// saved; an update lists its `changes` under `new_label` and `old_label` (empty when it only adds values).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AutofillPrompt {
    pub id: i64,
    /// "saveAddress", "updateAddress" or "saveCard".
    pub kind: String,
    pub origin: String,
    pub title: String,
    pub message: String,
    pub accept: String,
    pub decline: String,
    pub footer: String,
    pub lines: Vec<String>,
    pub changes: Vec<AutofillChange>,
    pub new_label: String,
    pub old_label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutofillAnswer {
    /// Saves (or updates).
    Accept,
    /// Chrome's "No thanks".
    Decline,
    /// Closed undecided.
    Dismiss,
}

impl AutofillAnswer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Decline => "decline",
            Self::Dismiss => "dismiss",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "accept" => Self::Accept,
            "decline" => Self::Decline,
            "dismiss" => Self::Dismiss,
            _ => return None,
        })
    }
}

/// A block of lines in the prompt's well, under an optional label.
#[derive(Clone, Debug, PartialEq)]
pub struct PromptLines {
    pub label: Option<String>,
    pub lines: Vec<String>,
}

/// An "autofillPrompt" event: the offer, or `{id, closed: true}` once offer `id` went.
pub fn parse_autofill_event(payload: &Value) -> (Option<AutofillPrompt>, i64) {
    let id = payload
        .get("id")
        .and_then(Value::as_i64)
        .unwrap_or_default();
    if payload.get("closed").and_then(Value::as_bool) == Some(true) {
        return (None, id);
    }
    (serde_json::from_value(payload.clone()).ok(), id)
}

impl AutofillPrompt {
    pub fn icon(&self) -> &'static str {
        if self.kind == "saveCard" {
            "creditcard.fill"
        } else {
            "mappin.and.ellipse"
        }
    }

    fn values(&self, to: bool) -> Vec<String> {
        self.changes
            .iter()
            .map(|c| if to { &c.to } else { &c.from })
            .filter(|v| !v.is_empty())
            .cloned()
            .collect()
    }

    /// The well's blocks: what gets saved; an update's new values over its old, labelled when it changes any.
    pub fn sections(&self) -> Vec<PromptLines> {
        if self.kind != "updateAddress" {
            return vec![PromptLines {
                label: None,
                lines: self.lines.clone(),
            }];
        }
        if self.new_label.is_empty() {
            return vec![PromptLines {
                label: None,
                lines: self.values(true),
            }];
        }
        let label = |l: &str| (!l.is_empty()).then(|| l.to_owned());
        vec![
            PromptLines {
                label: label(&self.new_label),
                lines: self.values(true),
            },
            PromptLines {
                label: label(&self.old_label),
                lines: self.values(false),
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn password(state: &str) -> PasswordPrompt {
        serde_json::from_value(json!({
            "state": state, "origin": "https://www.shop.example/", "username": "ada",
            "passwordLength": 22, "federation": "", "usernames": ["ada", "ada@work"]
        }))
        .unwrap()
    }

    #[test]
    fn a_save_offers_never_not_now_and_save() {
        let p = password("save");
        assert_eq!(p.title(), "Save password for shop.example?");
        assert_eq!(p.message(), "That way, it'll be auto-filled next time");
        let titles: Vec<&str> = p.buttons().iter().map(|b| b.0).collect();
        assert_eq!(titles, ["Never on This Site", "Not Now", "Save"]);
        assert_eq!(p.buttons()[1].1, PasswordAnswer::Dismiss);
        assert!(p.choices().is_empty());
        assert_eq!(p.dots().chars().count(), 16);
    }

    #[test]
    fn an_update_for_several_usernames_lets_one_be_picked() {
        let mut s = password("update").shown().unwrap();
        assert_eq!(s.prompt.title(), "Update saved password?");
        assert_eq!(s.prompt.message(), "It will be auto-filled on shop.example");
        assert_eq!(s.prompt.choices().len(), 2);
        assert_eq!(s.prompt.buttons()[0], ("Not Now", PasswordAnswer::Nope));
        s.chosen = Some("ada@work".into());
        assert_eq!(s.username(), "ada@work");
        assert!(PasswordAnswer::Update.sends_username());
        assert!(!PasswordAnswer::Never.sends_username());
    }

    #[test]
    fn a_saved_password_shows_nothing() {
        assert!(password("saved").shown().is_none());
    }

    #[test]
    fn the_well_names_a_federated_sign_in_or_no_username() {
        let mut p = password("save");
        p.username.clear();
        p.federation = "https://accounts.idp.example".into();
        assert_eq!(
            p.clone().shown().unwrap().shown_username(),
            "Signed in with accounts.idp.example"
        );
        p.federation.clear();
        assert_eq!(p.shown().unwrap().shown_username(), "No username");
    }

    #[test]
    fn an_offer_or_its_closing_is_read_from_the_event() {
        let (prompt, id) = parse_autofill_event(&json!({
            "id": 4, "kind": "saveCard", "origin": "https://pay.example", "title": "Save card?",
            "message": "", "accept": "Save", "decline": "No thanks", "footer": "",
            "lines": ["Visa ••1111 • 12/31"]
        }));
        let prompt = prompt.unwrap();
        assert_eq!((prompt.id, id), (4, 4));
        assert_eq!(prompt.icon(), "creditcard.fill");
        assert_eq!(
            prompt.sections(),
            [PromptLines {
                label: None,
                lines: vec!["Visa ••1111 • 12/31".into()]
            }]
        );
        assert_eq!(
            parse_autofill_event(&json!({"id": 4, "closed": true})),
            (None, 4)
        );
    }

    #[test]
    fn an_address_update_shows_new_values_over_old_or_only_what_it_adds() {
        let mut p: AutofillPrompt = serde_json::from_value(json!({
            "id": 1, "kind": "updateAddress", "title": "Update address?", "accept": "Update",
            "decline": "No thanks", "newLabel": "New", "oldLabel": "Old",
            "changes": [{"field": "phone", "from": "", "to": "555"}, {"field": "name", "from": "Ada", "to": "Ada L"}]
        }))
        .unwrap();
        assert_eq!(p.icon(), "mappin.and.ellipse");
        let s = p.sections();
        assert_eq!(s[0].label.as_deref(), Some("New"));
        assert_eq!(s[0].lines, ["555", "Ada L"]);
        assert_eq!(s[1].lines, ["Ada"]);
        p.new_label.clear();
        assert_eq!(p.sections().len(), 1);
    }
}
