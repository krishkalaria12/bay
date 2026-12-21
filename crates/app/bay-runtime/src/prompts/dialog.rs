//! Window-queued confirm and prompt alerts.

use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ConfirmOptions {
    pub title: String,
    pub message: Option<String>,
    pub confirm_title: Option<String>,
    pub cancel_title: Option<String>,
    pub destructive: bool,
    pub suppression: Option<String>,
    pub window_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PromptOptions {
    pub title: String,
    pub message: Option<String>,
    pub value: Option<String>,
    pub placeholder: Option<String>,
    pub confirm_title: Option<String>,
    pub window_id: Option<String>,
}

impl ConfirmOptions {
    pub fn new(title: &str, message: &str, action: &str) -> Self {
        Self {
            title: title.to_owned(),
            message: Some(message.to_owned()),
            confirm_title: Some(action.to_owned()),
            ..Default::default()
        }
    }
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
    pub fn within(mut self, window_id: &str) -> Self {
        self.window_id = Some(window_id.to_owned());
        self
    }
}

impl PromptOptions {
    pub fn new(title: &str, action: &str) -> Self {
        Self {
            title: title.to_owned(),
            confirm_title: Some(action.to_owned()),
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
    Confirm { confirmed: bool, suppressed: bool },
    Prompt(Option<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct DialogRequest {
    pub id: u64,
    pub window_id: String,
    pub kind: DialogKind,
}

impl DialogRequest {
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
            DialogKind::Confirm(o) => o.confirm_title.as_deref().unwrap_or("Confirm"),
            DialogKind::Prompt(o) => o.confirm_title.as_deref().unwrap_or("OK"),
        }
    }
    pub fn cancel_title(&self) -> &str {
        match &self.kind {
            DialogKind::Confirm(o) => o.cancel_title.as_deref().unwrap_or("Cancel"),
            DialogKind::Prompt(_) => "Cancel",
        }
    }
    pub fn destructive(&self) -> bool {
        matches!(&self.kind, DialogKind::Confirm(o) if o.destructive)
    }
    pub fn always(&self) -> Option<String> {
        match &self.kind {
            DialogKind::Confirm(o) if o.suppression.is_some() => {
                Some(format!("Always {}", self.confirm_title().to_lowercase()))
            }
            _ => None,
        }
    }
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
    pub fn cancelled(&self) -> DialogAnswer {
        match self.kind {
            DialogKind::Confirm(_) => DialogAnswer::Confirm {
                confirmed: false,
                suppressed: false,
            },
            DialogKind::Prompt(_) => DialogAnswer::Prompt(None),
        }
    }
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

#[derive(Debug, Default)]
pub struct Dialogs {
    requests: Vec<DialogRequest>,
    next_id: u64,
}

impl Dialogs {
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

    pub fn shown(&self, window_id: &str) -> Option<&DialogRequest> {
        self.requests.iter().find(|r| r.window_id == window_id)
    }

    pub fn answer(&mut self, id: u64) -> Option<DialogRequest> {
        let at = self.requests.iter().position(|r| r.id == id)?;
        Some(self.requests.remove(at))
    }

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
    fn routing_window_close_and_button_labels() {
        let windows = vec!["w1".to_owned(), "w2".to_owned()];
        let mut d = Dialogs::default();
        let a = d
            .ask(confirm("A", Some("w2")), Some("w1"), &windows)
            .unwrap();
        let b = d.ask(confirm("B", None), Some("w1"), &windows).unwrap();
        let c = d.ask(confirm("C", None), Some("gone"), &windows).unwrap();
        assert_eq!(
            (d.shown("w2").unwrap().id, d.shown("w1").unwrap().id),
            (a, b)
        );
        assert!(d.answer(b).is_some() && d.shown("w1").unwrap().id == c && d.answer(b).is_none());
        assert!(d.ask(confirm("D", Some("w9")), None, &windows).is_none());
        assert!(d.ask(confirm("E", None), None, &[]).is_none());

        d.ask(
            DialogKind::Prompt(PromptOptions::new("Name", "OK").value("Untitled")),
            Some("w1"),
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
                DialogAnswer::Prompt(None),
            ]
        );

        let quit = DialogRequest {
            id: 1,
            window_id: "w".into(),
            kind: DialogKind::Confirm(ConfirmOptions {
                title: "Quit Bay?".into(),
                confirm_title: Some("Quit".into()),
                suppression: Some("Don't ask again".into()),
                destructive: true,
                ..Default::default()
            }),
        };
        assert_eq!(
            (
                quit.always().as_deref(),
                quit.confirm_title(),
                quit.cancel_title(),
                quit.destructive()
            ),
            (Some("Always quit"), "Quit", "Cancel", true)
        );
        assert_eq!(
            quit.accepted("", true),
            DialogAnswer::Confirm {
                confirmed: true,
                suppressed: true
            }
        );
    }
}
