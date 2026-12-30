//! The Easel canvas's editing without a view (packages/desktop easelEditor.ts, the port of EaselCanvasView in
//! ios/Easel.swift): tools, selection, moving, resizing and drawing, text fields, undo, the clipboard's items, keys
//! and the canvas's menu. The page feeds it pointer and key events and draws what it holds; what it asks of the page
//! (a text field over an item, a link to open) waits in `events`.

use std::collections::VecDeque;

use bay_state::model::Extra;
use indexmap::IndexSet;

use super::geometry::{
    Point, Rect, content_bounds, finite, has_points, item_points, item_rect, safe_url,
    set_line_width, set_points,
};
use crate::library::doc::{Easel, EaselItem};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Select,
    Hand,
    Pen,
    Text,
    Rect,
    Ellipse,
    Arrow,
}

impl Tool {
    pub const ALL: [Self; 7] = [
        Self::Select,
        Self::Hand,
        Self::Pen,
        Self::Text,
        Self::Rect,
        Self::Ellipse,
        Self::Arrow,
    ];

    /// The item kind it draws, for the shape tools.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Hand => "hand",
            Self::Pen => "pen",
            Self::Text => "text",
            Self::Rect => "rect",
            Self::Ellipse => "ellipse",
            Self::Arrow => "arrow",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.kind() == id)
    }

    /// The letter that picks it (TOOL_KEYS).
    fn for_key(key: &str) -> Option<Self> {
        Some(match key {
            "v" => Self::Select,
            "h" => Self::Hand,
            "p" => Self::Pen,
            "t" => Self::Text,
            "r" => Self::Rect,
            "o" => Self::Ellipse,
            "a" => Self::Arrow,
            _ => return None,
        })
    }
}

/// Which of an item's words a text field edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Text,
    Url,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub option: bool,
    pub command: bool,
}

/// A press on the canvas: `button` 1 is the middle one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub modifiers: Modifiers,
    pub button: u8,
    pub click_count: usize,
}

/// An image kept in the Library's folder, to put on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct RetainedImage {
    pub path: String,
    pub width: f64,
    pub height: f64,
}

/// What the editor asks of the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// Show a text field over the item, holding `text`.
    OpenEditor {
        item_id: String,
        key: EditKey,
        text: String,
    },
    CloseEditor,
    OpenLink(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    None,
    Pan,
    Move,
    Resize,
    Marquee,
    Draw,
}

/// The canvas's menu (EaselEditor.menu): id, title, whether it can be chosen.
pub struct MenuEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub enabled: bool,
}

const HISTORY_LIMIT: usize = 100;
const EDIT_ID_LIMIT: usize = 128;

fn empty_document() -> Easel {
    Easel {
        id: String::new(),
        title: String::new(),
        background: "#FFFFFF".into(),
        items: Vec::new(),
        created_at: 0.0.into(),
        updated_at: 0.0.into(),
        space_id: String::new(),
        native_edit_id: None,
    }
}

/// A new item of `kind` at `at`, `width` × `height`.
pub fn new_item(id: String, kind: &str, at: Point, width: f64, height: f64) -> EaselItem {
    EaselItem {
        id,
        kind: kind.to_owned(),
        x: at.x.into(),
        y: at.y.into(),
        width: width.into(),
        height: height.into(),
        color: None,
        font_size: None,
        text: None,
        url: None,
        path: None,
        source: None,
        extra: Extra::new(),
    }
}

/// The canvas and background drops use the same link card.
pub(crate) fn link_item(id: String, at: Point, url: &str, title: &str) -> Option<EaselItem> {
    let address = safe_url(url)?;
    let mut item = new_item(id, "link", at, 320., 80.);
    item.text = Some(if title.is_empty() { url } else { title }.to_owned());
    item.url = Some(address);
    item.font_size = Some(16.0.into());
    Some(item)
}

fn field(item: &EaselItem, key: EditKey) -> Option<&str> {
    match key {
        EditKey::Text => item.text.as_deref(),
        EditKey::Url => item.url.as_deref(),
    }
}

fn moved(item: &EaselItem, dx: f64, dy: f64) -> EaselItem {
    let mut item = item.clone();
    item.x = (finite(Some(item.x.0), 0.) + dx).into();
    item.y = (finite(Some(item.y.0), 0.) + dy).into();
    item
}

enum Edit {
    Items(Vec<EaselItem>),
    Background(String),
}

pub struct EaselEditor {
    pub ink: String,
    pub stroke_width: f64,
    pub document: Easel,
    pub selection: IndexSet<String>,
    pub draft: Option<EaselItem>,
    /// In the canvas's own points.
    pub marquee: Option<Rect>,
    pub viewport: Point,
    pub zoom: f64,
    pub space_held: bool,
    pub tool: Tool,
    /// The canvas's size in points.
    pub size: (f64, f64),
    /// The text field's words while it's up; the page keeps it in step with the field.
    pub editor_text: Option<String>,
    /// What the editor asks of the page, oldest first.
    pub events: Vec<EditorEvent>,
    /// The document as last reported, which the page saves; `emits` counts the reports.
    pub emitted: Easel,
    pub emits: u64,
    ids: Box<dyn FnMut() -> String>,
    clock: Box<dyn FnMut() -> f64>,
    history: Vec<Edit>,
    future: Vec<Edit>,
    emitted_edit_ids: VecDeque<String>,
    editing: Option<(String, EditKey)>,
    mode: Mode,
    down_screen: Point,
    down_world: Point,
    down_viewport: Point,
    before_drag: Option<Easel>,
    drag_items: Vec<EaselItem>,
    drag_selection: IndexSet<String>,
    resizing_corner: usize,
    resize_bounds: Rect,
    stroke_points: Vec<Point>,
}

impl EaselEditor {
    /// An editor making ids with `ids` and timestamps with `clock` (milliseconds).
    pub fn new(ids: Box<dyn FnMut() -> String>, clock: Box<dyn FnMut() -> f64>) -> Self {
        Self {
            ink: "#222222".into(),
            stroke_width: 2.,
            document: empty_document(),
            selection: IndexSet::new(),
            draft: None,
            marquee: None,
            viewport: Point::default(),
            zoom: 1.,
            space_held: false,
            tool: Tool::Select,
            size: (0., 0.),
            editor_text: None,
            events: Vec::new(),
            emitted: empty_document(),
            emits: 0,
            ids,
            clock,
            history: Vec::new(),
            future: Vec::new(),
            emitted_edit_ids: VecDeque::new(),
            editing: None,
            mode: Mode::None,
            down_screen: Point::default(),
            down_world: Point::default(),
            down_viewport: Point::default(),
            before_drag: None,
            drag_items: Vec::new(),
            drag_selection: IndexSet::new(),
            resizing_corner: 0,
            resize_bounds: Rect::default(),
            stroke_points: Vec::new(),
        }
    }

    pub fn items(&self) -> &[EaselItem] {
        &self.document.items
    }

    pub fn can_undo(&self) -> bool {
        !self.history.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// The item a text field is open over, and which of its words.
    pub fn editing(&self) -> Option<(&str, EditKey)> {
        self.editing.as_ref().map(|(id, key)| (id.as_str(), *key))
    }

    /// The selection's ids, sorted, as the state reports them.
    pub fn selection_sorted(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.selection.iter().cloned().collect();
        ids.sort();
        ids
    }

    /// The pointer over the canvas (EaselEditor.cursor): "grab", "grabbing", "text", "default" or "crosshair".
    pub fn cursor(&self) -> &'static str {
        if self.tool == Tool::Hand || self.space_held {
            return if self.mode == Mode::Pan {
                "grabbing"
            } else {
                "grab"
            };
        }
        match self.tool {
            Tool::Text => "text",
            Tool::Select => "default",
            _ => "crosshair",
        }
    }

    /// A document from the app: an echo of this canvas's own edit leaves its selection, gesture and undo alone.
    pub fn load(&mut self, next: Easel) {
        if next == self.document {
            return;
        }
        let same = next.id == self.document.id;
        if same {
            if next.items == self.document.items {
                if next.background != self.document.background {
                    self.remember(Edit::Background(self.document.background.clone()));
                }
                // Persistence may replace updatedAt or rename the document when echoing an edit.
                self.emitted = next.clone();
                self.document = next;
                return;
            }
            if next
                .native_edit_id
                .as_ref()
                .is_some_and(|id| self.emitted_edit_ids.contains(id))
            {
                return;
            }
        }
        let keep_editor = same
            && self.editing.as_ref().is_some_and(|(id, _)| {
                self.document.items.iter().find(|item| &item.id == id)
                    == next.items.iter().find(|item| &item.id == id)
            });
        if !keep_editor {
            self.cancel_editor();
        }
        self.document = next;
        self.history.clear();
        self.future.clear();
        self.before_drag = None;
        self.draft = None;
        self.marquee = None;
        self.mode = Mode::None;
        self.selection.clear();
        if !same {
            self.viewport = Point::default();
            self.zoom = 1.;
        }
        self.emit();
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if tool == self.tool {
            return;
        }
        self.tool = tool;
        // Committing a text edit can emit state; the incoming tool is reported so the toolbar doesn't revert it.
        self.commit_text();
    }

    pub fn world(&self, p: Point) -> Point {
        Point::new(
            p.x / self.zoom + self.viewport.x,
            p.y / self.zoom + self.viewport.y,
        )
    }

    pub fn screen(&self, p: Point) -> Point {
        Point::new(
            (p.x - self.viewport.x) * self.zoom,
            (p.y - self.viewport.y) * self.zoom,
        )
    }

    fn center(&self) -> Point {
        self.world(Point::new(self.size.0 / 2., self.size.1 / 2.))
    }

    pub fn selected_bounds(&self) -> Option<Rect> {
        self.selected().map(item_rect).reduce(Rect::union)
    }

    fn emit(&mut self) {
        if self.document.id.is_empty() {
            return;
        }
        self.emitted = self.document.clone();
        self.emits += 1;
    }

    fn new_id(&mut self) -> String {
        (self.ids)()
    }

    fn mark_edit(&mut self) {
        let id = self.new_id();
        self.document.native_edit_id = Some(id.clone());
        self.emitted_edit_ids.push_back(id);
        if self.emitted_edit_ids.len() > EDIT_ID_LIMIT {
            self.emitted_edit_ids.pop_front();
        }
    }

    fn record(&mut self, previous: Easel) {
        if previous == self.document {
            return self.emit();
        }
        self.remember(Edit::Items(previous.items));
        self.document.updated_at = (self.clock)().into();
        self.mark_edit();
        self.emit();
    }

    fn remember(&mut self, previous: Edit) {
        self.history.push(previous);
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        self.future.clear();
    }

    pub fn undo(&mut self) {
        self.step(true);
    }

    pub fn redo(&mut self) {
        self.step(false);
    }

    /// Swap only the part this edit changed.
    fn step(&mut self, back: bool) {
        self.commit_text();
        let (from, to) = if back {
            (&mut self.history, &mut self.future)
        } else {
            (&mut self.future, &mut self.history)
        };
        let Some(edit) = from.pop() else {
            return;
        };
        to.push(match edit {
            Edit::Items(items) => Edit::Items(std::mem::replace(&mut self.document.items, items)),
            Edit::Background(color) => {
                Edit::Background(std::mem::replace(&mut self.document.background, color))
            }
        });
        self.document.updated_at = (self.clock)().into();
        self.mark_edit();
        self.selection.clear();
        self.emit();
    }

    pub fn select_all(&mut self) {
        self.selection = self.document.items.iter().map(|i| i.id.clone()).collect();
    }

    pub fn delete_selection(&mut self) {
        self.commit_text();
        if self.selection.is_empty() {
            return;
        }
        let previous = self.document.clone();
        let selection = std::mem::take(&mut self.selection);
        self.document.items.retain(|i| !selection.contains(&i.id));
        self.record(previous);
    }

    pub fn duplicate_selection(&mut self) {
        self.commit_text();
        let chosen: Vec<EaselItem> = self.chosen();
        self.insert_copies(&chosen, None);
    }

    fn chosen(&self) -> Vec<EaselItem> {
        self.selected().cloned().collect()
    }

    /// The selected items, in the document's order.
    fn selected(&self) -> impl Iterator<Item = &EaselItem> {
        self.document
            .items
            .iter()
            .filter(|i| self.selection.contains(&i.id))
    }

    pub fn reorder(&mut self, front: bool) {
        self.commit_text();
        if self.selection.is_empty() {
            return;
        }
        let previous = self.document.clone();
        let (chosen, remaining): (Vec<EaselItem>, Vec<EaselItem>) = self
            .document
            .items
            .drain(..)
            .partition(|i| self.selection.contains(&i.id));
        self.document.items = if front {
            remaining.into_iter().chain(chosen).collect()
        } else {
            chosen.into_iter().chain(remaining).collect()
        };
        self.record(previous);
    }

    /// Zooms by `factor`, keeping the point `at` (the middle when none) still.
    pub fn zoom_by(&mut self, factor: f64, at: Option<Point>) {
        self.commit_text();
        let anchor = at.unwrap_or_else(|| Point::new(self.size.0 / 2., self.size.1 / 2.));
        let location = self.world(anchor);
        self.zoom = (self.zoom * factor).clamp(0.05, 8.);
        self.viewport = Point::new(
            location.x - anchor.x / self.zoom,
            location.y - anchor.y / self.zoom,
        );
    }

    /// Shows every item, a 32 point margin round them.
    pub fn fit(&mut self) {
        self.commit_text();
        let Some(b) = content_bounds(&self.document.items) else {
            self.viewport = Point::default();
            self.zoom = 1.;
            return;
        };
        let (width, height) = self.size;
        self.zoom = ((width - 64.).max(1.) / b.width)
            .min((height - 64.).max(1.) / b.height)
            .clamp(0.05, 4.);
        self.viewport = Point::new(
            b.x + b.width / 2. - width / (2. * self.zoom),
            b.y + b.height / 2. - height / (2. * self.zoom),
        );
    }

    /// `delta` in points, as a page would scroll.
    pub fn scroll(&mut self, delta: Point) {
        self.commit_text();
        self.viewport = Point::new(
            self.viewport.x + delta.x / self.zoom,
            self.viewport.y + delta.y / self.zoom,
        );
    }

    fn make_item(&mut self, kind: &str, at: Point, width: f64, height: f64) -> EaselItem {
        let id = self.new_id();
        let mut item = new_item(id, kind, at, width, height);
        item.color = Some(self.ink.clone());
        set_line_width(&mut item, self.stroke_width);
        item
    }

    /// A note at `at` (the middle when none); an empty one opens its text field.
    pub fn add_text(&mut self, text: &str, at: Option<Point>) {
        self.commit_text();
        let previous = self.document.clone();
        let at = at.unwrap_or_else(|| self.center());
        let lines = text.split('\n').count() as f64;
        let mut item = self.make_item("text", at, 280., (lines * 30.).max(40.));
        item.text = Some(text.to_owned());
        item.font_size = Some(24.0.into());
        let id = item.id.clone();
        self.document.items.push(item);
        self.selection = IndexSet::from([id.clone()]);
        self.record(previous);
        if text.is_empty() {
            self.begin_editing(&id, EditKey::Text);
        }
    }

    /// A link card; only a web address makes one.
    pub fn add_link(&mut self, url: &str, title: &str, at: Option<Point>) {
        self.commit_text();
        let at = at.unwrap_or_else(|| self.center());
        let Some(mut item) = link_item(self.new_id(), at, url, title) else {
            return;
        };
        let previous = self.document.clone();
        item.color = Some(self.ink.clone());
        set_line_width(&mut item, self.stroke_width);
        let id = item.id.clone();
        self.document.items.push(item);
        self.selection = IndexSet::from([id]);
        self.record(previous);
    }

    /// Images at their size, at most 640 across, each a step along from the last.
    pub fn insert_images(&mut self, retained: &[RetainedImage], at: Option<Point>) {
        self.commit_text();
        if retained.is_empty() {
            return;
        }
        let point = at.unwrap_or_else(|| self.center());
        let previous = self.document.clone();
        let mut added = IndexSet::new();
        for (index, media) in retained.iter().enumerate() {
            let scale = (640. / media.width.max(media.height)).min(1.);
            let step = index as f64 * 24.;
            let mut item = self.make_item(
                "image",
                Point::new(point.x + step, point.y + step),
                media.width * scale,
                media.height * scale,
            );
            item.path = Some(media.path.clone());
            added.insert(item.id.clone());
            self.document.items.push(item);
        }
        self.selection = added;
        self.record(previous);
    }

    /// Copies of `copies` with new ids, at `at` or a step along.
    pub fn insert_copies(&mut self, copies: &[EaselItem], at: Option<Point>) {
        if copies.is_empty() {
            return;
        }
        let previous = self.document.clone();
        let b = content_bounds(copies).unwrap_or_default();
        let (dx, dy) = at.map_or((24., 24.), |p| (p.x - b.x, p.y - b.y));
        let mut added = IndexSet::new();
        for copy in copies {
            let mut item = moved(copy, dx, dy);
            item.id = self.new_id();
            added.insert(item.id.clone());
            self.document.items.push(item);
        }
        self.selection = added;
        self.record(previous);
    }

    /// The selection for the clipboard: its items as JSON, and their links or text as plain text.
    pub fn copy_selection(&mut self) -> Option<(String, String)> {
        self.commit_text();
        let chosen = self.chosen();
        if chosen.is_empty() {
            return None;
        }
        let plain: Vec<&str> = chosen
            .iter()
            .filter_map(|i| i.url.as_deref().or(i.text.as_deref()))
            .collect();
        Some((
            serde_json::to_string(&chosen).unwrap_or_default(),
            plain.join("\n"),
        ))
    }

    /// Pasted text: a link when it is one, else a note. False when there's nothing to paste.
    pub fn paste_text(&mut self, text: &str, at: Option<Point>) -> bool {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return false;
        }
        if safe_url(trimmed).is_some() {
            self.add_link(trimmed, trimmed, at);
        } else {
            self.add_text(text, at);
        }
        true
    }

    /// Items copied from a canvas, as JSON; false when it isn't a list of them.
    pub fn paste_items(&mut self, json: &str, at: Option<Point>) -> bool {
        let Ok(copied) = serde_json::from_str::<Vec<EaselItem>>(json) else {
            return false;
        };
        if copied.is_empty() {
            return false;
        }
        self.commit_text();
        let at = at.unwrap_or_else(|| self.center());
        self.insert_copies(&copied, Some(at));
        true
    }

    // MARK: Pointer

    pub fn pointer_down(&mut self, p: Point, press: Press) {
        self.commit_text();
        let m = press.modifiers;
        self.down_screen = p;
        self.down_world = self.world(p);
        self.down_viewport = self.viewport;
        self.before_drag = Some(self.document.clone());
        self.drag_selection = self.selection.clone();
        if self.tool == Tool::Hand || self.space_held || press.button == 1 {
            self.mode = Mode::Pan;
            return;
        }
        if self.tool == Tool::Text {
            self.add_text("", Some(self.down_world));
            self.mode = Mode::None;
            return;
        }
        if self.tool != Tool::Select {
            self.mode = Mode::Draw;
            let kind = self.tool.kind();
            self.draft = Some(self.make_item(kind, self.down_world, 1., 1.));
            self.stroke_points = vec![self.down_world];
            return;
        }
        if let Some(b) = self.selected_bounds() {
            let corner = b.corners().iter().position(|c| {
                let s = self.screen(*c);
                (s.x - p.x).hypot(s.y - p.y) < 9.
            });
            if let Some(corner) = corner {
                self.resizing_corner = corner;
                self.resize_bounds = b;
                self.mode = Mode::Resize;
                return;
            }
        }
        let Some(hit) = self.item_at(self.down_world, 4. / self.zoom).cloned() else {
            if !m.shift {
                self.selection.clear();
            }
            self.drag_selection = self.selection.clone();
            self.mode = Mode::Marquee;
            return;
        };
        if m.command
            && let Some(url) = hit.url.as_deref().filter(|u| safe_url(u).is_some())
        {
            self.events.push(EditorEvent::OpenLink(url.to_owned()));
            self.mode = Mode::None;
            return;
        }
        if press.click_count == 2 && matches!(hit.kind.as_str(), "text" | "link") {
            self.selection = IndexSet::from([hit.id.clone()]);
            let key = if m.option && hit.kind == "link" {
                EditKey::Url
            } else {
                EditKey::Text
            };
            self.begin_editing(&hit.id, key);
            self.mode = Mode::None;
            return;
        }
        if m.shift {
            if self.selection.shift_remove(&hit.id) {
                self.mode = Mode::None;
                return;
            }
            self.selection.insert(hit.id.clone());
        } else if !self.selection.contains(&hit.id) {
            self.selection = IndexSet::from([hit.id.clone()]);
        }
        if m.option {
            // Option-drag duplicates in one history entry when released.
            let mut copies = Vec::new();
            for item in self.chosen() {
                let mut copy = item;
                copy.id = self.new_id();
                copies.push(copy);
            }
            self.selection = copies.iter().map(|i| i.id.clone()).collect();
            self.document.items.extend(copies);
            self.mark_edit();
        }
        // Movement starts from the post-duplicate items, but undo returns to before duplication.
        self.drag_items = self.document.items.clone();
        self.mode = Mode::Move;
    }

    fn item_at(&self, p: Point, slop: f64) -> Option<&EaselItem> {
        self.document
            .items
            .iter()
            .rev()
            .find(|i| item_rect(i).inset(-slop).contains(p))
    }

    pub fn pointer_move(&mut self, p: Point, shift: bool) {
        let at = self.world(p);
        let (dx, dy) = (at.x - self.down_world.x, at.y - self.down_world.y);
        match self.mode {
            Mode::Pan => {
                self.viewport = Point::new(
                    self.down_viewport.x - (p.x - self.down_screen.x) / self.zoom,
                    self.down_viewport.y - (p.y - self.down_screen.y) / self.zoom,
                );
            }
            Mode::Move => {
                self.document.items = self
                    .drag_items
                    .iter()
                    .map(|i| {
                        if self.selection.contains(&i.id) {
                            moved(i, dx, dy)
                        } else {
                            i.clone()
                        }
                    })
                    .collect();
            }
            Mode::Resize => self.resize_to(at, shift),
            Mode::Marquee => {
                self.marquee = Some(Rect::new(
                    p.x.min(self.down_screen.x),
                    p.y.min(self.down_screen.y),
                    (p.x - self.down_screen.x).abs(),
                    (p.y - self.down_screen.y).abs(),
                ));
                let b = Rect::new(
                    at.x.min(self.down_world.x),
                    at.y.min(self.down_world.y),
                    dx.abs(),
                    dy.abs(),
                );
                let mut selection = self.drag_selection.clone();
                selection.extend(
                    self.document
                        .items
                        .iter()
                        .filter(|i| b.intersects(item_rect(i)))
                        .map(|i| i.id.clone()),
                );
                self.selection = selection;
            }
            Mode::Draw => self.draw_to(at, dx, dy, shift),
            Mode::None => {}
        }
    }

    fn resize_to(&mut self, at: Point, keep_ratio: bool) {
        let Some(previous) = self.before_drag.as_ref().map(|d| d.items.clone()) else {
            return;
        };
        let b = self.resize_bounds;
        let opposite = b.corners()[(self.resizing_corner + 2) % 4];
        let mut target = Rect::new(
            opposite.x.min(at.x),
            opposite.y.min(at.y),
            (opposite.x - at.x).abs().max(4.),
            (opposite.y - at.y).abs().max(4.),
        );
        if keep_ratio {
            target.height = target.width / (b.width / b.height.max(1.)).max(0.001);
            if self.resizing_corner < 2 {
                target.y = opposite.y - target.height;
            }
        }
        let sx = target.width / b.width.max(1.);
        let sy = target.height / b.height.max(1.);
        self.document.items = previous
            .into_iter()
            .map(|value| {
                if !self.selection.contains(&value.id) {
                    return value;
                }
                let old = item_rect(&value);
                let mut item = value.clone();
                item.x = (target.x + (old.x - b.x) * sx).into();
                item.y = (target.y + (old.y - b.y) * sy).into();
                item.width = (old.width * sx).into();
                item.height = (old.height * sy).into();
                if has_points(&value) {
                    let points: Vec<Point> = item_points(&value)
                        .iter()
                        .map(|p| Point::new(p.x * sx, p.y * sy))
                        .collect();
                    set_points(&mut item, &points);
                }
                if let Some(size) = value.font_size {
                    item.font_size = Some((finite(Some(size.0), 24.) * sx.min(sy)).max(1.).into());
                }
                item
            })
            .collect();
    }

    fn draw_to(&mut self, at: Point, dx: f64, dy: f64, keep_square: bool) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let start = self.down_world;
        let mut end = at;
        if keep_square && matches!(self.tool, Tool::Rect | Tool::Ellipse) {
            let size = dx.abs().max(dy.abs());
            end = Point::new(
                start.x + if dx < 0. { -size } else { size },
                start.y + if dy < 0. { -size } else { size },
            );
        }
        if self.tool == Tool::Pen {
            self.stroke_points.push(at);
        }
        let segment = [start, end];
        let points = if self.tool == Tool::Pen {
            self.stroke_points.as_slice()
        } else {
            &segment
        };
        let min_x = points.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let min_y = points.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_x = points.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let max_y = points.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        draft.x = min_x.into();
        draft.y = min_y.into();
        draft.width = (max_x - min_x).max(1.).into();
        draft.height = (max_y - min_y).max(1.).into();
        if matches!(self.tool, Tool::Pen | Tool::Arrow) {
            let relative: Vec<Point> = points
                .iter()
                .map(|p| Point::new(p.x - min_x, p.y - min_y))
                .collect();
            set_points(draft, &relative);
        }
    }

    pub fn pointer_up(&mut self) {
        let previous = self.before_drag.take();
        let mode = std::mem::take(&mut self.mode);
        if mode == Mode::Draw
            && let Some(mut item) = self.draft.take()
        {
            if self.tool == Tool::Pen && !has_points(&item) {
                set_points(&mut item, &[Point::default()]);
            }
            let r = item_rect(&item);
            // Drawn, not selected: the tool stays ready for the next mark (V selects).
            if self.tool == Tool::Pen || r.width.max(r.height) * self.zoom > 3. {
                self.document.items.push(item);
                self.selection.clear();
            }
        }
        self.draft = None;
        self.marquee = None;
        self.drag_items.clear();
        self.stroke_points.clear();
        if matches!(mode, Mode::Draw | Mode::Move | Mode::Resize)
            && let Some(previous) = previous
        {
            self.record(previous);
        }
    }

    /// Closing can happen before mouse-up or blur. Preserve a gesture in progress and
    /// merge edits from other windows before committing a focused text field.
    pub fn finish_edit(&mut self, latest: &Easel) {
        if self.dragging() {
            self.pointer_up();
        } else if latest != &self.document {
            self.load(latest.clone());
        }
        self.commit_text();
    }

    /// Whether a gesture is under way.
    pub fn dragging(&self) -> bool {
        self.mode != Mode::None
    }

    // MARK: Text

    /// Opens the text field over the item.
    pub fn begin_editing(&mut self, item_id: &str, key: EditKey) {
        self.commit_text();
        let Some(item) = self.document.items.iter().find(|i| i.id == item_id) else {
            return;
        };
        let text = field(item, key).unwrap_or_default().to_owned();
        self.editing = Some((item_id.to_owned(), key));
        self.editor_text = Some(text.clone());
        self.events.push(EditorEvent::OpenEditor {
            item_id: item_id.to_owned(),
            key,
            text,
        });
    }

    pub fn cancel_editor(&mut self) {
        if self.editing.take().is_none() {
            return;
        }
        self.editor_text = None;
        self.events.push(EditorEvent::CloseEditor);
    }

    /// The text field's words go to its item (a link's address only when it's a web one), and it closes.
    pub fn commit_text(&mut self) {
        let Some((id, key)) = self.editing.clone() else {
            return;
        };
        let text = self.editor_text.clone();
        self.cancel_editor();
        let Some(text) = text else {
            return;
        };
        let Some(index) = self.document.items.iter().position(|i| i.id == id) else {
            return;
        };
        if field(&self.document.items[index], key) == Some(text.as_str()) {
            return;
        }
        let value = match key {
            EditKey::Url => match safe_url(&text) {
                Some(url) => url,
                None => return,
            },
            EditKey::Text => text,
        };
        let previous = self.document.clone();
        let item = &mut self.document.items[index];
        match key {
            EditKey::Text => item.text = Some(value),
            EditKey::Url => item.url = Some(value),
        }
        self.record(previous);
    }

    // MARK: Keys

    /// A key on the canvas, named as the web names it ("v", "Backspace", "ArrowLeft", " "); whether it took it.
    pub fn key_down(&mut self, key: &str, m: Modifiers) -> bool {
        let lower = key.to_lowercase();
        if !m.command
            && !m.option
            && let Some(tool) = Tool::for_key(&lower)
        {
            self.set_tool(tool);
            return true;
        }
        if m.command {
            match lower.as_str() {
                "z" if m.shift => self.redo(),
                "z" => self.undo(),
                "a" => self.select_all(),
                "d" => self.duplicate_selection(),
                "+" | "=" => self.zoom_by(1.2, None),
                "-" => self.zoom_by(1. / 1.2, None),
                "0" => self.fit(),
                "]" => self.reorder(true),
                "[" => self.reorder(false),
                _ => return false,
            }
            return true;
        }
        match key {
            " " => {
                self.space_held = true;
                return true;
            }
            "Backspace" | "Delete" => {
                self.delete_selection();
                return true;
            }
            "Escape" => {
                self.cancel_gesture();
                return true;
            }
            "Enter" => {
                let Some(id) = self
                    .selected()
                    .find(|i| matches!(i.kind.as_str(), "text" | "link"))
                    .map(|i| i.id.clone())
                else {
                    return false;
                };
                self.begin_editing(&id, EditKey::Text);
                return true;
            }
            _ => {}
        }
        let step = if m.shift { 10. } else { 1. };
        let arrow = match key {
            "ArrowLeft" => Point::new(-step, 0.),
            "ArrowRight" => Point::new(step, 0.),
            "ArrowUp" => Point::new(0., -step),
            "ArrowDown" => Point::new(0., step),
            _ => return false,
        };
        if self.selection.is_empty() {
            return false;
        }
        let previous = self.document.clone();
        for item in &mut self.document.items {
            if self.selection.contains(&item.id) {
                *item = moved(item, arrow.x, arrow.y);
            }
        }
        self.record(previous);
        true
    }

    pub fn key_up(&mut self, key: &str) {
        if key == " " {
            self.space_held = false;
        }
    }

    fn cancel_gesture(&mut self) {
        if let Some(before) = self.before_drag.take() {
            let changed = before.items != self.document.items;
            self.document = before;
            if changed {
                self.mark_edit();
            }
        }
        self.mode = Mode::None;
        self.draft = None;
        self.marquee = None;
        self.selection.clear();
    }

    // MARK: Context menu

    /// Selects what's under a right click.
    pub fn menu_at(&mut self, p: Point) {
        self.commit_text();
        let at = self.world(p);
        if let Some(id) = self.item_at(at, 0.).map(|i| i.id.clone())
            && !self.selection.contains(&id)
        {
            self.selection = IndexSet::from([id]);
        }
    }

    fn selected_link_url(&self) -> Option<String> {
        self.selected().find_map(|i| {
            let url = i
                .url
                .as_deref()
                .or(i.source.as_ref().map(|s| s.url.as_str()))?;
            safe_url(url).map(|_| url.to_owned())
        })
    }

    pub fn menu(&self) -> Vec<MenuEntry> {
        let selected = !self.selection.is_empty();
        let entry = |id, title, enabled| MenuEntry { id, title, enabled };
        vec![
            entry("undo", "Undo", self.can_undo()),
            entry("redo", "Redo", self.can_redo()),
            entry("cut", "Cut", selected),
            entry("copy", "Copy", selected),
            entry("paste", "Paste", true),
            entry("duplicate", "Duplicate", selected),
            entry("selectAll", "Select All", !self.document.items.is_empty()),
            entry("delete", "Delete", selected),
            entry(
                "editLink",
                "Edit Link URL",
                self.selected().any(|i| i.kind == "link"),
            ),
            entry("openLink", "Open Link", self.selected_link_url().is_some()),
        ]
    }

    /// A menu item that needs no clipboard.
    pub fn run_menu(&mut self, id: &str) {
        match id {
            "undo" => self.undo(),
            "redo" => self.redo(),
            "duplicate" => self.duplicate_selection(),
            "selectAll" => self.select_all(),
            "delete" => self.delete_selection(),
            "editLink" => {
                let link = self.selected().find(|i| i.kind == "link");
                if let Some(id) = link.map(|i| i.id.clone()) {
                    self.begin_editing(&id, EditKey::Url);
                }
            }
            "openLink" => {
                if let Some(url) = self.selected_link_url() {
                    self.events.push(EditorEvent::OpenLink(url));
                }
            }
            _ => {}
        }
    }

    /// The editor's requests, for the page to act on.
    pub fn take_events(&mut self) -> Vec<EditorEvent> {
        std::mem::take(&mut self.events)
    }
}
