//! Chrome's post-form password and autofill offers.

use serde::Deserialize;
use serde_json::Value;

use super::host_of;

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
    Never,
    Nope,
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

    pub fn sends_username(self) -> bool {
        matches!(self, Self::Save | Self::Update)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PasswordState {
    pub prompt: PasswordPrompt,
    pub chosen: Option<String>,
}

impl PasswordPrompt {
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
    pub fn choices(&self) -> &[String] {
        if self.is_update() && self.usernames.len() > 1 {
            &self.usernames
        } else {
            &[]
        }
    }
    pub fn dots(&self) -> String {
        "•".repeat(self.password_length.min(16) as usize)
    }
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

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct AutofillChange {
    pub field: String,
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AutofillPrompt {
    pub id: i64,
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
    Accept,
    Decline,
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

#[derive(Clone, Debug, PartialEq)]
pub struct PromptLines {
    pub label: Option<String>,
    pub lines: Vec<String>,
}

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

    #[test]
    fn password_and_autofill_prompts() {
        let mut p: PasswordPrompt = serde_json::from_value(json!({
            "state": "update", "origin": "https://www.shop.example/", "username": "ada",
            "passwordLength": 22, "usernames": ["ada", "ada@work"]
        }))
        .unwrap();
        let mut s = p.clone().shown().unwrap();
        assert_eq!(
            (
                s.prompt.title().as_str(),
                s.prompt.message().as_str(),
                s.prompt.choices().len()
            ),
            (
                "Update saved password?",
                "It will be auto-filled on shop.example",
                2
            )
        );
        s.chosen = Some("ada@work".into());
        assert_eq!(s.username(), "ada@work");
        assert!(PasswordAnswer::Update.sends_username() && !PasswordAnswer::Never.sends_username());

        p.state = "saved".into();
        assert!(p.clone().shown().is_none());
        p.state = "save".into();
        p.username.clear();
        p.federation = "https://accounts.idp.example".into();
        assert_eq!(
            p.clone().shown().unwrap().shown_username(),
            "Signed in with accounts.idp.example"
        );
        p.federation.clear();
        assert_eq!(p.shown().unwrap().shown_username(), "No username");

        let (card, id) =
            parse_autofill_event(&json!({"id": 4, "kind": "saveCard", "lines": ["Visa"]}));
        assert_eq!((id, card.unwrap().icon()), (4, "creditcard.fill"));
        assert_eq!(
            parse_autofill_event(&json!({"id": 4, "closed": true})),
            (None, 4)
        );

        let mut addr: AutofillPrompt = serde_json::from_value(json!({
            "id": 1, "kind": "updateAddress", "newLabel": "New", "oldLabel": "Old",
            "changes": [{"field": "phone", "from": "", "to": "555"}, {"field": "name", "from": "Ada", "to": "Ada L"}]
        }))
        .unwrap();
        let sec = addr.sections();
        assert_eq!(
            (
                sec[0].label.as_deref(),
                sec[0].lines.as_slice(),
                sec[1].lines.as_slice()
            ),
            (
                Some("New"),
                &["555".to_string(), "Ada L".to_string()][..],
                &["Ada".to_string()][..]
            )
        );
        addr.new_label.clear();
        assert_eq!(addr.sections().len(), 1);
    }
}
