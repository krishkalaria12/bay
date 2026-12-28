//! The app's own alert for a confirm or a prompt (components/AppDialog.tsx): in the window that asked, the requests
//! waiting in order, each answered once; a window that goes answers what it was asking with no.

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfirmOptions {
    pub title: String,
    pub message: Option<String>,
    /// What the action does, as "Close 5 Tabs".
    pub confirm_title: String,
    pub cancel_title: Option<String>,
    /// The action is red: it destroys something.
    pub destructive: bool,
    /// A button that also stops the question, as "Always Move Tabs".
    pub always: Option<String>,
    /// It only says something: Close is its one button.
    pub notice: bool,
    /// It's about Bay itself, so it wears Bay's icon.
    pub about_bay: bool,
    pub window_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptOptions {
    pub title: String,
    pub message: Option<String>,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    /// What the action does, as "Rename".
    pub confirm_title: String,
    pub window_id: Option<String>,
}

impl ConfirmOptions {
    pub fn new(title: &str, message: &str, action: &str) -> Self {
        Self {
            title: title.to_owned(),
            message: Some(message.to_owned()),
            confirm_title: action.to_owned(),
            ..Default::default()
        }
    }

    /// Something to read, with nothing to choose.
    pub fn notice(title: &str, message: &str) -> Self {
        Self {
            notice: true,
            ..Self::new(title, message, "Close")
        }
    }

    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    /// Offers `title`, which also stops the question.
    pub fn always(mut self, title: &str) -> Self {
        self.always = Some(title.to_owned());
        self
    }

    pub fn about_bay(mut self) -> Self {
        self.about_bay = true;
        self
    }

    /// Asked in this window.
    pub fn within(mut self, window_id: &str) -> Self {
        self.window_id = Some(window_id.to_owned());
        self
    }
}

impl PromptOptions {
    pub fn new(title: &str, action: &str) -> Self {
        Self {
            title: title.to_owned(),
            confirm_title: action.to_owned(),
            ..Default::default()
        }
    }

    pub fn value(mut self, value: &str) -> Self {
        self.value = Some(value.to_owned());
        self
    }

    pub fn placeholder(mut self, placeholder: &str) -> Self {
        self.placeholder = Some(placeholder.to_owned());
        self
    }

    pub fn message(mut self, message: &str) -> Self {
        self.message = Some(message.to_owned());
        self
    }

    /// Asked in this window.
    pub fn within(mut self, window_id: &str) -> Self {
        self.window_id = Some(window_id.to_owned());
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialogKind {
    Confirm(ConfirmOptions),
    Prompt(PromptOptions),
}

#[derive(Clone, Debug, PartialEq)]
pub enum DialogAnswer {
    Confirm {
        confirmed: bool,
        suppressed: bool,
    },
    /// The text entered, None when cancelled.
    Prompt(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogRequest {
    pub id: u64,
    pub window_id: String,
    pub kind: DialogKind,
}

/// A dialog's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogButton {
    Always,
    Cancel,
    Action,
}

impl DialogRequest {
    /// The button ↩ presses while the keyboard is on none: Cancel when the action destroys something, so a quick ↩
    /// can't.
    pub fn default_button(&self) -> DialogButton {
        if self.destructive() {
            DialogButton::Cancel
        } else {
            DialogButton::Action
        }
    }

    pub fn title(&self) -> &str {
        match &self.kind {
            DialogKind::Confirm(o) => &o.title,
            DialogKind::Prompt(o) => &o.title,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match &self.kind {
            DialogKind::Confirm(o) => o.message.as_deref(),
            DialogKind::Prompt(o) => o.message.as_deref(),
        }
        .filter(|m| !m.is_empty())
    }

    pub fn confirm_title(&self) -> &str {
        match &self.kind {
            DialogKind::Confirm(o) => &o.confirm_title,
            DialogKind::Prompt(o) => &o.confirm_title,
        }
    }

    /// The button that declines; a notice has none.
    pub fn cancel_title(&self) -> Option<&str> {
        match &self.kind {
            DialogKind::Confirm(o) if o.notice => None,
            DialogKind::Confirm(o) => Some(
                o.cancel_title
                    .as_deref()
                    .unwrap_or_else(|| crate::desktop_text::label("pageRequest.cancel")),
            ),
            DialogKind::Prompt(_) => Some(crate::desktop_text::label("pageRequest.cancel")),
        }
    }

    pub fn about_bay(&self) -> bool {
        matches!(&self.kind, DialogKind::Confirm(o) if o.about_bay)
    }

    pub fn destructive(&self) -> bool {
        matches!(&self.kind, DialogKind::Confirm(o) if o.destructive)
    }

    /// The action that also stops the question, where it can.
    pub fn always(&self) -> Option<&str> {
        match &self.kind {
            DialogKind::Confirm(o) => o.always.as_deref(),
            DialogKind::Prompt(_) => None,
        }
    }

    /// A prompt's starting text.
    pub fn value(&self) -> &str {
        match &self.kind {
            DialogKind::Prompt(o) => o.value.as_deref().unwrap_or_default(),
            DialogKind::Confirm(_) => "",
        }
    }

    pub fn placeholder(&self) -> &str {
        match &self.kind {
            DialogKind::Prompt(o) => o.placeholder.as_deref().unwrap_or_default(),
            DialogKind::Confirm(_) => "",
        }
    }

    /// The answer for Cancel, Esc, or the window going.
    pub fn cancelled(&self) -> DialogAnswer {
        match self.kind {
            DialogKind::Confirm(_) => DialogAnswer::Confirm {
                confirmed: false,
                suppressed: false,
            },
            DialogKind::Prompt(_) => DialogAnswer::Prompt(None),
        }
    }

    /// The answer for the action (↩): `text` is a prompt's; `suppressed` is "Always …".
    pub fn accepted(&self, text: &str, suppressed: bool) -> DialogAnswer {
        match self.kind {
            DialogKind::Confirm(_) => DialogAnswer::Confirm {
                confirmed: true,
                suppressed,
            },
            DialogKind::Prompt(_) => DialogAnswer::Prompt(Some(text.to_owned())),
        }
    }
}

/// The requests waiting across windows, in order.
#[derive(Debug, Default)]
pub struct Dialogs {
    requests: Vec<DialogRequest>,
    next_id: u64,
}

impl Dialogs {
    /// Queues a request for the window it names, else the focused one, else any window that shows dialogs
    /// (`windows`): None when there's none, for the system's alert to ask instead.
    pub fn ask(
        &mut self,
        kind: DialogKind,
        focused: Option<&str>,
        windows: &[String],
    ) -> Option<u64> {
        let named = match &kind {
            DialogKind::Confirm(o) => o.window_id.as_deref(),
            DialogKind::Prompt(o) => o.window_id.as_deref(),
        };
        let shows = |id: &str| windows.iter().any(|w| w == id);
        let window_id = match named {
            Some(id) => shows(id).then_some(id),
            None => focused
                .filter(|f| shows(f))
                .or(windows.first().map(String::as_str)),
        }?
        .to_owned();
        self.next_id += 1;
        self.requests.push(DialogRequest {
            id: self.next_id,
            window_id,
            kind,
        });
        Some(self.next_id)
    }

    /// The request the window shows: its first.
    pub fn shown(&self, window_id: &str) -> Option<&DialogRequest> {
        self.requests.iter().find(|r| r.window_id == window_id)
    }

    /// Takes the request answered; None when it was already answered.
    pub fn answer(&mut self, id: u64) -> Option<DialogRequest> {
        let at = self.requests.iter().position(|r| r.id == id)?;
        Some(self.requests.remove(at))
    }

    /// A window that goes: its requests, each to be answered as cancelled.
    pub fn window_gone(&mut self, window_id: &str) -> Vec<DialogRequest> {
        let (gone, kept) = std::mem::take(&mut self.requests)
            .into_iter()
            .partition(|r| r.window_id == window_id);
        self.requests = kept;
        gone
    }

    pub fn requests(&self) -> &[DialogRequest] {
        &self.requests
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn confirm(title: &str, window: Option<&str>) -> DialogKind {
        DialogKind::Confirm(ConfirmOptions {
            title: title.into(),
            window_id: window.map(str::to_owned),
            ..Default::default()
        })
    }

    #[test]
    fn a_request_goes_to_the_window_named_else_the_focused_else_any() {
        let windows = vec!["w1".to_owned(), "w2".to_owned()];
        let mut d = Dialogs::default();
        let a = d
            .ask(confirm("A", Some("w2")), Some("w1"), &windows)
            .unwrap();
        let b = d.ask(confirm("B", None), Some("w1"), &windows).unwrap();
        let c = d.ask(confirm("C", None), Some("gone"), &windows).unwrap();
        assert_eq!(d.shown("w2").unwrap().id, a);
        assert_eq!(d.shown("w1").unwrap().id, b);
        assert_eq!(d.requests()[2].window_id, "w1");
        assert!(d.answer(b).is_some());
        assert_eq!(d.shown("w1").unwrap().id, c);
        assert!(d.answer(b).is_none());
        // A named window that shows no dialogs leaves it to the system.
        assert!(d.ask(confirm("D", Some("w9")), None, &windows).is_none());
        assert!(d.ask(confirm("E", None), None, &[]).is_none());
    }

    #[test]
    fn a_window_that_goes_answers_no() {
        let windows = vec!["w1".to_owned()];
        let mut d = Dialogs::default();
        d.ask(confirm("A", None), None, &windows);
        d.ask(
            DialogKind::Prompt(PromptOptions {
                title: "Name".into(),
                ..Default::default()
            }),
            None,
            &windows,
        );
        let gone = d.window_gone("w1");
        assert_eq!(
            gone.iter()
                .map(DialogRequest::cancelled)
                .collect::<Vec<_>>(),
            [
                DialogAnswer::Confirm {
                    confirmed: false,
                    suppressed: false
                },
                DialogAnswer::Prompt(None)
            ]
        );
        assert!(d.requests().is_empty());
    }

    #[test]
    fn buttons_follow_the_options() {
        let quit = DialogRequest {
            id: 1,
            window_id: "w".into(),
            kind: DialogKind::Confirm(ConfirmOptions {
                always: Some("Always Quit".into()),
                destructive: true,
                about_bay: true,
                ..ConfirmOptions::new("Quit Bay?", "", "Quit")
            }),
        };
        assert_eq!(quit.always(), Some("Always Quit"));
        assert_eq!(
            (quit.confirm_title(), quit.cancel_title()),
            ("Quit", Some("Cancel"))
        );
        assert!(quit.destructive() && quit.about_bay());
        assert_eq!(quit.default_button(), DialogButton::Cancel);
        assert_eq!(
            quit.accepted("", true),
            DialogAnswer::Confirm {
                confirmed: true,
                suppressed: true
            }
        );
        let name = DialogRequest {
            id: 2,
            window_id: "w".into(),
            kind: DialogKind::Prompt(PromptOptions {
                value: Some("Untitled".into()),
                ..PromptOptions::new("New Folder", "Create")
            }),
        };
        assert_eq!(name.confirm_title(), "Create");
        assert_eq!(name.value(), "Untitled");
        assert!(name.always().is_none() && !name.destructive());
        assert_eq!(name.default_button(), DialogButton::Action);
        assert_eq!(
            name.accepted("Work", false),
            DialogAnswer::Prompt(Some("Work".into()))
        );
        let failed = DialogRequest {
            id: 3,
            window_id: "w".into(),
            kind: DialogKind::Confirm(ConfirmOptions::notice("Couldn’t add it", "Try again.")),
        };
        assert_eq!(
            (failed.confirm_title(), failed.cancel_title()),
            ("Close", None)
        );
    }
}
