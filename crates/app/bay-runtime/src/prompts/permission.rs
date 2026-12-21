//! Site permission requests: per-tab FIFO queue, orphan queue, and prompt descriptions.

use serde::Deserialize;
use std::collections::HashMap;

use super::host_of;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionRequest {
    pub id: String,
    pub browser_id: i64,
    pub origin: String,
    pub permissions: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionResult {
    Accept,
    Deny,
    Dismiss,
}

impl PermissionResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Deny => "deny",
            Self::Dismiss => "dismiss",
        }
    }
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "accept" => Self::Accept,
            "deny" => Self::Deny,
            "dismiss" => Self::Dismiss,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionAnswer {
    pub id: String,
    pub result: PermissionResult,
    pub remember: bool,
}

impl PermissionAnswer {
    fn new(id: &str, result: PermissionResult) -> Self {
        Self {
            id: id.to_owned(),
            result,
            remember: result != PermissionResult::Dismiss,
        }
    }
}

/// Per-tab FIFO queue (`[0]` is showing, `[1..]` are waiting) plus orphans awaiting a tab.
#[derive(Debug, Default)]
pub struct PermissionQueue {
    by_tab: HashMap<String, Vec<PermissionRequest>>,
    orphans: Vec<PermissionRequest>,
}

impl PermissionQueue {
    pub fn request(&mut self, tab_id: Option<&str>, request: PermissionRequest) {
        match tab_id {
            Some(tab_id) => self
                .by_tab
                .entry(tab_id.to_owned())
                .or_default()
                .push(request),
            None => self.orphans.push(request),
        }
    }

    pub fn attach(&mut self, tab_for: impl Fn(i64) -> Option<String>) {
        for req in std::mem::take(&mut self.orphans) {
            match tab_for(req.browser_id) {
                Some(tab_id) => self.by_tab.entry(tab_id).or_default().push(req),
                None => self.orphans.push(req),
            }
        }
    }

    pub fn dismissed(&mut self, id: &str) {
        self.orphans.retain(|r| r.id != id);
        self.by_tab.retain(|_, q| {
            q.retain(|r| r.id != id);
            !q.is_empty()
        });
    }

    pub fn showing(&self, tab_id: &str) -> Option<&PermissionRequest> {
        self.by_tab.get(tab_id).and_then(|q| q.first())
    }

    pub fn waiting(&self, tab_id: &str) -> &[PermissionRequest] {
        self.by_tab.get(tab_id).map_or(&[], |q| &q[1..])
    }

    pub fn tabs(&self) -> impl Iterator<Item = &String> {
        self.by_tab.keys()
    }

    pub fn orphans(&self) -> &[PermissionRequest] {
        &self.orphans
    }

    pub fn answer(
        &mut self,
        tab_id: &str,
        request_id: &str,
        result: PermissionResult,
    ) -> Option<PermissionAnswer> {
        let q = self.by_tab.get_mut(tab_id)?;
        if q.first().is_none_or(|r| r.id != request_id) {
            return None;
        }
        let req = q.remove(0);
        if q.is_empty() {
            self.by_tab.remove(tab_id);
        }
        Some(PermissionAnswer::new(&req.id, result))
    }

    /// Waiting requests dismissed first, then the showing one.
    pub fn dismiss_all(&mut self, tab_id: &str) -> Vec<PermissionAnswer> {
        let Some(mut q) = self.by_tab.remove(tab_id) else {
            return Vec::new();
        };
        if !q.is_empty() {
            q.rotate_left(1);
        }
        q.iter()
            .map(|r| PermissionAnswer::new(&r.id, PermissionResult::Dismiss))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermissionDescription {
    pub icons: Vec<String>,
    pub question: String,
}

enum KindText {
    Noun(&'static str),
    Question(&'static str),
}

fn kind(name: &str) -> Option<(&'static str, KindText)> {
    use KindText::{Noun, Question};
    Some(match name {
        "camera" => ("video", Noun("camera")),
        "microphone" => ("mic", Noun("microphone")),
        "cameraPanTiltZoom" => ("video", Noun("camera's pan, tilt and zoom")),
        "screen" => (
            "rectangle.on.rectangle",
            Question("Allow {site} to share your screen?"),
        ),
        "location" => ("location", Noun("location")),
        "notifications" => ("bell", Question("Allow {site} to send you notifications?")),
        "clipboard" => ("doc.on.clipboard", Noun("clipboard")),
        "midi" => ("pianokeys", Noun("MIDI devices")),
        "multipleDownloads" => (
            "arrow.down.circle",
            Question("Allow {site} to download multiple files?"),
        ),
        "localFonts" => ("textformat", Noun("fonts")),
        "idleDetection" => (
            "person.crop.circle.badge.clock",
            Question("Allow {site} to know when you're actively using this device?"),
        ),
        "storageAccess" => (
            "externaldrive",
            Question("Allow {site} to use cookies and site data while embedded?"),
        ),
        "diskQuota" => (
            "internaldrive",
            Question("Allow {site} to store files on your device?"),
        ),
        "windowManagement" => (
            "macwindow.on.rectangle",
            Noun("displays to open and place windows"),
        ),
        "fileSystem" => ("folder", Noun("files")),
        "keyboardLock" => ("keyboard", Noun("keyboard")),
        "pointerLock" => ("cursorarrow", Noun("mouse pointer")),
        "protectedMedia" => (
            "lock.shield",
            Question("Allow {site} to play protected content?"),
        ),
        "protocolHandler" => ("envelope", Question("Make {site} your default mail app?")),
        "sensors" => ("gyroscope", Noun("motion sensors")),
        "localNetwork" => ("network", Noun("devices on your local network")),
        "vr" => ("visionpro", Noun("virtual reality devices")),
        "ar" => ("visionpro", Noun("augmented reality data")),
        "handTracking" => ("hand.raised", Noun("hand tracking")),
        "identityProvider" => (
            "person.badge.key",
            Question("Allow {site} to sign you in with an identity provider?"),
        ),
        "webAppInstallation" => ("app.badge", Question("Allow {site} to install web apps?")),
        "capturedSurfaceControl" => (
            "rectangle.on.rectangle",
            Question("Allow {site} to scroll and zoom the tab you share?"),
        ),
        _ => return None,
    })
}

fn list(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

pub fn describe(request: &PermissionRequest) -> PermissionDescription {
    let site = host_of(&request.origin);
    let mut icons = Vec::new();
    let mut nouns = Vec::new();
    let mut single_question = None;
    let mut all_nouns = true;
    for k in &request.permissions {
        let (icon, noun) = match kind(k) {
            Some((icon, KindText::Noun(n))) => (icon, n.to_owned()),
            Some((icon, KindText::Question(q))) => {
                all_nouns = false;
                if request.permissions.len() == 1 {
                    single_question = Some(q);
                }
                (icon, k.clone())
            }
            None => ("questionmark.circle", k.clone()),
        };
        if !icons.iter().any(|i| i == icon) {
            icons.push(icon.to_owned());
        }
        nouns.push(noun);
    }
    let question = if let Some(q) = single_question {
        q.replace("{site}", &site)
    } else if all_nouns {
        format!("Allow {site} to access your {}?", list(&nouns))
    } else {
        format!("Allow {site} to use {}?", list(&nouns))
    };
    PermissionDescription { icons, question }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str, browser_id: i64) -> PermissionRequest {
        PermissionRequest {
            id: id.into(),
            browser_id,
            origin: "https://a.test/".into(),
            permissions: vec!["camera".into()],
        }
    }

    #[test]
    fn orphans_fifo_dismiss_and_late_clicks() {
        let mut q = PermissionQueue::default();
        q.request(Some("shown"), req("p1", 1));
        q.request(None, req("p2", 2));
        q.request(None, req("p3", 3));
        q.dismissed("p3");
        q.attach(|b| {
            (b == 2)
                .then(|| "later".into())
                .or((b == 3).then(|| "moved".into()))
        });
        assert_eq!(q.showing("later").map(|r| r.id.as_str()), Some("p2"));
        assert!(q.showing("moved").is_none() && q.orphans().is_empty());

        for id in ["a1", "a2", "a3"] {
            q.request(Some("t"), req(id, 1));
        }
        assert_eq!(q.waiting("t").len(), 2);
        assert_eq!(
            q.answer("t", "a1", PermissionResult::Accept).unwrap(),
            PermissionAnswer {
                id: "a1".into(),
                result: PermissionResult::Accept,
                remember: true
            }
        );
        assert!(q.answer("t", "a1", PermissionResult::Deny).is_none());
        q.dismissed("a3");
        assert_eq!(q.showing("t").unwrap().id, "a2");
        assert!(
            !q.answer("t", "a2", PermissionResult::Dismiss)
                .unwrap()
                .remember
        );

        q.request(Some("t"), req("b1", 1));
        q.request(Some("t"), req("b2", 1));
        let ids: Vec<_> = q.dismiss_all("t").into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["b2", "b1"]);
        q.request(Some("t"), req("c1", 1));
        q.request(Some("t"), req("c2", 1));
        q.dismissed("c1");
        assert_eq!(q.showing("t").unwrap().id, "c2");
    }
}
