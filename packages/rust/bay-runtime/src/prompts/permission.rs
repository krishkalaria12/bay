//! Site permission requests (components/site/permissionRequests.ts and permissions.ts): what the engine asks of a tab,
//! the one showing and the rest waiting behind it, the answers to send back, and each prompt's icons and question.

use std::collections::HashMap;

use serde::Deserialize;

use super::host_of;

/// A page's request (the host's "permission" event): its kinds, as the engine names them.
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
    /// Closed undecided (the prompt's ✕, the page moving on, the tab closing).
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
        match text {
            "accept" => Some(Self::Accept),
            "deny" => Some(Self::Deny),
            "dismiss" => Some(Self::Dismiss),
            _ => None,
        }
    }
}

/// An answer for the engine (resolvePermission). Allow and Don't Allow are kept for the site; a dismissal isn't.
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

/// The requests across tabs: per tab the one showing and those waiting, and those whose tab isn't known yet (a window
/// that hasn't shown the tab; the host tells every window).
#[derive(Debug, Default)]
pub struct PermissionQueue {
    showing: HashMap<String, PermissionRequest>,
    waiting: HashMap<String, Vec<PermissionRequest>>,
    orphans: Vec<PermissionRequest>,
}

impl PermissionQueue {
    /// A request for the tab its browser shows (None: no tab has that browser yet, so it waits for `attach`).
    pub fn request(&mut self, tab_id: Option<&str>, request: PermissionRequest) {
        match tab_id {
            Some(tab_id) => self.enqueue(tab_id, request),
            None => self.orphans.push(request),
        }
    }

    /// Requests held for a browser no tab had: those whose tab is now known join it (pageState's browsers changed).
    pub fn attach(&mut self, tab_for: impl Fn(i64) -> Option<String>) {
        for request in std::mem::take(&mut self.orphans) {
            match tab_for(request.browser_id) {
                Some(tab_id) => self.enqueue(&tab_id, request),
                None => self.orphans.push(request),
            }
        }
    }

    fn enqueue(&mut self, tab_id: &str, request: PermissionRequest) {
        if self.showing.contains_key(tab_id) {
            self.waiting
                .entry(tab_id.to_owned())
                .or_default()
                .push(request);
        } else {
            self.showing.insert(tab_id.to_owned(), request);
        }
    }

    /// The engine took a request back (answered in another window, the page went): it goes wherever it is.
    pub fn dismissed(&mut self, id: &str) {
        self.orphans.retain(|r| r.id != id);
        for queue in self.waiting.values_mut() {
            queue.retain(|r| r.id != id);
        }
        self.waiting.retain(|_, queue| !queue.is_empty());
        let shown: Vec<String> = self
            .showing
            .iter()
            .filter(|(_, r)| r.id == id)
            .map(|(tab, _)| tab.clone())
            .collect();
        for tab_id in shown {
            self.show_next(&tab_id);
        }
    }

    pub fn showing(&self, tab_id: &str) -> Option<&PermissionRequest> {
        self.showing.get(tab_id)
    }

    pub fn waiting(&self, tab_id: &str) -> &[PermissionRequest] {
        self.waiting.get(tab_id).map_or(&[], Vec::as_slice)
    }

    /// The tabs with a request.
    pub fn tabs(&self) -> impl Iterator<Item = &String> {
        self.showing.keys().chain(self.waiting.keys())
    }

    pub fn orphans(&self) -> &[PermissionRequest] {
        &self.orphans
    }

    /// The tab's next request shows, or none.
    fn show_next(&mut self, tab_id: &str) {
        let Some(queue) = self.waiting.get_mut(tab_id) else {
            self.showing.remove(tab_id);
            return;
        };
        // A queue kept here is never empty.
        self.showing.insert(tab_id.to_owned(), queue.remove(0));
        if queue.is_empty() {
            self.waiting.remove(tab_id);
        }
    }

    /// The answer to the prompt the person saw (`request_id`): a second click, or one that lands after the prompt
    /// changed, closed or moved on to the tab's next request, answers nothing, so no request is answered twice and
    /// none without being shown.
    pub fn answer(
        &mut self,
        tab_id: &str,
        request_id: &str,
        result: PermissionResult,
    ) -> Option<PermissionAnswer> {
        let request = self.showing.get(tab_id).filter(|r| r.id == request_id)?;
        let answer = PermissionAnswer::new(&request.id, result);
        self.show_next(tab_id);
        Some(answer)
    }

    /// Every request of the tab dismissed, those waiting first (the page went to another address, the tab closed).
    pub fn dismiss_all(&mut self, tab_id: &str) -> Vec<PermissionAnswer> {
        let mut answers: Vec<PermissionAnswer> = self
            .waiting
            .remove(tab_id)
            .unwrap_or_default()
            .iter()
            .map(|r| PermissionAnswer::new(&r.id, PermissionResult::Dismiss))
            .collect();
        if let Some(current) = self.showing.remove(tab_id) {
            answers.push(PermissionAnswer::new(
                &current.id,
                PermissionResult::Dismiss,
            ));
        }
        answers
    }
}

/// A permission prompt's icons (SF Symbols) and its question.
#[derive(Clone, Debug, PartialEq)]
pub struct PermissionDescription {
    pub icons: Vec<String>,
    pub question: String,
}

/// A kind's icon, the noun "Allow {site} to access your …" names it by, and its own question ("{site}" in it).
struct Kind {
    icon: &'static str,
    noun: Option<&'static str>,
    question: Option<&'static str>,
}

const fn noun(icon: &'static str, noun: &'static str) -> Kind {
    Kind {
        icon,
        noun: Some(noun),
        question: None,
    }
}

const fn question(icon: &'static str, question: &'static str) -> Kind {
    Kind {
        icon,
        noun: None,
        question: Some(question),
    }
}

fn kind(name: &str) -> Option<Kind> {
    Some(match name {
        "camera" => noun("video", "camera"),
        "microphone" => noun("mic", "microphone"),
        "cameraPanTiltZoom" => noun("video", "camera's pan, tilt and zoom"),
        "screen" => question(
            "rectangle.on.rectangle",
            "Allow {site} to share your screen?",
        ),
        "location" => noun("location", "location"),
        "notifications" => question("bell", "Allow {site} to send you notifications?"),
        "clipboard" => noun("doc.on.clipboard", "clipboard"),
        "midi" => noun("pianokeys", "MIDI devices"),
        "multipleDownloads" => question(
            "arrow.down.circle",
            "Allow {site} to download multiple files?",
        ),
        "localFonts" => noun("textformat", "fonts"),
        "idleDetection" => question(
            "person.crop.circle.badge.clock",
            "Allow {site} to know when you're actively using this device?",
        ),
        "storageAccess" => question(
            "externaldrive",
            "Allow {site} to use cookies and site data while embedded?",
        ),
        "diskQuota" => question(
            "internaldrive",
            "Allow {site} to store files on your device?",
        ),
        "windowManagement" => noun(
            "macwindow.on.rectangle",
            "displays to open and place windows",
        ),
        "fileSystem" => noun("folder", "files"),
        "keyboardLock" => noun("keyboard", "keyboard"),
        "pointerLock" => noun("cursorarrow", "mouse pointer"),
        "protectedMedia" => question("lock.shield", "Allow {site} to play protected content?"),
        "protocolHandler" => question("envelope", "Make {site} your default mail app?"),
        "sensors" => noun("gyroscope", "motion sensors"),
        "localNetwork" => noun("network", "devices on your local network"),
        "vr" => noun("visionpro", "virtual reality devices"),
        "ar" => noun("visionpro", "augmented reality data"),
        "handTracking" => noun("hand.raised", "hand tracking"),
        "identityProvider" => question(
            "person.badge.key",
            "Allow {site} to sign you in with an identity provider?",
        ),
        "webAppInstallation" => question("app.badge", "Allow {site} to install web apps?"),
        "capturedSurfaceControl" => question(
            "rectangle.on.rectangle",
            "Allow {site} to scroll and zoom the tab you share?",
        ),
        _ => return None,
    })
}

/// "a", "a and b", "a, b and c".
fn list(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The prompt's icons and question (describePermission).
pub fn describe(request: &PermissionRequest) -> PermissionDescription {
    let site = host_of(&request.origin);
    let kinds: Vec<(String, Option<String>, Option<&'static str>)> = request
        .permissions
        .iter()
        .map(|k| match kind(k) {
            Some(kind) => (
                kind.icon.to_owned(),
                kind.noun.map(str::to_owned),
                kind.question,
            ),
            None => ("questionmark.circle".to_owned(), Some(k.clone()), None),
        })
        .collect();
    let mut icons: Vec<String> = Vec::new();
    for (icon, _, _) in &kinds {
        if !icons.contains(icon) {
            icons.push(icon.clone());
        }
    }
    if let [(_, _, Some(question))] = kinds.as_slice() {
        return PermissionDescription {
            icons,
            question: question.replace("{site}", &site),
        };
    }
    let nouns: Vec<String> = kinds.iter().filter_map(|(_, n, _)| n.clone()).collect();
    let question = if nouns.len() == kinds.len() {
        format!("Allow {site} to access your {}?", list(&nouns))
    } else {
        let words: Vec<String> = request
            .permissions
            .iter()
            .map(|k| {
                kind(k)
                    .and_then(|kind| kind.noun)
                    .map_or_else(|| k.clone(), str::to_owned)
            })
            .collect();
        format!("Allow {site} to use {}?", list(&words))
    };
    PermissionDescription { icons, question }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(id: &str, browser_id: i64) -> PermissionRequest {
        PermissionRequest {
            id: id.into(),
            browser_id,
            origin: "https://a.test/".into(),
            permissions: vec!["camera".into()],
        }
    }

    fn asking(origin: &str, kinds: &[&str]) -> PermissionRequest {
        PermissionRequest {
            id: "p".into(),
            browser_id: 1,
            origin: origin.into(),
            permissions: kinds.iter().map(|k| (*k).to_owned()).collect(),
        }
    }

    // permissionRequests.test.mjs: a window showing the tab asks; one that never showed it holds the request until it does.
    #[test]
    fn a_request_for_a_tab_not_known_yet_waits_until_its_browser_arrives() {
        let mut q = PermissionQueue::default();
        q.request(Some("shown"), request("p1", 1));
        assert_eq!(q.showing("shown").map(|r| r.id.as_str()), Some("p1"));
        q.request(None, request("p2", 2));
        assert!(q.showing("later").is_none());
        q.attach(|browser| (browser == 2).then(|| "later".to_owned()));
        assert_eq!(q.showing("later").map(|r| r.id.as_str()), Some("p2"));
        assert!(q.orphans().is_empty());
    }

    // The web host tells every window that a prompt went: one held here must not surface when its tab arrives.
    #[test]
    fn a_request_answered_elsewhere_never_comes_up_when_its_tab_arrives() {
        let mut q = PermissionQueue::default();
        q.request(None, request("p3", 3));
        q.dismissed("p3");
        q.attach(|_| Some("moved".to_owned()));
        assert!(q.showing("moved").is_none());
    }

    #[test]
    fn requests_wait_behind_the_one_showing_and_come_up_in_turn() {
        let mut q = PermissionQueue::default();
        for id in ["p1", "p2", "p3"] {
            q.request(Some("t"), request(id, 1));
        }
        assert_eq!(q.waiting("t").len(), 2);
        let answer = q.answer("t", "p1", PermissionResult::Accept).unwrap();
        assert_eq!(
            answer,
            PermissionAnswer {
                id: "p1".into(),
                result: PermissionResult::Accept,
                remember: true
            }
        );
        assert_eq!(q.showing("t").unwrap().id, "p2");
        // A taken-back waiting request never shows.
        q.dismissed("p3");
        assert!(q.answer("t", "p2", PermissionResult::Deny).is_some());
        assert!(q.showing("t").is_none());
    }

    #[test]
    fn a_late_or_second_click_answers_nothing() {
        let mut q = PermissionQueue::default();
        q.request(Some("t"), request("p1", 1));
        q.request(Some("t"), request("p2", 1));
        assert!(q.answer("t", "p1", PermissionResult::Deny).is_some());
        assert!(q.answer("t", "p1", PermissionResult::Deny).is_none());
        assert!(q.answer("other", "p2", PermissionResult::Accept).is_none());
        let dismissed = q.answer("t", "p2", PermissionResult::Dismiss).unwrap();
        assert!(!dismissed.remember);
    }

    #[test]
    fn a_page_change_dismisses_the_waiting_requests_then_the_shown_one() {
        let mut q = PermissionQueue::default();
        q.request(Some("t"), request("p1", 1));
        q.request(Some("t"), request("p2", 1));
        let ids: Vec<String> = q.dismiss_all("t").into_iter().map(|a| a.id).collect();
        assert_eq!(ids, ["p2", "p1"]);
        assert!(q.showing("t").is_none() && q.waiting("t").is_empty());
    }

    #[test]
    fn a_taken_back_shown_request_shows_the_next() {
        let mut q = PermissionQueue::default();
        q.request(Some("t"), request("p1", 1));
        q.request(Some("t"), request("p2", 1));
        q.dismissed("p1");
        assert_eq!(q.showing("t").unwrap().id, "p2");
    }

    #[test]
    fn questions_name_the_site_and_what_it_asks_for() {
        let d = describe(&asking("https://www.meet.example/room", &["camera"]));
        assert_eq!(d.question, "Allow meet.example to access your camera?");
        assert_eq!(d.icons, ["video"]);
        let d = describe(&asking("https://meet.example", &["camera", "microphone"]));
        assert_eq!(
            d.question,
            "Allow meet.example to access your camera and microphone?"
        );
        assert_eq!(d.icons, ["video", "mic"]);
        let d = describe(&asking(
            "https://a.example",
            &["camera", "cameraPanTiltZoom", "microphone"],
        ));
        assert_eq!(
            d.question,
            "Allow a.example to access your camera, camera's pan, tilt and zoom and microphone?"
        );
        assert_eq!(d.icons, ["video", "mic"]);
    }

    #[test]
    fn a_kind_with_its_own_question_asks_it_alone_and_by_name_with_others() {
        let d = describe(&asking("https://news.example", &["notifications"]));
        assert_eq!(d.question, "Allow news.example to send you notifications?");
        assert_eq!(d.icons, ["bell"]);
        let d = describe(&asking("https://a.example", &["notifications", "camera"]));
        assert_eq!(
            d.question,
            "Allow a.example to use notifications and camera?"
        );
        let d = describe(&asking("https://mail.example", &["protocolHandler"]));
        assert_eq!(d.question, "Make mail.example your default mail app?");
    }

    #[test]
    fn an_unknown_kind_is_named_as_the_engine_names_it() {
        let d = describe(&asking("https://a.example", &["nfc"]));
        assert_eq!(d.question, "Allow a.example to access your nfc?");
        assert_eq!(d.icons, ["questionmark.circle"]);
        // An origin that doesn't parse is named as given.
        let d = describe(&asking("not a url", &["midi"]));
        assert_eq!(d.question, "Allow not a url to access your MIDI devices?");
    }
}
