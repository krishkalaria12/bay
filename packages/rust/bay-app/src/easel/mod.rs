//! bay://easel/<id> (components/library/EaselPage.tsx): the Easel's title and actions, the tools, colours and line
//! width, and the canvas (EaselCanvasView in ios/Easel.swift) with its zoom controls and a capture's source. Editing
//! is bay-runtime's EaselEditor; every edit is saved back to library.json, and an edit from elsewhere (another window,
//! a rename) comes back in.

mod files;
mod live;
mod paint;
pub(crate) use paint::decode as decode_image;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use bay_runtime::easel::editor::{EaselEditor, EditKey, EditorEvent, Modifiers, Press, Tool};
use bay_runtime::easel::geometry::{Point, is_live, item_rect};
use bay_runtime::easel::library::EaselPatch;
use bay_runtime::library::doc::{Easel, easel_id_of, web_link};
use bay_theme::Theme;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Bounds, ClipboardEntry, ClipboardItem, Context,
    CursorStyle, DispatchPhase, Entity, ExternalItems, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Render, SharedString,
    Stateful, StatefulInteractiveElement, Styled, WeakEntity, Window, actions, canvas, div,
    prelude::FluentBuilder, px,
};

use crate::app::Shell;
use crate::pages::{button, page_theme};
use crate::toast::{Toast, show};

actions!(
    easel,
    [
        Undo, Redo, SelectAll, Copy, Cut, Paste, Duplicate, ZoomIn, ZoomOut, Fit, Front, Back
    ]
);

/// The tools (TOOLS): the tool, its symbol and its tooltip.
const TOOLS: [(Tool, &str, &str); 7] = [
    (Tool::Select, "cursorarrow", "Select (V)"),
    (Tool::Hand, "hand.draw", "Pan (H or hold Space)"),
    (Tool::Pen, "pencil.tip", "Draw (P)"),
    (Tool::Text, "textformat", "Text (T)"),
    (Tool::Rect, "rectangle", "Rectangle (R)"),
    (Tool::Ellipse, "circle", "Ellipse (O)"),
    (Tool::Arrow, "arrow.up.right", "Arrow (A)"),
];

const COLORS: [&str; 8] = [
    "#242424", "#E5484D", "#E98C2B", "#EBCB43", "#42A372", "#3684D6", "#9163CB", "#FFFFFF",
];

/// The Canvas Color menu's choices.
const BACKGROUNDS: [(&str, &str); 4] = [
    ("#FFFFFF", "White"),
    ("#F2F0EB", "Paper"),
    ("#EAF1F7", "Blue"),
    ("#252628", "Charcoal"),
];

const CONTEXT: &str = "EaselCanvas";

/// The canvas's keys, ahead of the window's own (⌘Z is the sidebar's undo there).
fn bind_keys(cx: &mut App) {
    thread_local!(static BOUND: Cell<bool> = const { Cell::new(false) });
    if BOUND.with(|b| b.replace(true)) {
        return;
    }
    cx.bind_keys(key_bindings(cfg!(target_os = "macos")));
}

fn key_bindings(macos: bool) -> Vec<KeyBinding> {
    let c = Some(CONTEXT);
    if macos {
        vec![
            KeyBinding::new("cmd-z", Undo, c),
            KeyBinding::new("cmd-shift-z", Redo, c),
            KeyBinding::new("cmd-a", SelectAll, c),
            KeyBinding::new("cmd-c", Copy, c),
            KeyBinding::new("cmd-x", Cut, c),
            KeyBinding::new("cmd-v", Paste, c),
            KeyBinding::new("cmd-d", Duplicate, c),
            KeyBinding::new("cmd-=", ZoomIn, c),
            KeyBinding::new("cmd-+", ZoomIn, c),
            KeyBinding::new("cmd--", ZoomOut, c),
            KeyBinding::new("cmd-0", Fit, c),
            KeyBinding::new("cmd-]", Front, c),
            KeyBinding::new("cmd-[", Back, c),
        ]
    } else {
        vec![
            KeyBinding::new("ctrl-z", Undo, c),
            KeyBinding::new("ctrl-shift-z", Redo, c),
            KeyBinding::new("ctrl-y", Redo, c),
            KeyBinding::new("ctrl-a", SelectAll, c),
            KeyBinding::new("ctrl-c", Copy, c),
            KeyBinding::new("ctrl-x", Cut, c),
            KeyBinding::new("ctrl-v", Paste, c),
            KeyBinding::new("ctrl-d", Duplicate, c),
            KeyBinding::new("ctrl-=", ZoomIn, c),
            KeyBinding::new("ctrl-+", ZoomIn, c),
            KeyBinding::new("ctrl--", ZoomOut, c),
            KeyBinding::new("ctrl-0", Fit, c),
            KeyBinding::new("ctrl-]", Front, c),
            KeyBinding::new("ctrl-[", Back, c),
        ]
    }
}

thread_local! {
    /// The Easel pages open, by tab, for the dev harness.
    static OPEN: RefCell<HashMap<String, WeakEntity<EaselPage>>> = RefCell::new(HashMap::new());
}

/// A fresh id: 32 hex digits from the clock and the process's random hasher.
pub fn fresh_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    thread_local!(static COUNT: Cell<u64> = const { Cell::new(0) });
    let n = COUNT.with(|c| {
        c.set(c.get() + 1);
        c.get()
    });
    let mut out = String::new();
    for salt in 0..2u64 {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(n);
        h.write_u64(salt);
        h.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos()),
        );
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_secs_f64() * 1000.)
}

pub struct EaselPage {
    shell: Entity<Shell>,
    window_id: String,
    tab_id: String,
    editor: EaselEditor,
    title: Entity<TextInput>,
    field: Entity<TextInput>,
    color: &'static str,
    width: f64,
    focus: FocusHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    saved: u64,
    live: live::Clips,
    handle: AnyWindowHandle,
    /// Where the keyboard was when the page last drew, for the dev harness: "field", "canvas" or "".
    focused: &'static str,
}

impl EaselPage {
    pub fn new(
        shell: Entity<Shell>,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::library::start(cx);
        bind_keys(cx);
        let title = cx.new(|cx| TextInput::new("Untitled Easel", cx));
        cx.subscribe_in(&title, window, |this, field, _: &TextChanged, _, cx| {
            let text = field.read(cx).text().to_owned();
            this.rename(text, cx);
        })
        .detach();
        let title_focus = title.read(cx).focus_handle(cx);
        cx.on_blur(&title_focus, window, |this, _, cx| {
            // An emptied title goes back to the default when the field is left (onBlur).
            if this.document().is_some_and(|d| d.title.trim().is_empty()) {
                this.rename("Untitled Easel".into(), cx);
            }
        })
        .detach();
        let field = cx.new(|cx| {
            let mut field = TextInput::new("", cx);
            field.set_accessibility_label("Easel text", cx);
            field.set_multiline(4, cx);
            field
        });
        cx.subscribe_in(&field, window, |this, field, _: &TextChanged, _, cx| {
            this.editor.editor_text = Some(field.read(cx).text().to_owned());
        })
        .detach();
        let field_focus = field.read(cx).focus_handle(cx);
        cx.on_blur(&field_focus, window, |this, window, cx| {
            // Leaving the field keeps what was typed (controlTextDidEndEditing).
            this.editor.commit_text();
            this.sync(window, cx);
        })
        .detach();
        cx.observe_global_in::<crate::library::LibraryState>(window, |this, _, cx| {
            this.reload(cx);
        })
        .detach();
        cx.observe_in(&shell, window, |this, _, _, cx| this.reload(cx))
            .detach();
        let mut editor = EaselEditor::new(Box::new(fresh_id), Box::new(now_ms));
        editor.ink = COLORS[0].to_owned();
        editor.stroke_width = 3.;
        let mut page = Self {
            shell,
            window_id: window_id.to_owned(),
            tab_id: tab_id.to_owned(),
            editor,
            title,
            field,
            color: COLORS[0],
            width: 3.,
            focus: cx.focus_handle(),
            bounds: Rc::new(Cell::new(Bounds::default())),
            saved: 0,
            live: live::Clips::default(),
            handle: window.window_handle(),
            focused: "",
        };
        page.reload(cx);
        let me = cx.entity().downgrade();
        OPEN.with(|o| o.borrow_mut().insert(tab_id.to_owned(), me));
        page
    }

    fn easel_id(&self, cx: &App) -> Option<String> {
        self.shell
            .read(cx)
            .store
            .tabs
            .get(&self.tab_id)
            .and_then(|t| easel_id_of(t.destination()))
    }

    fn private(&self, cx: &App) -> bool {
        self.shell
            .read(cx)
            .store
            .windows
            .get(&self.window_id)
            .is_some_and(|w| w.incognito)
    }

    fn document(&self) -> Option<&Easel> {
        (!self.editor.document.id.is_empty()).then_some(&self.editor.document)
    }

    /// The Library's copy of the Easel comes into the canvas (the document prop).
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.easel_id(cx) else {
            return;
        };
        let doc = crate::library::state(cx).and_then(|s| s.data.easels.get(&id).cloned());
        let Some(doc) = doc else {
            return;
        };
        if doc != self.editor.document {
            let title = doc.title.clone();
            self.editor.load(doc);
            self.saved = self.editor.emits;
            self.title.update(cx, |field, cx| {
                if field.text() != title {
                    field.set_text(title, cx);
                    field.move_to_end(cx);
                }
            });
            cx.notify();
        }
    }

    fn rename(&mut self, title: String, cx: &mut Context<Self>) {
        let Some(id) = self.document().map(|d| d.id.clone()) else {
            return;
        };
        let patch = EaselPatch {
            title: Some(title),
            ..Default::default()
        };
        crate::library::change(cx, |d| d.update_easel(&id, patch, None, now_ms()));
    }

    fn patch(&mut self, patch: EaselPatch, cx: &mut Context<Self>) {
        let Some(id) = self.document().map(|d| d.id.clone()) else {
            return;
        };
        crate::library::change(cx, |d| d.update_easel(&id, patch, None, now_ms()));
    }

    /// What the editor asked for, done; its document saved when it changed (onChange, applyEaselDocument).
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for event in self.editor.take_events() {
            match event {
                EditorEvent::OpenEditor { text, .. } => {
                    self.field.update(cx, |field, cx| field.set_text(text, cx));
                    let focus = self.field.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                }
                EditorEvent::CloseEditor => {
                    if self.field.read(cx).focus_handle(cx).is_focused(window) {
                        window.focus(&self.focus, cx);
                    }
                }
                EditorEvent::OpenLink(url) => self.open_link(&url, cx),
            }
        }
        if self.editor.emits != self.saved {
            self.saved = self.editor.emits;
            let doc = self.editor.emitted.clone();
            let id = doc.id.clone();
            crate::library::change(cx, |d| {
                d.apply_easel_document(&id, &doc, now_ms(), || format!("media-{}", fresh_id()))
            });
        }
        cx.notify();
    }

    /// A link from the canvas opens in a new tab (onOpenLink): web ones only.
    fn open_link(&self, url: &str, cx: &mut App) {
        if web_link(url) {
            crate::pages::open_from_page(
                &self.shell,
                &self.window_id,
                url,
                bay_runtime::open::OpenMode::Foreground,
                cx,
            );
        }
    }

    fn local(&self, position: gpui::Point<Pixels>) -> Point {
        let origin = self.bounds.get().origin;
        Point::new(
            f64::from(f32::from(position.x - origin.x)),
            f64::from(f32::from(position.y - origin.y)),
        )
    }

    fn modifiers(m: gpui::Modifiers) -> Modifiers {
        Modifiers {
            shift: m.shift,
            option: m.alt,
            command: m.platform,
        }
    }

    fn pressed(
        &mut self,
        event: &MouseDownEvent,
        button: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The canvas takes focus itself: a text field the press opens keeps it.
        window.prevent_default();
        window.focus(&self.focus, cx);
        let at = self.local(event.position);
        self.editor.pointer_down(
            at,
            Press {
                modifiers: Self::modifiers(event.modifiers),
                button,
                click_count: event.click_count,
            },
        );
        self.sync(window, cx);
    }

    fn moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.editor.dragging() {
            return;
        }
        let at = self.local(event.position);
        self.editor.pointer_move(at, event.modifiers.shift);
        cx.notify();
    }

    fn released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editor.dragging() {
            return;
        }
        self.editor.pointer_up();
        self.sync(window, cx);
    }

    /// The canvas's menu at the pointer (menuFor).
    fn context_menu(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        self.editor.menu_at(self.local(event.position));
        cx.notify();
        let items: Vec<MenuItem> = self
            .editor
            .menu()
            .into_iter()
            .map(|e| MenuItem::action(e.id, e.title).enabled(e.enabled))
            .collect();
        let origin = window.window_handle();
        let this = cx.weak_entity();
        let document = self.editor.document.id.clone();
        let selection = self.editor.selection.clone();
        crate::platform::menus::show(window, items, cx, move |answer, cx| {
            let Ok(Some(choice)) = answer else { return };
            let _ = origin.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.editor.document.id == document && this.editor.selection == selection {
                        this.run_canvas_menu(&choice, window, cx);
                    }
                });
            });
        });
    }

    /// A canvas menu choice: the clipboard's here, the rest the editor's (runMenu).
    fn run_canvas_menu(&mut self, choice: &str, window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            "copy" => self.copy(cx),
            "cut" => {
                self.copy(cx);
                self.editor.delete_selection();
            }
            "paste" => self.paste(window, cx),
            other => self.editor.run_menu(other),
        }
        self.sync(window, cx);
    }

    /// The selection's items for another canvas, and their links or text for other apps.
    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some((items, plain)) = self.editor.copy_selection() {
            // A check notes the copy in BAY_DEV_CLIPBOARD's log, off the clipboard.
            if std::env::var_os("BAY_DEV_CLIPBOARD").is_some() {
                return crate::site::copy_text(&plain, cx);
            }
            let value: serde_json::Value = serde_json::from_str(&items).unwrap_or_default();
            cx.write_to_clipboard(ClipboardItem::new_string_with_json_metadata(plain, value));
        }
    }

    /// Items copied from a canvas, an image, an image file, a link or text (paste).
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        for entry in item.entries() {
            match entry {
                ClipboardEntry::String(s) => {
                    if let Some(items) = s.metadata_json::<serde_json::Value>()
                        && self.editor.paste_items(&items.to_string(), None)
                    {
                        break;
                    }
                    let text = s.text().trim().to_owned();
                    if bay_runtime::library::doc::local_path(&text) {
                        let images = files::retain(&[text]);
                        if !images.is_empty() {
                            self.editor.insert_images(&images, None);
                            break;
                        }
                    }
                    self.editor.paste_text(s.text(), None);
                    break;
                }
                ClipboardEntry::Image(image) => {
                    let dir = std::env::temp_dir().join(format!("bay-easel-{}", fresh_id()));
                    if std::fs::create_dir_all(&dir).is_ok() {
                        let path = dir.join("Pasted Image");
                        if std::fs::write(&path, image.bytes()).is_ok() {
                            let images = files::retain(&[path.to_string_lossy().into_owned()]);
                            self.editor.insert_images(&images, None);
                        }
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                    break;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    let paths: Vec<String> = paths
                        .paths()
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect();
                    let images = files::retain(&paths);
                    if !images.is_empty() {
                        self.editor.insert_images(&images, None);
                        break;
                    }
                }
            }
        }
        self.sync(window, cx);
    }

    /// Where a drop lands on the canvas, in its own coordinates.
    fn drop_point(&self, window: &Window) -> Point {
        self.editor.world(self.local(window.mouse_position()))
    }

    /// Images, links or text dropped on the canvas, where they're dropped (performDragOperation).
    fn dropped(&mut self, items: &ExternalItems, window: &mut Window, cx: &mut Context<Self>) {
        let at = Some(self.drop_point(window));
        let paths: Vec<String> = items
            .paths()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let images = files::retain(&paths);
        if !images.is_empty() {
            self.editor.insert_images(&images, at);
        } else if let Some(text) = items.urls().first().map(String::as_str).or(items.text()) {
            let trimmed = text.trim();
            let local = bay_runtime::library::doc::local_path(trimmed)
                .then(|| files::retain(&[trimmed.to_owned()]))
                .filter(|images| !images.is_empty());
            match local {
                Some(images) => self.editor.insert_images(&images, at),
                None => {
                    self.editor.paste_text(text, at);
                }
            }
        }
        self.sync(window, cx);
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into the open text field are the field's (EaselCanvasView.keyDown with an editor up).
        if self.editor.editing().is_some() {
            return;
        }
        let k = &event.keystroke;
        let key = match k.key.as_str() {
            "space" => " ".to_owned(),
            "backspace" => "Backspace".into(),
            "delete" => "Delete".into(),
            "escape" => "Escape".into(),
            "enter" => "Enter".into(),
            "left" => "ArrowLeft".into(),
            "right" => "ArrowRight".into(),
            "up" => "ArrowUp".into(),
            "down" => "ArrowDown".into(),
            other => other.to_owned(),
        };
        if self.editor.key_down(&key, Self::modifiers(k.modifiers)) {
            cx.stop_propagation();
        }
        self.sync(window, cx);
    }

    fn key_up(&mut self, event: &KeyUpEvent, cx: &mut Context<Self>) {
        if event.keystroke.key == "space" {
            self.editor.key_up(" ");
            cx.notify();
        }
    }

    fn scrolled(&mut self, event: &gpui::ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(16.));
        let (dx, dy) = (f64::from(f32::from(delta.x)), f64::from(f32::from(delta.y)));
        if event.modifiers.platform || event.modifiers.alt {
            let at = self.local(event.position);
            self.editor.zoom_by((dy * 0.01).exp(), Some(at));
        } else {
            self.editor.scroll(Point::new(-dx, -dy));
        }
        self.sync(window, cx);
    }

    // MARK: The header's and toolbar's actions

    fn set_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.set_tool(tool);
        window.focus(&self.focus, cx);
        self.sync(window, cx);
    }

    fn set_color(&mut self, c: &'static str, cx: &mut Context<Self>) {
        self.color = c;
        self.editor.ink = c.to_owned();
        cx.notify();
    }

    fn cycle_width(&mut self, cx: &mut Context<Self>) {
        self.width = if self.width == 3. {
            6.
        } else if self.width == 6. {
            10.
        } else {
            3.
        };
        self.editor.stroke_width = self.width;
        cx.notify();
    }

    /// Add Images: files the person picks, kept in the Library and put on the canvas.
    fn add_images(&mut self, paths: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let images = files::retain(paths);
        self.editor.insert_images(&images, None);
        self.sync(window, cx);
    }

    /// Add Link: a web address on the canvas (addLink).
    fn add_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !web_link(url) {
            return show(
                cx,
                &self.window_id,
                Toast::plain("Enter a Web Address")
                    .message("Links must start with https:// or http://."),
            );
        }
        self.editor.add_link(url, url, None);
        self.sync(window, cx);
    }

    /// An export's outcome, in a toast (export.ts exported, EaselPage fail).
    fn exported(&self, done: Result<PathBuf, String>, message: &str, cx: &mut App) {
        let toast = match done {
            Ok(path) => Toast::new("arrow.down.circle", "Exported Easel")
                .message(message)
                .reveal(path.to_string_lossy().into_owned()),
            Err(e) => Toast::new("scribble.variable", "Couldn't Export Easel").message(e),
        };
        show(cx, &self.window_id, toast);
    }

    fn export_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.commit_text();
        self.sync(window, cx);
        let done = files::export_png(&self.editor.document, window);
        self.exported(done, "Saved a PNG to Downloads.", cx);
    }

    fn export_html(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.commit_text();
        self.sync(window, cx);
        let done = files::export_html(&self.editor.document, window);
        self.exported(done, "Saved a self-contained HTML file to Downloads.", cx);
    }

    /// Share PNG…: the picture in the share sheet, under the Easel's name (writeEaselPNG with share).
    fn share_png(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.commit_text();
        self.sync(window, cx);
        match files::share_png(&self.editor.document, window) {
            Ok(path) => {
                let title = self.editor.document.title.clone();
                crate::sharing::sheet::share_file(
                    &path.to_string_lossy(),
                    &title,
                    None,
                    &self.window_id,
                );
            }
            Err(e) => self.exported(Err(e), "", cx),
        }
    }

    fn share_web(&self, _window: &Window, cx: &mut Context<Self>) {
        let (id, generation) = (
            self.editor.document.id.clone(),
            self.editor.document.created_at,
        );
        let (view, handle, window) = (cx.weak_entity(), self.handle, self.window_id.clone());
        crate::prompts::when_confirmed(crate::prompts::ConfirmOptions::new("Share Easel?", "Publish a snapshot anyone with the link can view. Local file paths and live sessions stay on this Mac.", "Publish and Copy Link").within(&window), cx, move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |page, cx| {
                    let current = crate::library::state(cx).and_then(|s| s.data.easels.get(&id));
                    if current.is_none_or(|d| d.created_at != generation) || page.editor.document.id != id { return }
                    let doc = &page.editor.document;
                    let snapshot = files::embedded_png(doc, window).and_then(|png| bay_runtime::easel::export::share_snapshot(doc, &doc.title, png.as_ref()));
                    match snapshot {
                        Ok(snapshot) => crate::sharing::easels::publish(&id, snapshot, &page.window_id, cx),
                        Err(message) => crate::toast::show(cx, &page.window_id, crate::toast::Toast::plain("Couldn't Share Easel").message(message)),
                    }
                });
            });
        });
    }

    /// The Easel actions menu (more): rename, the canvas's colour, the selection's commands, export, delete.
    fn more(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.document() else {
            return;
        };
        let selected = !self.editor.selection.is_empty();
        let colors = BACKGROUNDS
            .iter()
            .map(|(hex, name)| {
                MenuItem::action(format!("bg:{hex}"), *name).checked(doc.background == *hex)
            })
            .collect();
        let items = [
            MenuItem::action("rename", "Rename Easel…"),
            MenuItem::submenu("Canvas Color", colors),
            MenuItem::separator(),
            MenuItem::action("selectAll", "Select All"),
            MenuItem::action("duplicate", "Duplicate Selection").enabled(selected),
            MenuItem::action("front", "Bring to Front").enabled(selected),
            MenuItem::action("back", "Send to Back").enabled(selected),
            MenuItem::action("deleteSelection", "Delete Selection").enabled(selected),
            MenuItem::separator(),
            MenuItem::action("html", "Export as HTML…"),
            MenuItem::action("share", "Share PNG…"),
            MenuItem::action("shareWeb", "Share Easel…"),
            MenuItem::action("stopSharing", "Stop Sharing Easel…"),
            MenuItem::separator(),
            MenuItem::action("delete", "Delete Easel…"),
        ];
        let origin = window.window_handle();
        let this = cx.weak_entity();
        let document = self.editor.document.id.clone();
        let selection = self.editor.selection.clone();
        crate::platform::menus::show(window, items.into(), cx, move |answer, cx| {
            let Ok(Some(choice)) = answer else { return };
            let _ = origin.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    if this.editor.document.id == document && this.editor.selection == selection {
                        this.run_more(&choice, window, cx);
                    }
                });
            });
        });
    }

    fn run_more(&mut self, choice: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.document().map(|d| d.id.clone()) else {
            return;
        };
        match choice {
            "rename" => {
                let title = self.editor.document.title.clone();
                crate::library::rename_easel(&self.shell, &self.window_id, &id, &title, cx);
            }
            "selectAll" => self.editor.select_all(),
            "duplicate" => self.editor.duplicate_selection(),
            "front" => self.editor.reorder(true),
            "back" => self.editor.reorder(false),
            "deleteSelection" => self.editor.delete_selection(),
            "html" => return self.export_html(window, cx),
            "share" => return self.share_png(window, cx),
            "shareWeb" => return self.share_web(window, cx),
            "stopSharing" => {
                let window = self.window_id.clone();
                crate::prompts::when_confirmed(
                    crate::prompts::ConfirmOptions::new(
                        "Stop Sharing Easel?",
                        "Anyone with the link will no longer be able to view it.",
                        "Stop Sharing",
                    )
                    .within(&window),
                    cx,
                    move |cx| crate::sharing::easels::before_delete(&id, &window, cx, |_, _| {}),
                );
                return;
            }
            "delete" => {
                crate::library::remove_easel(&self.shell, &self.window_id, &id, cx);
                return;
            }
            other => {
                if let Some(hex) = other.strip_prefix("bg:") {
                    self.patch(
                        EaselPatch {
                            background: Some(hex.to_owned()),
                            ..Default::default()
                        },
                        cx,
                    );
                }
            }
        }
        self.sync(window, cx);
    }

    /// Make Live / Pause Live Clip on the selected capture (toggleLive).
    fn toggle_live(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.single_selected().cloned() else {
            return;
        };
        if item.source.is_none() {
            return;
        }
        let id = self.editor.document.id.clone();
        let live = !is_live(&item);
        crate::library::change(cx, |d| d.set_item_live(&id, &item.id, live, now_ms()));
    }

    fn single_selected(&self) -> Option<&bay_runtime::library::doc::EaselItem> {
        (self.editor.selection.len() == 1)
            .then(|| self.editor.selection.first())
            .flatten()
            .and_then(|id| self.editor.items().iter().find(|i| i.id == *id))
    }
}

// MARK: Drawing

/// A small icon button (ui/primitives IconButton), with the given corner radius.
fn icon_button(
    id: &'static str,
    icon: &str,
    size: f32,
    boxed: f32,
    radius: f32,
    tip: &'static str,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    crate::pages::icon_button(id, icon, size, boxed, radius, tip, theme)
}

/// An icon button that's off: the disabled ink, no fills, its clicks left to the caller.
fn disabled_icon_button(
    id: &'static str,
    icon: &str,
    size: f32,
    tip: &'static str,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .tooltip(bay_widgets::tooltip(tip))
        .flex_none()
        .size(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .role(gpui::Role::Button)
        .aria_label(tip)
        .child(
            Icon::new(icon)
                .size(size)
                .color(color(&theme.icon_disabled)),
        )
}

fn hairline(theme: &Theme) -> gpui::Rgba {
    color(&theme.panel_border)
}

fn divider(theme: &Theme) -> AnyElement {
    div()
        .w(px(1.))
        .h(px(20.))
        .mx(px(6.))
        .bg(hairline(theme))
        .into_any_element()
}

impl EaselPage {
    fn unavailable(&self, theme: &Theme, private: bool, cx: &mut Context<Self>) -> AnyElement {
        let error = crate::library::state(cx).and_then(|s| s.error.clone());
        let title = if private {
            "Easels live in regular windows"
        } else if error.is_some() {
            "Couldn't Open Easel"
        } else {
            "This Easel is no longer in Library"
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .p(px(28.))
            .bg(color(&theme.panel))
            .child(
                Icon::new("scribble.variable")
                    .size(32.)
                    .color(color(&theme.text_tertiary)),
            )
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child(title),
            )
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(e)),
                )
            })
            .when(!private, |d| {
                d.child(
                    button("easel-open-library", "Open Library", false, theme).on_click(
                        cx.listener(|this, _, _, cx| {
                            crate::library::open_library(
                                &this.shell,
                                Some(&this.window_id),
                                Some("easels"),
                                cx,
                            );
                        }),
                    ),
                )
            })
            .into_any_element()
    }

    fn header(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .min_h(px(58.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b(px(0.5))
            .border_color(hairline(theme))
            .child(
                icon_button(
                    "easel-library",
                    "books.vertical",
                    17.,
                    30.,
                    8.,
                    "Library",
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    crate::library::open_library(
                        &this.shell,
                        Some(&this.window_id),
                        Some("easels"),
                        cx,
                    );
                })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(60.))
                    .p(px(4.))
                    .text_size(px(19.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_primary))
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(color(&theme.text_tertiary))
                    .child("Saved on this Mac"),
            )
            .child(
                button("easel-export-png", "Export PNG", false, theme)
                    .on_click(cx.listener(|this, _, window, cx| this.export_png(window, cx))),
            )
            .child(
                icon_button(
                    "easel-more",
                    "ellipsis",
                    16.,
                    30.,
                    8.,
                    "Easel actions",
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| this.more(window, cx))),
            )
            .into_any_element()
    }

    fn toolbar(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let tools = TOOLS.iter().map(|&(tool, icon, tip)| {
            crate::pages::icon_button(
                SharedString::from(format!("easel-tool-{}", tool.kind())),
                icon,
                15.,
                30.,
                7.,
                tip,
                theme,
            )
            .when(self.editor.tool == tool, |d| {
                d.bg(color(&theme.toolbar_hover))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.set_tool(tool, window, cx)))
            .into_any_element()
        });
        let swatches = COLORS.iter().map(|c| {
            let c = *c;
            let chosen = self.color == c;
            div()
                .id(SharedString::from(format!("easel-color-{c}")))
                .tooltip(bay_widgets::tooltip(c))
                .size(px(22.))
                .rounded(px(11.))
                .p(px(3.))
                .border(px(if chosen { 1.5 } else { 0.5 }))
                .border_color(if chosen {
                    color(&theme.accent)
                } else {
                    hairline(theme)
                })
                .role(gpui::Role::Button)
                .aria_label(SharedString::from(format!("Use {c}")))
                .child(div().size_full().rounded(px(8.)).bg(color(c)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_color(c, cx)))
                .into_any_element()
        });
        let undo = self.editor.can_undo();
        let redo = self.editor.can_redo();
        div()
            .min_h(px(46.))
            .flex_none()
            .flex()
            .flex_wrap()
            // React Native's wrapped lines keep to the top (alignContent flex-start).
            .content_start()
            .items_center()
            .px(px(12.))
            .gap(px(3.))
            .border_b(px(0.5))
            .border_color(hairline(theme))
            .children(tools)
            .child(divider(theme))
            .child(
                icon_button(
                    "easel-add-images",
                    "photo",
                    15.,
                    30.,
                    7.,
                    "Add Images",
                    theme,
                )
                .on_click(cx.listener(|_, _, window, cx| {
                    let parent = crate::platform::services::ServiceParent::from_window(window);
                    let (easel, handle) = (cx.weak_entity(), window.window_handle());
                    crate::platform::answer(
                        cx,
                        |done| crate::platform::files::choose_files(parent, done),
                        move |picked, cx| {
                            let _ = handle.update(cx, |_, window, cx| {
                                easel.update(cx, |easel, cx| easel.add_images(&picked, window, cx))
                            });
                        },
                    );
                })),
            )
            .child(
                icon_button("easel-add-link", "link", 15., 30., 7., "Add Link", theme).on_click(
                    cx.listener(|this, _, window, cx| {
                        let options = crate::prompts::PromptOptions::new("Add Link", "Add")
                            .message("Paste the address of a webpage.")
                            .placeholder("https://")
                            .within(&this.window_id);
                        let (easel, handle) = (cx.weak_entity(), window.window_handle());
                        crate::prompts::prompt(options, cx, move |url, cx| {
                            if url.is_empty() {
                                return;
                            }
                            let _ = handle.update(cx, |_, window, cx| {
                                easel.update(cx, |easel, cx| easel.add_link(&url, window, cx))
                            });
                        });
                    }),
                ),
            )
            .child(divider(theme))
            .children(swatches)
            .child({
                let tip = SharedString::from(format!("Line Width: {}", self.width));
                div()
                    .id("easel-line-width")
                    .tooltip(bay_widgets::tooltip(tip.clone()))
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.))
                    .hover(|d| d.bg(color(&theme.toolbar_hover)))
                    .active(|d| d.bg(color(&theme.toolbar_pressed)))
                    .role(gpui::Role::Button)
                    .aria_label(tip)
                    .child(
                        Icon::new(if self.width == 3. {
                            "line.3.horizontal"
                        } else {
                            "line.3.horizontal.decrease"
                        })
                        .size(14.)
                        .color(color(&theme.icon)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_width(cx)))
            })
            .child(div().flex_1())
            .child(if undo {
                icon_button(
                    "easel-undo",
                    "arrow.uturn.backward",
                    14.,
                    30.,
                    7.,
                    crate::tokens::hint("Undo (⌘Z)", "Undo (Ctrl+Z)"),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.editor.undo();
                    this.sync(window, cx);
                }))
            } else {
                disabled_icon_button(
                    "easel-undo",
                    "arrow.uturn.backward",
                    14.,
                    crate::tokens::hint("Undo (⌘Z)", "Undo (Ctrl+Z)"),
                    theme,
                )
            })
            .child(if redo {
                icon_button(
                    "easel-redo",
                    "arrow.uturn.forward",
                    14.,
                    30.,
                    7.,
                    crate::tokens::hint("Redo (⇧⌘Z)", "Redo (Ctrl+Shift+Z)"),
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.editor.redo();
                    this.sync(window, cx);
                }))
            } else {
                disabled_icon_button(
                    "easel-redo",
                    "arrow.uturn.forward",
                    14.,
                    crate::tokens::hint("Redo (⇧⌘Z)", "Redo (Ctrl+Shift+Z)"),
                    theme,
                )
            })
            .into_any_element()
    }

    /// The zoom controls at the canvas's bottom-left.
    fn zoom_controls(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let zoom = format!("{}%", (self.editor.zoom * 100.).round());
        div()
            .absolute()
            .bottom(px(14.))
            .left(px(14.))
            .flex()
            .items_center()
            .p(px(3.))
            .gap(px(3.))
            .rounded(px(10.))
            .bg(color(&theme.panel))
            .border(px(0.5))
            .border_color(hairline(theme))
            .child(
                icon_button("easel-zoom-out", "minus", 12., 28., 6., "Zoom Out", theme).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.editor.zoom_by(1. / 1.2, None);
                        this.sync(window, cx);
                    }),
                ),
            )
            .child(
                div()
                    .min_w(px(36.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(zoom)),
            )
            .child(
                icon_button("easel-zoom-in", "plus", 12., 28., 6., "Zoom In", theme).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.editor.zoom_by(1.2, None);
                        this.sync(window, cx);
                    }),
                ),
            )
            .child(
                icon_button(
                    "easel-fit",
                    "arrow.up.left.and.arrow.down.right",
                    12.,
                    28.,
                    6.,
                    "Fit Canvas",
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.editor.fit();
                    this.sync(window, cx);
                })),
            )
            .into_any_element()
    }

    /// Open Source and Make Live for a selected capture, at the canvas's bottom-right.
    fn source_bar(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let item = self.single_selected()?;
        let source = item.source.as_ref()?;
        let url = source.url.clone();
        let clip = source.clip.is_some();
        let live = is_live(item);
        Some(
            div()
                .absolute()
                .bottom(px(14.))
                .right(px(14.))
                .flex()
                .gap(px(6.))
                .p(px(5.))
                .rounded(px(10.))
                .bg(color(&theme.panel))
                .border(px(0.5))
                .border_color(hairline(theme))
                .child(
                    button("easel-open-source", "Open Source", false, theme)
                        .on_click(cx.listener(move |this, _, _, cx| this.open_link(&url, cx))),
                )
                .when(clip, |d| {
                    d.child(
                        button(
                            "easel-live",
                            if live { "Pause Live Clip" } else { "Make Live" },
                            false,
                            theme,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_live(cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// The text field over the item being edited (beginEditing).
    fn item_field(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, _) = self.editor.editing()?;
        let item = self.editor.items().iter().find(|i| i.id == id)?;
        let r = item_rect(item);
        let at = self.editor.screen(Point::new(r.x, r.y));
        let zoom = self.editor.zoom;
        let size = (item.font_size.map_or(24., |f| f.0) * zoom).max(10.) as f32;
        let ink = item
            .color
            .clone()
            .unwrap_or_else(|| self.editor.ink.clone());
        self.field.update(cx, |field, cx| {
            field.style(color(&theme.placeholder).into(), size, cx);
            field.set_ink(color(&ink).into(), color(&theme.selection).into(), cx);
        });
        Some(
            div()
                .absolute()
                .left(px(at.x as f32))
                .top(px(at.y as f32))
                .w(px((r.width * zoom).max(100.) as f32))
                .min_h(px((r.height * zoom).max(32.) as f32))
                .px(px(4.))
                // The canvas's own colour, so the ink reads as it will once it's set.
                .bg(
                    bay_theme::parse_color(&self.editor.document.background).map_or_else(
                        || gpui::white().into(),
                        |_| color(&self.editor.document.background),
                    ),
                )
                .border(px(1.))
                .border_color(hairline(theme))
                .text_color(color(&ink))
                // A press in the field is the field's, not the canvas's.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    match event.keystroke.key.as_str() {
                        "enter" => this.editor.commit_text(),
                        "escape" => this.editor.cancel_editor(),
                        _ => return,
                    }
                    cx.stop_propagation();
                    window.focus(&this.focus, cx);
                    this.sync(window, cx);
                }))
                .child(self.field.clone())
                .into_any_element(),
        )
    }

    fn canvas_area(
        &mut self,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let live = self
            .live
            .render(&self.editor, &self.shell, &self.window_id, window, cx);
        let me = cx.entity();
        let painted = cx.entity();
        let bounds = self.bounds.clone();
        let empty = self.editor.items().is_empty() && self.editor.draft.is_none();
        let cursor = match self.editor.cursor() {
            "grab" => CursorStyle::OpenHand,
            "grabbing" => CursorStyle::ClosedHand,
            "text" => CursorStyle::IBeam,
            "crosshair" => CursorStyle::Crosshair,
            _ => CursorStyle::Arrow,
        };
        let dark = theme.dark;
        // The empty canvas's words in greys that read on its colour.
        let light = bay_theme::parse_color(&self.editor.document.background)
            .map_or(!dark, |c| 0.299 * c.r + 0.587 * c.g + 0.114 * c.b > 0.5);
        let (muted, faint) = if light {
            ("#6E6E73", "#AEAEB2")
        } else {
            ("#FFFFFF99", "#FFFFFF59")
        };
        let snapshot = paint::Snapshot::of(&self.editor);
        let surface = canvas(
            move |b, _, cx| {
                bounds.set(b);
                me.update(cx, |page, cx| {
                    let size = (
                        f64::from(f32::from(b.size.width)),
                        f64::from(f32::from(b.size.height)),
                    );
                    if page.editor.size != size {
                        page.editor.size = size;
                        cx.notify();
                    }
                });
            },
            move |b, _, window, cx| {
                paint::paint(&snapshot, b, dark, window, cx);
                // A drag goes on past the canvas's edge, and ends wherever the button comes up.
                let moving = painted.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        moving.update(cx, |page, cx| page.moved(e, cx));
                    }
                });
                let up = painted.clone();
                window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        up.update(cx, |page, cx| page.released(window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_full();
        div()
            .id("easel-canvas")
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .track_focus(&self.focus)
            .key_context(CONTEXT)
            .cursor(cursor)
            .role(gpui::Role::Group)
            .aria_label("Easel canvas")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| this.pressed(e, 0, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, e: &MouseDownEvent, window, cx| this.pressed(e, 1, window, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.context_menu(e, window, cx)
                }),
            )
            .on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, window, cx| {
                this.scrolled(e, window, cx)
            }))
            .on_pinch(cx.listener(|this, e: &gpui::PinchEvent, window, cx| {
                let at = this.local(e.position);
                this.editor
                    .zoom_by(f64::from(1. + e.delta).max(0.1), Some(at));
                this.sync(window, cx);
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let paths: Vec<String> = paths
                    .paths()
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
                let images = files::retain(&paths);
                let at = Some(this.drop_point(window));
                this.editor.insert_images(&images, at);
                this.sync(window, cx);
            }))
            .on_drop(cx.listener(|this, items: &ExternalItems, window, cx| {
                this.dropped(items, window, cx)
            }))
            .on_key_down(cx.listener(Self::key_down))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, _, cx| this.key_up(e, cx)))
            .on_action(cx.listener(|this, _: &Undo, window, cx| {
                this.editor.undo();
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Redo, window, cx| {
                this.editor.redo();
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| {
                this.editor.select_all();
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Copy, window, cx| {
                this.run_canvas_menu("copy", window, cx)
            }))
            .on_action(cx.listener(|this, _: &Cut, window, cx| {
                this.run_canvas_menu("cut", window, cx)
            }))
            .on_action(cx.listener(|this, _: &Paste, window, cx| {
                this.run_canvas_menu("paste", window, cx)
            }))
            .on_action(cx.listener(|this, _: &Duplicate, window, cx| {
                this.editor.duplicate_selection();
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.editor.zoom_by(1.2, None);
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.editor.zoom_by(1. / 1.2, None);
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Fit, window, cx| {
                this.editor.fit();
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Front, window, cx| {
                this.editor.reorder(true);
                this.sync(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Back, window, cx| {
                this.editor.reorder(false);
                this.sync(window, cx);
            }))
            .child(surface)
            .children(live)
            .when(empty, |d| {
                d.child(
                    div()
                        .absolute()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .pb(px(80.))
                        .child(
                            Icon::new("scribble.variable")
                                .size(40.)
                                .color(color(faint)),
                        )
                        .child(
                            div()
                                .text_size(px(21.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(color(muted))
                                .child("A place for your ideas"),
                        )
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(color(faint))
                                .child("Drop images or links, add text, or draw. Capture any page to add it here."),
                        ),
                )
            })
            .children(self.item_field(theme, cx))
            .child(self.zoom_controls(theme, cx))
            .children(self.source_bar(theme, cx))
            .into_any_element()
    }
}

impl Render for EaselPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        self.title.update(cx, |field, cx| {
            field.style(color(&theme.placeholder).into(), 19., cx);
            field.set_metrics(23., 0., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        self.focused = if self.field.read(cx).focus_handle(cx).is_focused(window) {
            "field"
        } else if self.focus.is_focused(window) {
            "canvas"
        } else {
            ""
        };
        let private = self.private(cx);
        let error = crate::library::state(cx).is_some_and(|s| s.error.is_some());
        let shown = self
            .easel_id(cx)
            .is_some_and(|id| id == self.editor.document.id)
            && crate::library::state(cx)
                .is_some_and(|s| s.data.easels.contains_key(&self.editor.document.id));
        if private || error || !shown {
            return self.unavailable(&theme, private, cx);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .line_height(gpui::relative(1.2))
            .bg(color(&theme.panel))
            .child(self.header(&theme, cx))
            .child(self.toolbar(&theme, cx))
            .child(self.canvas_area(&theme, window, cx))
            .into_any_element()
    }
}

/// New Easel (newEasel): an empty Easel in the window's space, opened in its pinned tab.
pub fn new_easel_in(b: &mut bay_state::Browser, window_id: &str, cx: &mut App) {
    if !bay_runtime::library::lists::public_window(b, window_id) {
        return;
    }
    let Some(space) = b.windows.get(window_id).map(|w| w.space_id.clone()) else {
        return;
    };
    let (id, at) = (b.new_id("easel"), b.now());
    let title = "Untitled Easel";
    let made = crate::library::change(cx, |d| {
        d.create_easel(id.clone(), &space, title, at);
        true
    });
    if made {
        bay_runtime::library::actions::open_easel_tab(b, window_id, &id, title);
    }
}

/// The dev harness's Easel commands (`{"app": "easel", …}`), for what a person does through menus and dialogs the
/// harness can't answer: `"do"` is "state" (the default), "tool", "menu" (the Easel actions menu's id), "canvasMenu",
/// "addLink" (`url`), "addImages" (`paths`), "paste" (`text`), "type" (`text` into the open field), "exportPng",
/// "exportHtml", "sharePng", "drop" (`paths`, `urls`, `text`, at the pointer); `tab` picks the page (else the first open one). Commands run once the harness's update is over.
pub fn dev(command: &serde_json::Value, cx: &mut App) -> serde_json::Value {
    let tab = command
        .get("tab")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let page = OPEN.with(|o| {
        let open = o.borrow();
        match &tab {
            Some(t) => open.get(t).and_then(WeakEntity::upgrade),
            None => open.values().find_map(WeakEntity::upgrade),
        }
    });
    let Some(page) = page else {
        return serde_json::json!({ "error": "no Easel page is open" });
    };
    let mut state = describe(&page.read(cx).editor);
    state["focused"] = page.read(cx).focused.into();
    let action = command
        .get("do")
        .and_then(|v| v.as_str())
        .unwrap_or("state");
    if action != "state" {
        let command = command.clone();
        let handle = page.read(cx).handle;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                page.update(cx, |p, cx| run_dev(p, &command, window, cx))
            });
        });
    }
    state
}

fn run_dev(
    page: &mut EaselPage,
    command: &serde_json::Value,
    window: &mut Window,
    cx: &mut Context<EaselPage>,
) {
    let text = |k: &str| {
        command
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned()
    };
    match command
        .get("do")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
    {
        "tool" => {
            if let Some(tool) = Tool::from_id(&text("tool")) {
                page.set_tool(tool, window, cx);
            }
        }
        "color" => {
            if let Some(c) = COLORS
                .iter()
                .find(|c| c.eq_ignore_ascii_case(&text("color")))
            {
                page.set_color(c, cx);
            }
        }
        "width" => page.cycle_width(cx),
        "menu" => page.run_more(&text("id"), window, cx),
        "canvasMenu" => page.run_canvas_menu(&text("id"), window, cx),
        "addLink" => page.add_link(&text("url"), window, cx),
        "addImages" => {
            let paths: Vec<String> = command
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|p| {
                    p.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            page.add_images(&paths, window, cx);
        }
        "paste" => {
            page.editor.paste_text(&text("text"), None);
            page.sync(window, cx);
        }
        "type" => {
            let typed = text("text");
            page.field.update(cx, |f, cx| f.set_text(typed.clone(), cx));
            page.editor.editor_text = Some(typed);
        }
        "live" => page.toggle_live(cx),
        "exportPng" => page.export_png(window, cx),
        "exportHtml" => page.export_html(window, cx),
        "sharePng" => page.share_png(window, cx),
        "drop" => {
            let list = |k: &str| -> Vec<String> {
                command
                    .get(k)
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let items = ExternalItems {
                paths: list("paths").into_iter().map(PathBuf::from).collect(),
                urls: list("urls"),
                text: command
                    .get("text")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned),
            };
            page.dropped(&items, window, cx);
        }
        _ => {}
    }
}

fn describe(editor: &EaselEditor) -> serde_json::Value {
    serde_json::json!({
        "id": editor.document.id,
        "title": editor.document.title,
        "background": editor.document.background,
        "items": editor.items(),
        "selection": editor.selection_sorted(),
        "tool": editor.tool.kind(),
        "zoom": editor.zoom,
        "viewport": { "x": editor.viewport.x, "y": editor.viewport.y },
        "canUndo": editor.can_undo(),
        "canRedo": editor.can_redo(),
        "editing": editor.editing().map(|(id, key)| serde_json::json!({ "id": id, "url": key == EditKey::Url })),
        "size": [editor.size.0, editor.size.1],
        "dragging": editor.dragging(),
    })
}

#[cfg(test)]
mod key_tests {
    use super::*;

    fn has<A: gpui::Action>(macos: bool, key: &'static str) -> bool {
        let stroke = gpui::Keystroke::parse(key).unwrap();
        key_bindings(macos).iter().any(|binding| {
            binding.action().as_any().is::<A>()
                && binding.match_keystrokes(std::slice::from_ref(&stroke)) == Some(false)
        })
    }

    #[test]
    fn desktop_easel_uses_control_and_ctrl_y_redo() {
        assert!(has::<Undo>(false, "ctrl-z"));
        assert!(has::<Redo>(false, "ctrl-shift-z"));
        assert!(has::<Redo>(false, "ctrl-y"));
        assert!(has::<SelectAll>(false, "ctrl-a"));
        assert!(has::<Copy>(false, "ctrl-c"));
        assert!(has::<Cut>(false, "ctrl-x"));
        assert!(has::<Paste>(false, "ctrl-v"));
        assert!(has::<Duplicate>(false, "ctrl-d"));
        assert!(has::<ZoomIn>(false, "ctrl-="));
        assert!(has::<ZoomIn>(false, "ctrl-+"));
        assert!(has::<ZoomOut>(false, "ctrl--"));
        assert!(has::<Fit>(false, "ctrl-0"));
        assert!(has::<Front>(false, "ctrl-]"));
        assert!(has::<Back>(false, "ctrl-["));
        assert!(!has::<Undo>(false, "cmd-z"));
    }

    #[test]
    fn macos_easel_keeps_command_bindings() {
        assert!(has::<Undo>(true, "cmd-z"));
        assert!(has::<Redo>(true, "cmd-shift-z"));
        assert!(!has::<Redo>(true, "ctrl-y"));
        assert!(has::<Copy>(true, "cmd-c"));
    }
}
