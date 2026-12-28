//! A capture's job (service.ts): each tab has at most one capture, and it belongs to one document. Its generation
//! moves when the user puts it away, retakes it, or the page leaves: a stage that comes back late finds another
//! generation and does nothing. The app asks here what each step means, then runs the engine.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

/// A picture the engine wrote (CapturedImage): its file and its size in pixels.
#[derive(Clone, Debug)]
pub struct CapturedImage {
    pub path: String,
    pub width: f64,
    pub height: f64,
    file: Option<Arc<TemporaryFile>>,
}

#[derive(Debug)]
struct TemporaryFile(String);

impl Drop for TemporaryFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl PartialEq for CapturedImage {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path && self.width == other.width && self.height == other.height
    }
}

impl CapturedImage {
    pub fn new(path: String, width: f64, height: f64) -> Self {
        Self {
            path,
            width,
            height,
            file: None,
        }
    }

    /// The engine wrote a temporary capture. It goes when its last image consumer does.
    pub fn own_file(mut self) -> Self {
        if self.file.is_none() {
            self.file = Some(Arc::new(TemporaryFile(self.path.clone())));
        }
        self
    }
    /// The engine's answer, `{path, width, height}`; nothing when it isn't one.
    pub fn from_json(value: &Value) -> Option<Self> {
        let path = value.get("path")?.as_str()?.to_owned();
        let width = value.get("width")?.as_f64()?;
        let height = value.get("height")?.as_f64()?;
        (!path.is_empty() && width >= 1. && height >= 1.).then_some(Self {
            path,
            width,
            height,
            file: None,
        })
    }
}

/// What was taken (CaptureArea), in the page's CSS px from the viewport's top-left, with the viewport's size then; `x`
/// and `y` are from the document's top-left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureArea {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
    pub viewport_width: f64,
    pub viewport_height: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// The selection is in the page.
    Selecting,
    /// The engine is taking the picture.
    Shooting,
    /// The picture shows over the page.
    Ready,
    /// Mark Up is open on it.
    Markup,
}

/// A tab's capture (CaptureSession).
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    generation: u64,
    pub phase: Phase,
    pub url: String,
    pub image: Option<CapturedImage>,
    pub area: Option<CaptureArea>,
    pub name: String,
}

impl Session {
    fn new(phase: Phase, url: &str, generation: u64) -> Self {
        Self {
            generation,
            phase,
            url: url.to_owned(),
            image: None,
            area: None,
            name: String::new(),
        }
    }

    /// Taken: shown over the page, or in Mark Up.
    pub fn is_ready(&self) -> bool {
        matches!(self.phase, Phase::Ready | Phase::Markup) && self.image.is_some()
    }
}

/// How the page's picture is taken (ShotOptions, without the pixel ratio the app adds).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shot {
    /// x, y, width, height in CSS px from the document's top-left.
    pub clip: Option<[f64; 4]>,
    /// The clip reaches past the viewport.
    pub beyond: bool,
    pub full_page: bool,
}

impl Shot {
    /// The engine's options (NNCoreWebView captureImage).
    pub fn options(&self, pixel_ratio: f64) -> Value {
        let mut options = serde_json::json!({ "pixelRatio": pixel_ratio });
        if let Some(clip) = self.clip {
            options["clip"] = serde_json::json!(clip);
            options["beyond"] = self.beyond.into();
        }
        if self.full_page {
            options["fullPage"] = true.into();
        }
        options
    }
}

/// What Capture (⇧⌘2) does on a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begin {
    /// The selection is up: it goes away.
    Cancel,
    /// A picture is being taken: nothing.
    Busy,
    /// A selection goes into the page.
    Start,
}

/// What the selection's script answered once it was put in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Installed {
    /// The capture it was for is gone.
    Stale,
    /// It's in: the page takes the keyboard.
    Focus,
    /// A page scripts can't run in (Chrome's own, a PDF): what it shows is taken instead.
    Viewport,
}

/// What a message from the selection in the page means (captureScript's send).
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// Not one of the selection's, or no selection is up.
    Ignored,
    /// Esc or Cancel in the page.
    Cancelled,
    /// Full Page (⌥: Portrait) in the hint.
    FullPage { portrait: bool },
    /// An area was chosen: its picture is taken.
    Shoot {
        generation: u64,
        shot: Shot,
        area: CaptureArea,
    },
    /// An area that can't be taken: the capture goes.
    Dropped,
}

/// What the engine's picture means for the capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Put away, or the page left, while it was taken.
    Stale,
    /// The page didn't paint in time.
    Failed,
    /// It shows over the page.
    Ready,
}

/// What a change to a tab means for its capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageChange {
    Kept,
    /// The tab closed: there's no page left to take the selection out of.
    Closed,
    /// Another document loaded: the capture is cancelled.
    Left,
}

fn finite(m: &Value, key: &str) -> Option<f64> {
    m.get(key)?.as_f64().filter(|n| n.is_finite())
}

/// Every tab's capture, and its generation.
#[derive(Debug, Default)]
pub struct Captures {
    sessions: HashMap<String, Session>,
    next_generation: u64,
}

impl Captures {
    pub fn session(&self, tab_id: &str) -> Option<&Session> {
        self.sessions.get(tab_id)
    }

    /// The capture's picture, once it's taken (readyOf).
    pub fn ready(&self, tab_id: &str) -> Option<&Session> {
        self.sessions.get(tab_id).filter(|s| s.is_ready())
    }

    pub fn phase(&self, tab_id: &str) -> Option<Phase> {
        self.sessions.get(tab_id).map(|s| s.phase)
    }

    /// The tabs that have a capture.
    pub fn tabs(&self) -> Vec<String> {
        self.sessions.keys().cloned().collect()
    }

    pub fn generation(&self, tab_id: &str) -> u64 {
        self.session(tab_id).map_or(0, |s| s.generation)
    }

    /// Whether a stage that started at `generation` still belongs to the tab's capture.
    pub fn current(&self, tab_id: &str, generation: u64) -> bool {
        self.session(tab_id)
            .is_some_and(|s| s.generation == generation)
    }

    /// Takes the capture away; true when the selection was in the page and must be taken out of it.
    pub fn cancel(&mut self, tab_id: &str) -> bool {
        let selecting = self.phase(tab_id) == Some(Phase::Selecting);
        self.sessions.remove(tab_id);
        selecting
    }

    /// What Capture does now (begin): `with_drag` is ⌘⇧ and a drag on the page, which starts afresh.
    pub fn begin(&self, tab_id: &str, with_drag: bool) -> Begin {
        match self.phase(tab_id) {
            Some(Phase::Selecting) if !with_drag => Begin::Cancel,
            Some(Phase::Shooting) => Begin::Busy,
            _ => Begin::Start,
        }
    }

    /// The selection is going into the page: its generation.
    pub fn start_selecting(&mut self, tab_id: &str, url: &str) -> u64 {
        self.next_generation += 1;
        let generation = self.next_generation;
        self.sessions.insert(
            tab_id.to_owned(),
            Session::new(Phase::Selecting, url, generation),
        );
        generation
    }

    /// The script's answer (`installed` true when it went in).
    pub fn installed(&mut self, tab_id: &str, generation: u64, installed: bool) -> Installed {
        if !self.current(tab_id, generation) || self.phase(tab_id) != Some(Phase::Selecting) {
            return Installed::Stale;
        }
        if installed {
            return Installed::Focus;
        }
        self.shooting(tab_id);
        Installed::Viewport
    }

    fn shooting(&mut self, tab_id: &str) {
        if let Some(s) = self.sessions.get_mut(tab_id) {
            s.phase = Phase::Shooting;
        }
    }

    /// A message from the selection: untrusted, as everything from a page.
    pub fn message(&mut self, tab_id: &str, data: &Value) -> Message {
        if !data.is_object() || self.phase(tab_id) != Some(Phase::Selecting) {
            return Message::Ignored;
        }
        match data.get("type").and_then(Value::as_str) {
            Some("cancel") => {
                self.cancel(tab_id);
                Message::Cancelled
            }
            Some("fullPage") => {
                self.cancel(tab_id);
                Message::FullPage {
                    portrait: data.get("portrait") == Some(&Value::Bool(true)),
                }
            }
            Some("capture") => {
                let read = |k| finite(data, k);
                let area = (|| {
                    Some(CaptureArea {
                        x: Some(read("x")?),
                        y: Some(read("y")?),
                        left: read("left")?,
                        top: read("top")?,
                        width: read("width")?,
                        height: read("height")?,
                        viewport_width: read("viewportWidth")?,
                        viewport_height: read("viewportHeight")?,
                    })
                })();
                let Some(area) =
                    area.filter(|a| a.width >= 1. && a.height >= 1. && a.viewport_width >= 1.)
                else {
                    self.sessions.remove(tab_id);
                    return Message::Dropped;
                };
                self.shooting(tab_id);
                Message::Shoot {
                    generation: self.generation(tab_id),
                    shot: Shot {
                        clip: area
                            .x
                            .zip(area.y)
                            .map(|(x, y)| [x, y, area.width, area.height]),
                        beyond: data.get("beyond") == Some(&Value::Bool(true)),
                        full_page: false,
                    },
                    area,
                }
            }
            _ => Message::Ignored,
        }
    }

    /// The engine's picture for the capture at `generation`; `name` is its file name.
    pub fn shot(
        &mut self,
        tab_id: &str,
        generation: u64,
        image: Option<CapturedImage>,
        area: Option<CaptureArea>,
        name: String,
    ) -> Taken {
        if !self.current(tab_id, generation) || self.phase(tab_id) != Some(Phase::Shooting) {
            return Taken::Stale;
        }
        let Some(image) = image else {
            self.sessions.remove(tab_id);
            return Taken::Failed;
        };
        if let Some(s) = self.sessions.get_mut(tab_id) {
            s.phase = Phase::Ready;
            s.image = Some(image);
            s.area = area;
            s.name = name;
        }
        Taken::Ready
    }

    /// Mark Up opened or left (setMarkingUp).
    pub fn set_markup(&mut self, tab_id: &str, on: bool) {
        if let Some(s) = self.sessions.get_mut(tab_id).filter(|s| s.is_ready()) {
            s.phase = if on { Phase::Markup } else { Phase::Ready };
        }
    }

    /// Mark Up's Done: the marked-up picture in place of the capture (applyMarkup).
    pub fn apply_markup(&mut self, tab_id: &str, image: CapturedImage) {
        if let Some(s) = self.sessions.get_mut(tab_id).filter(|s| s.is_ready()) {
            s.phase = Phase::Ready;
            s.image = Some(image);
        }
    }

    /// The tab's address now (None: it closed): a capture is put away when its page goes.
    pub fn page_changed(&mut self, tab_id: &str, url: Option<&str>) -> PageChange {
        let Some(session) = self.sessions.get(tab_id) else {
            return PageChange::Kept;
        };
        match url {
            Some(url) if super::page_key(url) == super::page_key(&session.url) => PageChange::Kept,
            Some(_) => PageChange::Left,
            None => {
                self.cancel(tab_id);
                PageChange::Closed
            }
        }
    }

    /// Esc in the page: a taken capture is put away (closeCaptureOnEscape); the selection handles its own.
    pub fn closes_on_escape(&self, tab_id: &str) -> bool {
        self.phase(tab_id).is_some_and(|p| p != Phase::Selecting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TAB: &str = "page";
    const URL: &str = "https://example.com/article";

    fn area() -> Value {
        json!({"type": "capture", "x": 0, "y": 0, "left": 0, "top": 0, "width": 40, "height": 30,
            "viewportWidth": 800, "viewportHeight": 600})
    }

    fn image() -> CapturedImage {
        CapturedImage {
            path: "/tmp/shot.png".into(),
            width: 100.,
            height: 80.,
            file: None,
        }
    }

    fn selecting(c: &mut Captures) -> u64 {
        assert_eq!(c.begin(TAB, false), Begin::Start);
        let g = c.start_selecting(TAB, URL);
        assert_eq!(c.installed(TAB, g, true), Installed::Focus);
        g
    }

    #[test]
    fn a_selection_is_put_into_the_page_and_a_picture_of_the_area_comes_out_of_it() {
        let mut c = Captures::default();
        selecting(&mut c);
        assert_eq!(c.phase(TAB), Some(Phase::Selecting));
        let Message::Shoot {
            generation,
            shot,
            area,
        } = c.message(TAB, &area())
        else {
            panic!("an area to take");
        };
        assert_eq!(shot.clip, Some([0., 0., 40., 30.]));
        assert_eq!(c.phase(TAB), Some(Phase::Shooting));
        assert_eq!(
            c.shot(TAB, generation, Some(image()), Some(area), "n".into()),
            Taken::Ready
        );
        assert_eq!(c.phase(TAB), Some(Phase::Ready));
        assert!(c.ready(TAB).is_some());
        assert_eq!(
            shot.options(2.),
            json!({"pixelRatio": 2.0, "clip": [0.0, 0.0, 40.0, 30.0], "beyond": false})
        );
    }

    #[test]
    fn capture_again_takes_the_selection_away_and_a_drag_starts_afresh() {
        let mut c = Captures::default();
        selecting(&mut c);
        assert_eq!(c.begin(TAB, false), Begin::Cancel);
        assert_eq!(c.begin(TAB, true), Begin::Start);
        assert!(c.cancel(TAB), "the selection is taken out of the page");
        assert!(c.session(TAB).is_none());
        assert!(!c.cancel(TAB), "nothing to take out twice");
    }

    #[test]
    fn a_capture_put_away_while_it_was_taken_never_comes_back() {
        let mut c = Captures::default();
        selecting(&mut c);
        let Message::Shoot { generation, .. } = c.message(TAB, &area()) else {
            panic!("an area to take");
        };
        assert_eq!(c.begin(TAB, false), Begin::Busy);
        c.cancel(TAB);
        assert_eq!(
            c.shot(TAB, generation, Some(image()), None, "n".into()),
            Taken::Stale
        );
        assert!(c.session(TAB).is_none(), "the late picture is not shown");
    }

    #[test]
    fn a_page_that_leaves_cancels_and_a_closed_tab_ends_its_capture() {
        let mut c = Captures::default();
        selecting(&mut c);
        assert_eq!(
            c.page_changed(TAB, Some("https://example.com/article#part")),
            PageChange::Kept
        );
        assert_eq!(
            c.page_changed(TAB, Some("https://example.com/next")),
            PageChange::Left
        );
        assert!(c.cancel(TAB), "the selection is taken out once");
        selecting(&mut c);
        let Message::Shoot { generation, .. } = c.message(TAB, &area()) else {
            panic!("an area to take");
        };
        assert_eq!(c.page_changed(TAB, None), PageChange::Closed);
        assert_eq!(
            c.shot(TAB, generation, Some(image()), None, "n".into()),
            Taken::Stale,
            "a closed tab's picture is not shown"
        );
    }

    #[test]
    fn closed_capture_ids_are_forgotten_and_never_reused() {
        let mut c = Captures::default();
        for n in 0..500 {
            let id = n.to_string();
            let first = c.start_selecting(&id, URL);
            c.message(&id, &json!({"type":"fullPage"}));
            assert_eq!(c.generation(&id), 0);
            c.start_selecting(&id, URL);
            assert!(!c.current(&id, first));
            c.page_changed(&id, None);
            assert!(c.tabs().is_empty());
        }
    }

    #[test]
    fn a_page_that_did_not_paint_ends_the_capture() {
        let mut c = Captures::default();
        selecting(&mut c);
        let Message::Shoot { generation, .. } = c.message(TAB, &area()) else {
            panic!("an area to take");
        };
        assert_eq!(
            c.shot(TAB, generation, None, None, "n".into()),
            Taken::Failed
        );
        assert!(c.session(TAB).is_none());
    }

    #[test]
    fn a_page_scripts_can_t_run_in_has_what_it_shows_taken() {
        let mut c = Captures::default();
        let g = c.start_selecting(TAB, URL);
        assert_eq!(c.installed(TAB, g, false), Installed::Viewport);
        assert_eq!(c.phase(TAB), Some(Phase::Shooting));
        assert_eq!(c.installed(TAB, g, true), Installed::Stale, "answered once");
    }

    #[test]
    fn the_page_s_messages_are_checked() {
        let mut c = Captures::default();
        assert_eq!(c.message(TAB, &area()), Message::Ignored, "no selection up");
        selecting(&mut c);
        assert_eq!(c.message(TAB, &json!("capture")), Message::Ignored);
        assert_eq!(c.message(TAB, &json!({"type": "other"})), Message::Ignored);
        let mut bad = area();
        bad["width"] = json!("40");
        assert_eq!(c.message(TAB, &bad), Message::Dropped);
        assert!(c.session(TAB).is_none());
        selecting(&mut c);
        let mut thin = area();
        thin["height"] = json!(0.5);
        assert_eq!(c.message(TAB, &thin), Message::Dropped);
        selecting(&mut c);
        assert_eq!(
            c.message(TAB, &json!({"type": "fullPage", "portrait": true})),
            Message::FullPage { portrait: true }
        );
        assert!(c.session(TAB).is_none());
        selecting(&mut c);
        assert_eq!(
            c.message(TAB, &json!({"type": "cancel"})),
            Message::Cancelled
        );
    }

    #[test]
    fn mark_up_works_on_a_taken_capture_and_esc_puts_it_away() {
        let mut c = Captures::default();
        selecting(&mut c);
        assert!(
            !c.closes_on_escape(TAB),
            "the selection handles its own Esc"
        );
        let Message::Shoot { generation, .. } = c.message(TAB, &area()) else {
            panic!("an area to take");
        };
        c.shot(TAB, generation, Some(image()), None, "n".into());
        c.set_markup(TAB, true);
        assert_eq!(c.phase(TAB), Some(Phase::Markup));
        let marked = CapturedImage {
            path: "/tmp/marked.png".into(),
            ..image()
        };
        c.apply_markup(TAB, marked.clone());
        assert_eq!(c.phase(TAB), Some(Phase::Ready));
        assert_eq!(c.ready(TAB).and_then(|s| s.image.clone()), Some(marked));
        assert!(c.closes_on_escape(TAB));
    }

    #[test]
    fn cancelling_a_capture_removes_its_file_after_the_last_viewer_finishes() {
        let path = std::env::temp_dir().join(format!(
            "bay-capture-owner-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, b"capture").unwrap();
        let image = CapturedImage::new(path.to_string_lossy().into_owned(), 10., 10.).own_file();
        let mut captures = Captures::default();
        let generation = selecting(&mut captures);
        captures.shooting(TAB);
        captures.shot(TAB, generation, Some(image), None, "Capture".into());
        let viewer = captures.ready(TAB).unwrap().clone();
        captures.cancel(TAB);
        assert!(
            path.exists(),
            "an active image consumer still owns the file"
        );
        drop(viewer);
        assert!(
            !path.exists(),
            "the canceled capture leaves no temporary image"
        );
    }

    #[test]
    fn the_engine_s_picture_is_read_from_its_answer() {
        assert_eq!(
            CapturedImage::from_json(&json!({"path": "/tmp/a.png", "width": 10, "height": 20})),
            Some(CapturedImage {
                path: "/tmp/a.png".into(),
                width: 10.,
                height: 20.,
                file: None,
            })
        );
        assert_eq!(CapturedImage::from_json(&json!(null)), None);
        assert_eq!(
            CapturedImage::from_json(&json!({"path": "", "width": 10, "height": 20})),
            None
        );
    }
}
