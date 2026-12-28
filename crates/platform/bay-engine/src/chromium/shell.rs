//! Window handles, page leases and events for the Chromium GPUI host.
use super::{defer, ffi, host, services};
pub use crate::host::{
    FileAction, LoginItem, WindowEvent, WindowEventKind, WindowFrame, WindowSize,
};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::c_void,
    ptr,
    rc::{Rc, Weak},
};

type WindowSink = Rc<dyn Fn(WindowEvent)>;
type PageSink = Rc<dyn Fn(u64, &str, &str)>;
thread_local! {
    static WINDOW_SINK: RefCell<Option<WindowSink>> = const { RefCell::new(None) };
    static PAGE_SINK: RefCell<Option<PageSink>> = const { RefCell::new(None) };
    static PAGES: RefCell<HashMap<String, Weak<PageInner>>> = RefCell::new(HashMap::new());
}

/// Input copied from borrowed ABI strings before a callback returns.
#[derive(Clone)]
pub struct KeyEvent {
    pub kind: u32,
    pub modifiers: u32,
    pub is_repeat: bool,
    pub key: String,
    pub key_char: String,
}
/// A native IME edit copied out of the ABI's borrowed strings.
#[derive(Clone)]
pub struct ImeEdit {
    pub focus_token: u64,
    pub serial: u64,
    pub action: ImeAction,
}

#[derive(Clone)]
pub enum ImeAction {
    Select(std::ops::Range<usize>),
    Replace {
        range: Option<std::ops::Range<usize>>,
        text: String,
    },
    Mark {
        range: Option<std::ops::Range<usize>>,
        text: String,
        selection: Option<std::ops::Range<usize>>,
    },
    Unmark,
    Command(String),
}

impl ImeEdit {
    pub fn targets(&self, token: u64) -> bool {
        token != 0 && self.focus_token == token
    }
}

/// A native OS file drag/drop event copied out of the ABI's borrowed strings.
#[derive(Clone, Debug)]
pub struct FileDrop {
    pub kind: u32,
    pub x: f32,
    pub y: f32,
    pub paths: Vec<std::path::PathBuf>,
}
/// A listener must enqueue entity access; synchronous hit testing uses immutable state only.
pub trait WindowListener {
    fn state(&self, state: ffi::WindowState);
    fn close_requested(&self) {}
    fn frame(&self);
    fn frame_ready(&self);
    fn hit_test(&self, x: f32, y: f32) -> Option<u64>;
    fn focused(&self, id: u64);
    fn pointer(&self, event: ffi::PointerEvent);
    fn page_pointer(&self, event: ffi::PointerEvent, generation: u64);
    fn file_drop(&self, _event: FileDrop) {}
    fn a11y_action(&self, _node_id: u64, _action_json: String) {}
    fn wheel(&self, event: ffi::WheelEvent);
    fn key(&self, event: KeyEvent, reply: Option<u64>);
    fn dispatch_key(&self, event: KeyEvent, token: u64);
    fn composition(&self, text: String, selection: Option<std::ops::Range<usize>>);
    fn commit(&self, text: String);
    fn detached(&self);
    fn ime_edit(&self, edit: ImeEdit);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum AuxiliaryWindowKind {
    Settings = 1,
    Import = 2,
}

struct WindowInner {
    id: String,
    auxiliary: bool,
    native: Cell<*mut ffi::Window>,
    release: unsafe extern "C" fn(*mut c_void, *mut ffi::Window),
    host_context: *mut c_void,
    state: Cell<ffi::WindowState>,
    listener: RefCell<Option<Weak<dyn WindowListener>>>,
    pending_mounts: Cell<usize>,
    detached: Cell<bool>,
}
impl Drop for WindowInner {
    fn drop(&mut self) {
        let native = self.native.get();
        if !native.is_null() {
            unsafe { (self.release)(self.host_context, native) };
        }
    }
}
#[derive(Clone)]
pub struct ChromeWindow(Rc<WindowInner>);
impl ChromeWindow {
    pub fn make(id: &str, profile: &str, incognito: bool, small: bool) -> Option<Self> {
        Self::make_adopting(id, profile, incognito, small, "", "")
    }
    /// Reuses an existing private page's exact browser context for its new frame.
    pub fn make_adopting(
        id: &str,
        profile: &str,
        incognito: bool,
        small: bool,
        handoff_key: &str,
        adopt_id: &str,
    ) -> Option<Self> {
        let params = ffi::WindowParams {
            struct_size: size_of::<ffi::WindowParams>() as u32,
            id: ffi::Str::new(id),
            profile: ffi::Str::new(profile),
            incognito: incognito.into(),
            small: small.into(),
            has_frame: 0,
            frame: unsafe { std::mem::zeroed() },
            title: ffi::Str::new("Bay"),
            handoff_key: ffi::Str::new(handoff_key),
            adopt_id: ffi::Str::new(adopt_id),
            kind: 0,
            min_width: 0.,
            min_height: 0.,
        };
        Self::create(&params)
    }
    pub fn make_auxiliary(
        id: &str,
        kind: AuxiliaryWindowKind,
        title: &str,
        size: [f64; 2],
        minimum: [f64; 2],
    ) -> Option<Self> {
        Self::create(&ffi::WindowParams {
            struct_size: size_of::<ffi::WindowParams>() as u32,
            id: ffi::Str::new(id),
            profile: ffi::Str::new(""),
            incognito: 0,
            small: 0,
            has_frame: 1,
            frame: ffi::WindowFrame {
                x: 0.,
                y: 0.,
                width: size[0],
                height: size[1],
                has_origin: 0,
            },
            title: ffi::Str::new(title),
            handoff_key: ffi::Str::new(""),
            adopt_id: ffi::Str::new(""),
            kind: kind as u32,
            min_width: minimum[0],
            min_height: minimum[1],
        })
    }
    fn create(params: &ffi::WindowParams) -> Option<Self> {
        let h = host()?;
        let inner = Rc::new(WindowInner {
            id: unsafe { params.id.to_string() },
            auxiliary: params.kind != 0,
            native: Cell::new(ptr::null_mut()),
            release: h.window_release.unwrap(),
            host_context: h.host,
            state: Cell::new(unsafe { std::mem::zeroed() }),
            listener: RefCell::new(None),
            pending_mounts: Cell::new(0),
            detached: Cell::new(false),
        });
        let context = Rc::into_raw(inner.clone()).cast_mut().cast();
        let delegate = ffi::WindowDelegate {
            abi_version: ffi::ABI_VERSION,
            struct_size: size_of::<ffi::WindowDelegate>() as u32,
            context,
            state: Some(state),
            frame: Some(frame),
            frame_ready: Some(frame_ready),
            hit_test,
            page_focused: focused,
            pointer: Some(pointer),
            wheel: Some(wheel),
            key: Some(key),
            key_before_page: Some(pre_key),
            ime_composition: Some(composition),
            ime_commit: Some(commit),
            detached: Some(detached),
            ime_edit: Some(ime_edit),
            key_dispatch: Some(key_dispatch),
            page_pointer: Some(page_pointer),
            file_drop: Some(file_drop),
            a11y_action: Some(a11y_action),
        };
        let native = unsafe { h.window_create.unwrap()(h.host, params, &delegate) };
        if native.is_null() {
            if !inner.detached.get() {
                unsafe { drop(Rc::from_raw(context.cast::<WindowInner>())) };
            }
            return None;
        }
        inner.native.set(native);
        let window = Self(inner);
        if let Some(state) = window.read_state() {
            window.0.state.set(state);
        }
        Some(window)
    }
    pub fn is_auxiliary(&self) -> bool {
        self.0.auxiliary
    }
    pub fn native(&self) -> *mut ffi::Window {
        self.0.native.get()
    }
    pub fn id(&self) -> &str {
        &self.0.id
    }
    pub fn set_listener(&self, listener: Rc<dyn WindowListener>) {
        *self.0.listener.borrow_mut() = Some(Rc::downgrade(&listener));
    }
    pub fn pending_mounts(&self) -> usize {
        self.0.pending_mounts.get()
    }
    pub fn read_state(&self) -> Option<ffi::WindowState> {
        let h = host()?;
        let mut value = self.0.state.get();
        value.struct_size = size_of::<ffi::WindowState>() as u32;
        (unsafe { h.window_get_state.unwrap()(h.host, self.native(), &mut value) } != 0)
            .then_some(value)
    }
    pub fn state(&self) -> ffi::WindowState {
        self.read_state().unwrap_or_else(|| self.0.state.get())
    }
    pub fn is_live(&self) -> bool {
        !self.0.detached.get()
    }
    pub fn place(&self, frame: Option<WindowFrame>, small: Option<Option<WindowSize>>) {
        let frame = frame.map(|[x, y, width, height]| ffi::WindowFrame {
            x,
            y,
            width,
            height,
            has_origin: 1,
        });
        let [width, height] = small.flatten().unwrap_or_default();
        if let Some(h) = host() {
            unsafe {
                h.window_place.unwrap()(
                    h.host,
                    self.native(),
                    frame.as_ref().map_or(ptr::null(), |f| f),
                    width,
                    height,
                )
            };
        }
    }
    pub fn show(&self, focus: bool) {
        if let Some(h) = host() {
            unsafe {
                h.window_show.unwrap()(
                    h.host,
                    self.native(),
                    ffi::SHOW_AFTER_FIRST_FRAME | if focus { ffi::SHOW_FOCUS } else { 0 },
                )
            };
        }
    }
    pub fn frame(&self) -> WindowFrame {
        let f = self.state().frame;
        [f.x, f.y, f.width, f.height]
    }
    pub fn set_alpha(&self, alpha: f64) {
        if let Some(h) = host() {
            unsafe { h.window_set_opacity.unwrap()(h.host, self.native(), alpha as f32) };
        }
    }
    pub fn focus(&self) {
        self.command(ffi::COMMAND_ACTIVATE);
    }
    pub fn set_title(&self, title: &str) {
        if let Some(h) = host() {
            unsafe { h.window_set_title.unwrap()(h.host, self.native(), ffi::Str::new(title)) };
        }
    }
    pub fn command(&self, command: u32) -> bool {
        host().is_some_and(
            |h| unsafe { h.window_command.unwrap()(h.host, self.native(), command) } != 0,
        )
    }
    pub fn is_fullscreen(&self) -> bool {
        self.state().flags & ffi::WINDOW_FULLSCREEN != 0
    }
    pub fn toggle_fullscreen(&self) {
        self.command(ffi::COMMAND_TOGGLE_FULLSCREEN);
    }
    pub fn is_on_top(&self) -> bool {
        self.state().flags & ffi::WINDOW_ON_TOP != 0
    }
    pub fn toggle_on_top(&self) -> bool {
        self.command(ffi::COMMAND_TOGGLE_ON_TOP);
        self.is_on_top()
    }
    pub fn close(self) {
        if let Some(h) = host() {
            unsafe { h.window_close.unwrap()(h.host, self.native()) };
        }
    }
    pub fn request_frame(&self) {
        if let Some(h) = host() {
            unsafe { h.window_request_frame.unwrap()(h.host, self.native()) };
        }
    }
    pub fn reply_key(&self, token: u64, handled: bool) {
        if let Some(h) = host() {
            unsafe { h.reply_key.unwrap()(h.host, self.native(), token, handled.into()) };
        }
    }
    pub fn set_a11y_tree(&self, tree_json: &str) {
        if let Some(h) = host()
            && let Some(set_tree) = h.window_set_a11y_tree
        {
            unsafe { set_tree(h.host, self.native(), ffi::Str::new(tree_json)) };
        }
    }
    /// The pointer's shape over GPUI content (`ffi::CURSOR_*`).
    pub fn set_cursor(&self, cursor: u32) {
        if let Some(h) = host()
            && let Some(set_cursor) = h.window_set_cursor
        {
            unsafe { set_cursor(h.host, self.native(), cursor) };
        }
    }
    /// Reports an unexpected renderer/composition detach so the app can recover this window.
    pub fn emit_renderer_lost(&self) {
        if self.0.auxiliary {
            return;
        }
        let id = self.0.id.clone();
        let frame = self.frame();
        defer(move || {
            if let Some(sink) = WINDOW_SINK.with_borrow(Clone::clone) {
                sink(WindowEvent {
                    window_id: id,
                    kind: WindowEventKind::RendererLost,
                    frame,
                });
            }
        });
    }
    pub fn set_profile(&self, _profile: &str, _neighbours: &[String]) {
        // Each page mount loads and retains its exact Chrome profile through WindowRegistry.
    }
    pub fn set_lights_center(&self, _center: Option<(f64, f64)>) { /* Caption placement belongs to the native frame. */
    }
    pub fn set_lights_mode(&self, _mode: LightsMode, _color: [f32; 4], _opacity: f32) { /* Native Windows/Linux decorations stay host-owned. */
    }
    pub fn grow_picture(&self, _from: WindowFrame, _png: &[u8]) -> bool {
        false
    }
    pub fn simulate_mouse(&self, _steps: &str) {
        eprintln!("bay: native mouse simulation is unavailable in the Chromium host");
    }
    pub fn simulate_keys(&self, _steps: &str) {
        eprintln!("bay: native key simulation is unavailable in the Chromium host");
    }
    pub fn simulate_swipe(&self, _x: f64, _y: f64, _steps: &str) {
        eprintln!("bay: native swipe simulation is unavailable in the Chromium host");
    }
}

unsafe fn window(context: *mut c_void) -> Rc<WindowInner> {
    let ptr = context.cast::<WindowInner>();
    unsafe {
        Rc::increment_strong_count(ptr);
        Rc::from_raw(ptr)
    }
}
fn listener(window: &WindowInner) -> Option<Rc<dyn WindowListener>> {
    window.listener.borrow().as_ref().and_then(Weak::upgrade)
}
unsafe extern "C" fn state(context: *mut c_void, events: u32, value: *const ffi::WindowState) {
    let Some(value) = (unsafe { event_prefix(value) }) else {
        return;
    };
    let window = unsafe { window(context) };
    window.state.set(value);
    if let Some(l) = listener(&window) {
        l.state(value);
    }
    if window.auxiliary {
        if events & ffi::WINDOW_EVENT_CLOSE_REQUEST != 0
            && let Some(listener) = listener(&window)
        {
            listener.close_requested();
        }
        return;
    }
    const FORWARDED_EVENTS: u32 = ffi::WINDOW_EVENT_FOCUS
        | ffi::WINDOW_EVENT_FRAME
        | ffi::WINDOW_EVENT_CLOSE_REQUEST
        | ffi::WINDOW_EVENT_CLOSED
        | ffi::WINDOW_EVENT_FULLSCREEN_ENTERED
        | ffi::WINDOW_EVENT_FULLSCREEN_EXITED;
    if events & FORWARDED_EVENTS == 0 {
        return;
    }
    let id = window.id.clone();
    defer(move || {
        for (flag, kind) in [
            (ffi::WINDOW_EVENT_FOCUS, WindowEventKind::Focus),
            (ffi::WINDOW_EVENT_FRAME, WindowEventKind::Frame),
            (
                ffi::WINDOW_EVENT_CLOSE_REQUEST,
                WindowEventKind::CloseRequest,
            ),
            (ffi::WINDOW_EVENT_CLOSED, WindowEventKind::Close),
            (
                ffi::WINDOW_EVENT_FULLSCREEN_ENTERED,
                WindowEventKind::FullscreenEntered,
            ),
            (
                ffi::WINDOW_EVENT_FULLSCREEN_EXITED,
                WindowEventKind::FullscreenExited,
            ),
        ] {
            if events & flag != 0
                && let Some(sink) = WINDOW_SINK.with_borrow(Clone::clone)
            {
                let f = value.frame;
                sink(WindowEvent {
                    window_id: id.clone(),
                    kind,
                    frame: [f.x, f.y, f.width, f.height],
                });
            }
        }
    });
}
unsafe extern "C" fn frame(c: *mut c_void) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.frame();
    }
}
unsafe extern "C" fn frame_ready(c: *mut c_void) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.frame_ready();
    }
}
unsafe extern "C" fn hit_test(c: *mut c_void, x: f32, y: f32, out: *mut u64) -> i32 {
    if let Some(id) = listener(unsafe { window(c) }.as_ref()).and_then(|l| l.hit_test(x, y)) {
        unsafe { *out = id };
        1
    } else {
        0
    }
}
unsafe extern "C" fn focused(c: *mut c_void, id: u64) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.focused(id);
    }
}
// The host guarantees a readable size word and the advertised number of bytes
// for the callback. T must be a repr(C) event beginning with struct_size.
unsafe fn event_prefix<T: Copy>(event: *const T) -> Option<T> {
    if event.is_null()
        || (unsafe { event.cast::<u32>().read_unaligned() } as usize) < size_of::<T>()
    {
        return None;
    }
    Some(unsafe { event.read_unaligned() })
}

unsafe fn pointer_value(event: *const ffi::PointerEvent) -> Option<ffi::PointerEvent> {
    let event = unsafe { event_prefix(event) }?;
    matches!(
        event.kind,
        ffi::POINTER_DOWN | ffi::POINTER_UP | ffi::POINTER_MOVE | ffi::POINTER_EXIT
    )
    .then_some(event)
}

unsafe extern "C" fn page_pointer(c: *mut c_void, e: *const ffi::PointerEvent, generation: u64) {
    let Some(e) = (unsafe { pointer_value(e) }) else {
        return;
    };
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.page_pointer(e, generation);
    }
}
unsafe extern "C" fn file_drop(c: *mut c_void, e: *const ffi::FileDropEvent) {
    let Some(e) = (unsafe { event_prefix(e) }) else {
        return;
    };
    if !matches!(
        e.kind,
        ffi::FILE_DROP_ENTERED
            | ffi::FILE_DROP_PENDING
            | ffi::FILE_DROP_SUBMIT
            | ffi::FILE_DROP_EXITED
    ) || (e.path_count != 0 && e.paths.is_null())
        || e.path_count > isize::MAX as usize / size_of::<ffi::Str>()
    {
        return;
    }
    let paths = if e.path_count == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(e.paths, e.path_count) }
            .iter()
            .map(|path| std::path::PathBuf::from(unsafe { path.to_string() }))
            .collect()
    };
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.file_drop(FileDrop {
            kind: e.kind,
            x: e.x,
            y: e.y,
            paths,
        });
    }
}
unsafe extern "C" fn a11y_action(c: *mut c_void, node_id: u64, action_json: ffi::Str) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.a11y_action(node_id, unsafe { action_json.to_string() });
    }
}
unsafe extern "C" fn pointer(c: *mut c_void, e: *const ffi::PointerEvent) {
    let Some(e) = (unsafe { pointer_value(e) }) else {
        return;
    };
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.pointer(e);
    }
}
unsafe extern "C" fn wheel(c: *mut c_void, e: *const ffi::WheelEvent) {
    let Some(e) = (unsafe { event_prefix(e) }) else {
        return;
    };
    if !matches!(e.unit, ffi::WHEEL_LINES | ffi::WHEEL_PIXELS)
        || !matches!(
            e.phase,
            ffi::PHASE_NONE | ffi::PHASE_STARTED | ffi::PHASE_MOVED | ffi::PHASE_ENDED
        )
    {
        return;
    }
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.wheel(e);
    }
}
unsafe fn key_value(e: *const ffi::KeyEvent) -> Option<KeyEvent> {
    let e = unsafe { event_prefix(e) }?;
    if !matches!(e.kind, ffi::KEY_DOWN | ffi::KEY_UP | ffi::KEY_MODIFIERS) {
        return None;
    }
    Some(KeyEvent {
        kind: e.kind,
        modifiers: e.modifiers,
        is_repeat: e.is_repeat != 0,
        key: unsafe { e.key.to_string() },
        key_char: unsafe { e.key_char.to_string() },
    })
}
unsafe extern "C" fn key(c: *mut c_void, e: *const ffi::KeyEvent) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref())
        && let Some(event) = unsafe { key_value(e) }
    {
        l.key(event, None);
    }
}
unsafe extern "C" fn key_dispatch(c: *mut c_void, e: *const ffi::KeyEvent, token: u64) {
    let window = unsafe { window(c) };
    if let Some(listener) = listener(&window)
        && let Some(event) = unsafe { key_value(e) }
    {
        listener.dispatch_key(event, token);
    } else {
        ChromeWindow(window).reply_key(token, false);
    }
}
unsafe extern "C" fn pre_key(c: *mut c_void, e: *const ffi::KeyEvent, token: u64) {
    let w = unsafe { window(c) };
    if let Some(l) = listener(&w)
        && let Some(event) = unsafe { key_value(e) }
    {
        l.key(event, Some(token));
    } else {
        ChromeWindow(w).reply_key(token, false);
    }
}
unsafe extern "C" fn composition(c: *mut c_void, text: ffi::Str, start: i32, end: i32) {
    let Some(selection) = ime_range(start, end) else {
        return;
    };
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.composition(unsafe { text.to_string() }, selection);
    }
}
unsafe extern "C" fn commit(c: *mut c_void, text: ffi::Str) {
    if let Some(l) = listener(unsafe { window(c) }.as_ref()) {
        l.commit(unsafe { text.to_string() });
    }
}
// Outer None rejects malformed input. Only the exact sentinel means absent.
fn ime_range(start: i32, end: i32) -> Option<Option<std::ops::Range<usize>>> {
    match (start, end) {
        (-1, -1) => Some(None),
        _ if start >= 0 && end >= start => Some(Some(start as usize..end as usize)),
        _ => None,
    }
}

unsafe fn ime_value(edit: *const ffi::ImeEdit) -> Option<ImeEdit> {
    let edit = unsafe { event_prefix(edit) }?;
    let range = ime_range(edit.range_start, edit.range_end)?;
    let selection = ime_range(edit.selection_start, edit.selection_end)?;
    let action = match edit.kind {
        ffi::IME_SELECT => ImeAction::Select(range?),
        ffi::IME_REPLACE => ImeAction::Replace {
            range,
            text: unsafe { edit.text.to_string() },
        },
        ffi::IME_MARK => {
            let text = unsafe { edit.text.to_string() };
            if selection
                .as_ref()
                .is_some_and(|r| r.end > text.encode_utf16().count())
            {
                return None;
            }
            ImeAction::Mark {
                range,
                text,
                selection,
            }
        }
        ffi::IME_UNMARK => ImeAction::Unmark,
        ffi::IME_COMMAND => ImeAction::Command(unsafe { edit.text.to_string() }),
        _ => return None,
    };
    Some(ImeEdit {
        focus_token: edit.focus_token,
        serial: edit.serial,
        action,
    })
}

unsafe extern "C" fn ime_edit(c: *mut c_void, edit: *const ffi::ImeEdit) {
    if let Some(edit) = unsafe { ime_value(edit) }
        && let Some(listener) = listener(unsafe { window(c) }.as_ref())
    {
        listener.ime_edit(edit);
    }
}
unsafe extern "C" fn detached(c: *mut c_void) {
    let w = unsafe { Rc::from_raw(c.cast::<WindowInner>()) };
    w.detached.set(true);
    if let Some(l) = w.listener.borrow_mut().take().and_then(|l| l.upgrade()) {
        l.detached();
    }
    // Keep the referenced opaque handle until WindowInner drops. It remains valid after detach.
}
pub fn on_window_event(sink: impl Fn(WindowEvent) + 'static) {
    WINDOW_SINK.with_borrow_mut(|s| *s = Some(Rc::new(sink)));
}
pub fn on_page_event(sink: impl Fn(u64, &str, &str) + 'static) {
    PAGE_SINK.with_borrow_mut(|s| *s = Some(Rc::new(sink)));
}
pub fn emit_page(key: String, event: String, json: String) {
    let event = match event.as_str() {
        "onNavigationChange" => "navigation".to_owned(),
        "onFindResult" => "find".to_owned(),
        "onPageFocus" => "focus".to_owned(),
        _ => event
            .strip_prefix("on")
            .map(|name| {
                let mut chars = name.chars();
                chars
                    .next()
                    .map(|first| first.to_lowercase().collect::<String>() + chars.as_str())
                    .unwrap_or_default()
            })
            .unwrap_or(event),
    };
    let page = PAGES.with_borrow(|p| p.get(&key).cloned());
    defer(move || {
        if let Some(page) = page.and_then(|page| page.upgrade()) {
            match event.as_str() {
                "discarded" => page.discarded.set(true),
                "ready" => {
                    // This host cannot produce WebKit's zero tab sentinel.
                    let Ok(payload) = serde_json::from_str(&json) else {
                        return;
                    };
                    let Some((_, Some(_))) = bay_engine_api::ready_ids(&payload) else {
                        return;
                    };
                    page.discarded.set(false);
                }
                _ => {}
            }
            if let Some(sink) = PAGE_SINK.with_borrow(Clone::clone) {
                sink(page.token, &event, &json);
            }
        }
    });
}

struct PageInner {
    token: u64,
    discarded: Cell<bool>,
    recover_mount: Cell<bool>,
    epoch: Cell<u64>,
    key: String,
    props: RefCell<Value>,
    mount: RefCell<Option<(ChromeWindow, u64, u64)>>,
    queued: RefCell<Vec<(String, Value, PageReply)>>,
}
impl PageInner {
    /// Mounts from the page's address from now on; whether it was to adopt a page.
    fn forget_adoption(&self) -> bool {
        self.props
            .borrow_mut()
            .as_object_mut()
            .is_some_and(|props| props.remove("adoptId").is_some())
    }
}
type PageReply = Box<dyn FnOnce(Result<Value, String>)>;
#[derive(Clone)]
pub struct PageView(Rc<PageInner>);
impl PageView {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        token: u64,
        webkit: bool,
        profile: &str,
        url: Option<&str>,
        adopt_id: Option<&str>,
        transfer_key: &str,
        peek_links: bool,
    ) -> Option<Self> {
        if webkit {
            return None;
        }
        let mut props =
            json!({"profile":profile,"transferKey":transfer_key,"peekLinks":peek_links});
        if let Some(url) = url {
            props["url"] = json!(url);
        }
        if let Some(id) = adopt_id {
            props["adoptId"] = json!(id);
        }
        let page = Rc::new(PageInner {
            token,
            discarded: Cell::new(false),
            recover_mount: Cell::new(false),
            epoch: Cell::new(0),
            key: transfer_key.into(),
            props: RefCell::new(props),
            mount: RefCell::new(None),
            queued: RefCell::new(Vec::new()),
        });
        PAGES.with_borrow_mut(|p| p.insert(transfer_key.into(), Rc::downgrade(&page)));
        Some(Self(page))
    }
    pub fn recover_failed_mount(&self, recover: bool) {
        self.0.recover_mount.set(recover);
    }
    /// Registers the attachment before painting. Reservations defer until the asynchronous mount finishes.
    pub fn attach(
        &self,
        window: &ChromeWindow,
        view: u64,
        ready: impl FnOnce(Result<(), String>) + 'static,
    ) {
        let Some(h) = host() else {
            ready(Err("host stopped".into()));
            return;
        };
        self.detach();
        let epoch = self.0.epoch.get();
        window.0.pending_mounts.set(window.pending_mounts() + 1);
        struct Pending {
            page: Weak<PageInner>,
            window: ChromeWindow,
            view: u64,
            epoch: u64,
            ready: Box<dyn FnOnce(Result<(), String>)>,
        }
        unsafe extern "C" fn mounted(c: *mut c_void, lease: u64, reused: i32, error: ffi::Str) {
            let p = unsafe { Box::from_raw(c.cast::<Pending>()) };
            let error = unsafe { error.to_string() };
            p.window
                .0
                .pending_mounts
                .set(p.window.pending_mounts().saturating_sub(1));
            let Some(h) = host() else {
                (p.ready)(Err("host stopped".into()));
                return;
            };
            if lease == 0 {
                if let Some(page) = p.page.upgrade() {
                    if page.recover_mount.get() {
                        emit_page(page.key.clone(), "onMountFailed".into(), "{}".into());
                    } else if page.epoch.get() == p.epoch && page.forget_adoption() {
                        // The page to adopt is gone (a tab back from a closed window): load its address instead.
                        eprintln!("bay: reloading a page that couldn't be adopted: {error}");
                        emit_page(page.key.clone(), "onAdoptionLost".into(), "{}".into());
                        PageView(page).attach(&p.window, p.view, p.ready);
                        return;
                    }
                }
                (p.ready)(Err(error));
                return;
            }
            let Some(page) = p.page.upgrade() else {
                unsafe { h.page_unmount.unwrap()(h.host, p.window.native(), lease) };
                (p.ready)(Ok(()));
                return;
            };
            if page.epoch.get() != p.epoch {
                unsafe { h.page_unmount.unwrap()(h.host, p.window.native(), lease) };
                (p.ready)(Ok(()));
                return;
            }
            if unsafe { h.page_attach.unwrap()(h.host, p.window.native(), p.view, lease) } == 0 {
                if page.recover_mount.get() {
                    if reused != 0 {
                        prepare_transfer(&page.key);
                    }
                    emit_page(page.key.clone(), "onMountFailed".into(), "{}".into());
                }
                unsafe { h.page_unmount.unwrap()(h.host, p.window.native(), lease) };
                (p.ready)(Err("page attachment rejected".into()));
                return;
            }
            *page.mount.borrow_mut() = Some((p.window, p.view, lease));
            if page.recover_mount.get() {
                emit_page(page.key.clone(), "onMountReady".into(), "{}".into());
            }
            let queued = std::mem::take(&mut *page.queued.borrow_mut());
            for (name, args, reply) in queued {
                PageView(page.clone()).call(&name, &args, reply);
            }
            (p.ready)(Ok(()));
        }
        let props = self.0.props.borrow().to_string();
        let pending = Box::new(Pending {
            page: Rc::downgrade(&self.0),
            window: window.clone(),
            view,
            epoch,
            ready: Box::new(ready),
        });
        unsafe {
            h.page_mount.unwrap()(
                h.host,
                window.native(),
                ffi::Str::new(&props),
                mounted,
                Box::into_raw(pending).cast(),
            )
        };
    }
    pub fn detach(&self) {
        self.0.epoch.set(self.0.epoch.get().wrapping_add(1));
        if let Some((window, view, lease)) = self.0.mount.borrow_mut().take()
            && let Some(host) = host()
        {
            unsafe {
                host.page_detach.unwrap()(host.host, window.native(), view);
                host.page_unmount.unwrap()(host.host, window.native(), lease);
            }
        }
    }
    /// Activates this page's tab in its owning Chrome browser window.
    pub fn activate(&self) -> bool {
        let mount = self
            .0
            .mount
            .borrow()
            .as_ref()
            .map(|(w, _, lease)| (w.clone(), *lease));
        let Some((w, lease)) = mount else {
            return false;
        };
        let Some(h) = host() else {
            return false;
        };
        unsafe { h.page_activate.unwrap()(h.host, w.native(), lease) != 0 }
    }
    /// The device scale factor of the window hosting this page, or 1.0 until attached.
    pub fn backing_scale(&self) -> f64 {
        self.0
            .mount
            .borrow()
            .as_ref()
            .map(|(w, _, _)| f64::from(w.state().scale_factor))
            .filter(|scale| scale.is_finite() && *scale > 0.)
            .unwrap_or(1.)
    }
    pub fn call(
        &self,
        command: &str,
        params: &Value,
        done: impl FnOnce(Result<Value, String>) + 'static,
    ) {
        let mount = self
            .0
            .mount
            .borrow()
            .as_ref()
            .map(|(w, _, lease)| (w.clone(), *lease));
        let Some((w, lease)) = mount else {
            self.0
                .queued
                .borrow_mut()
                .push((command.into(), params.clone(), Box::new(done)));
            return;
        };
        let Some(h) = host() else {
            done(Err("host stopped".into()));
            return;
        };
        let done: PageReply = Box::new(move |value| defer(move || done(value)));
        let params = params.to_string();
        unsafe {
            h.page_command.unwrap()(
                h.host,
                w.native(),
                lease,
                ffi::Str::new(command),
                ffi::Str::new(&params),
                services::replied,
                Box::into_raw(Box::new(done)).cast(),
            )
        };
    }
    fn send(&self, name: &str, args: Value) {
        self.call(name, &args, report);
    }
    pub fn set_swipe(&self, _back: bool, _forward: bool, _vertical: bool) {}
    pub fn set_visible(&self, visible: bool) {
        self.0.props.borrow_mut()["visible"] = json!(visible);
    }
    pub fn set_warm(&self, _warm: bool) {}
    pub fn set_peek_links(&self, peek: bool) {
        self.0.props.borrow_mut()["peekLinks"] = json!(peek);
        self.send("setPeekLinks", json!([peek]));
    }
    pub fn set_muted(&self, muted: bool) {
        self.send("setMuted", json!([muted]));
    }
    pub fn load(&self, url: &str, user_initiated: bool) {
        self.send("loadURL", json!([url, user_initiated]));
    }
    pub fn command(&self, name: &str) {
        self.send(name, json!([]));
    }
    pub fn zoom(&self, direction: i32) {
        self.send("zoomStep", json!([direction]));
    }
    pub fn find(&self, text: &str, forward: bool, find_next: bool) {
        self.send("find", json!([text, forward, find_next]));
    }
    pub fn stop_finding(&self, clear: bool) {
        self.send("stopFinding", json!([clear]));
    }
    pub fn go_to_offset(&self, offset: i32) {
        self.send("goToOffset", json!([offset]));
    }
    pub fn run_page_command(&self, name: &str) {
        self.send("runPageCommand", json!([name]));
    }
    pub fn dev_tools(&self, panel: Option<&str>) {
        self.send("showDevTools", json!([panel]));
    }
    pub fn set_zoom(&self, factor: f64) {
        self.send("setZoom", json!([factor]));
    }
    pub fn resolve_unresponsive(&self, terminate: bool) {
        self.send("resolveUnresponsive", json!([terminate]));
    }
    pub fn set_frozen(&self, frozen: bool) {
        self.send("setFrozen", json!([frozen]));
    }
    pub fn discard(&self, unload: bool) {
        self.send("discard", json!([unload]));
    }
    pub fn is_discarded(&self) -> bool {
        self.0.discarded.get()
    }
    fn answer(&self, name: &str, args: Value, done: impl FnOnce(Option<String>) + 'static) {
        self.call(name, &args, move |v| {
            done(v.ok().map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_owned()
                } else {
                    v.to_string()
                }
            }))
        });
    }
    pub fn evaluate(&self, code: &str, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("evaluate", json!([code]), done);
    }
    pub fn capture_picture(&self, scale: f64, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("capturePicture", json!([scale]), done);
    }
    pub fn security_info(&self, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("getSecurityInfo", json!([]), done);
    }
    pub fn clear_site_data(&self, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("clearSiteData", json!([]), done);
    }
    pub fn clear_site_data_and_cache(&self, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("clearSiteDataAndCache", json!([]), done);
    }
    pub fn history(&self, done: impl FnOnce(Option<String>) + 'static) {
        self.answer("navigationEntries", json!([]), done);
    }
}
impl Drop for PageInner {
    fn drop(&mut self) {
        if let Some((w, view, lease)) = self.mount.get_mut().take()
            && let Some(h) = host()
        {
            unsafe {
                h.page_detach.unwrap()(h.host, w.native(), view);
                h.page_unmount.unwrap()(h.host, w.native(), lease);
            }
        }
        for (_, _, reply) in self.queued.get_mut().drain(..) {
            reply(Err("page closed before mounting".into()));
        }
        PAGES.with_borrow_mut(|p| {
            if p.get(&self.key).is_some_and(|p| p.strong_count() == 0) {
                p.remove(&self.key);
            }
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightsMode {
    Shown,
    Hover,
    Hidden,
}
fn report(result: Result<Value, String>) {
    if let Err(error) = result {
        eprintln!("bay host: {error}");
    }
}
pub fn prepare_transfer(key: &str) {
    services::call("BayCEF", "prepareTransfer", &json!([key]), report);
}
pub fn release_offer(adopt_id: &str) {
    if let Some(h) = host() {
        unsafe { h.page_release_offer.unwrap()(h.host, ffi::Str::new(adopt_id)) };
    }
}
pub fn release_transfer(key: &str) {
    services::call("BayCEF", "releaseTransfer", &json!([key]), report);
}
pub(crate) fn clear() {
    WINDOW_SINK.with_borrow_mut(|s| *s = None);
    PAGE_SINK.with_borrow_mut(|s| *s = None);
    PAGES.with_borrow_mut(HashMap::clear);
}

fn ask(module: &str, method: &str, args: Value) -> Option<Value> {
    match services::ask(module, method, &args) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("bay {module}.{method}: {e}");
            None
        }
    }
}
pub fn confirm(
    title: &str,
    message: &str,
    confirm: &str,
    suppression: Option<&str>,
) -> (bool, bool) {
    let v = ask(
        "BayShell",
        "confirm",
        json!([{ "title":title,"message":message,"confirm":confirm,"suppression":suppression}]),
    )
    .unwrap_or_default();
    (
        v.as_bool()
            .unwrap_or_else(|| v["confirmed"].as_bool().unwrap_or(false)),
        v["suppressed"].as_bool().unwrap_or(false),
    )
}
pub fn confirm_destructive(title: &str, message: &str, confirm_text: &str) -> bool {
    confirm(title, message, confirm_text, None).0
}
pub fn prompt(title: &str, message: &str, placeholder: &str, confirm: &str) -> Option<String> {
    ask(
        "BayShell",
        "prompt",
        json!([{ "title":title,"message":message,"placeholder":placeholder,"confirm":confirm}]),
    )?
    .as_str()
    .map(str::to_owned)
}
pub fn about_panel() {
    services::call("BayApp", "showAbout", &json!([]), report);
}
/// Native key presses are a macOS development probe.
pub fn simulated_keys() -> String {
    "null".to_owned()
}

/// The Mac main menu's keys are a macOS development probe.
pub fn menu_keys() -> String {
    "null".to_owned()
}

pub fn info_string(key: &str) -> Option<String> {
    ask("BayApp", "infoString", json!([key]))?
        .as_str()
        .map(str::to_owned)
}
pub fn engine_info() -> Option<Value> {
    ask("BayCEF", "engineInfo", json!([]))
}
pub fn components(done: impl FnOnce(Option<Value>) + 'static) {
    services::call("BayCEF", "components", &json!([]), move |v| done(v.ok()));
}
pub fn content_blocker(command: &str, args: Value, done: impl FnOnce(Value) + 'static) {
    services::call(
        "BayCEF",
        "contentBlocker",
        &json!([command, args]),
        move |v| done(v.unwrap_or_else(|e| json!({"error":e}))),
    );
}
pub fn export_passwords(profile: &str, done: impl FnOnce(Value) + 'static) {
    services::call("BayCEF", "exportPasswords", &json!([profile]), move |v| {
        done(v.unwrap_or_else(|e| json!({"status":"writeFailed","error":e})))
    });
}
pub fn is_default_browser() -> bool {
    ask("BaySystem", "isDefaultBrowser", json!([]))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}
pub fn set_default_browser(done: impl FnOnce(bool) + 'static) {
    services::call("BaySystem", "setAsDefaultBrowser", &json!([]), move |v| {
        done(v.ok().and_then(|v| v.as_bool()).unwrap_or(false))
    });
}
pub fn login_item() -> LoginItem {
    match ask("BaySystem", "launchAtLoginStatus", json!([]))
        .as_ref()
        .and_then(Value::as_str)
    {
        Some("on") => LoginItem::On,
        Some("needsApproval") => LoginItem::NeedsApproval,
        Some("notFound") => LoginItem::NotFound,
        _ => LoginItem::Off,
    }
}
pub fn set_login_item(enabled: bool) -> bool {
    ask("BaySystem", "setLaunchAtLogin", json!([enabled]))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}
pub fn choose_folder() -> Option<String> {
    ask("BaySystem", "chooseFolder", json!([]))?
        .as_str()
        .map(str::to_owned)
}
pub fn choose_files() -> Vec<String> {
    ask("BayShell", "pickFiles", json!([]))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
pub fn file_action(action: FileAction, path: &str) -> bool {
    let method = match action {
        FileAction::Exists => "fileExists",
        FileAction::Open => "openFile",
        FileAction::Reveal => "revealFile",
        FileAction::Trash => "moveToTrash",
        FileAction::Copy => "copyFile",
    };
    ask("BaySystem", method, json!([path]))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}
pub fn file_icon(_path: &str, _size: f64) -> Option<Vec<u8>> {
    None
}
pub fn fetch(url: &str, done: impl FnOnce(Option<String>) + 'static) {
    services::call(
        "BayPlugins",
        "fetch",
        &json!([url, "GET", {}, null]),
        move |v| done(v.ok().and_then(|v| v["body"].as_str().map(str::to_owned))),
    );
}
pub fn request(json: &str, done: impl FnOnce(Option<String>) + 'static) {
    let args: Value = serde_json::from_str(json).unwrap_or_default();
    services::call("BayApp", "request", &json!([args]), move |v| {
        done(v.ok().map(|v| v.to_string()))
    });
}
#[derive(Clone, Copy)]
pub struct RequestToken(u64);
pub fn request_cancellable(
    json: &str,
    done: impl FnOnce(Option<String>) + 'static,
) -> RequestToken {
    request(json, done);
    RequestToken(0)
}
pub fn cancel_request(token: RequestToken) {
    services::call("BayApp", "cancelRequest", &json!([token.0]), report);
}
pub fn clear_browsing_data(
    profile: &str,
    types: &[&str],
    since: Option<f64>,
    done: impl FnOnce(bool) + 'static,
) {
    services::call(
        "BayCEF",
        "clearBrowsingData",
        &json!([profile, types, since]),
        move |v| done(v.is_ok()),
    );
}
pub fn haptic(pattern: &str) {
    services::call("BaySwipe", "haptic", &json!([pattern]), report);
}
pub fn set_appearance(mode: &str) {
    services::call("BayShell", "setAppearance", &json!([mode]), report);
}
pub fn allow_blocked_page(host: &str, remember: bool, done: impl FnOnce(Option<String>) + 'static) {
    services::call(
        "BayCEF",
        "contentBlocker",
        &json!(["setPageAllowed",{"host":host,"allowed":true,"remember":remember}]),
        move |v| done(v.err()),
    );
}

#[cfg(test)]
mod input_tests {
    use super::*;

    #[test]
    fn checks_prefix_before_reading_payload() {
        let short = 4u32;
        assert!(unsafe { event_prefix::<ffi::KeyEvent>(ptr::null()) }.is_none());
        assert!(unsafe { key_value((&raw const short).cast()) }.is_none());
        let event = ffi::KeyEvent {
            struct_size: size_of::<ffi::KeyEvent>() as u32 + 8,
            kind: ffi::KEY_DOWN,
            modifiers: 0,
            is_repeat: 0,
            key: ffi::Str::new("a"),
            key_char: ffi::Str::new("a"),
        };
        assert_eq!(unsafe { key_value(&event) }.unwrap().key, "a");
        assert!(unsafe { key_value(&ffi::KeyEvent { kind: 99, ..event }) }.is_none());
    }

    #[test]
    fn ime_ranges_and_focus_are_checked() {
        let mut event = ffi::ImeEdit {
            struct_size: size_of::<ffi::ImeEdit>() as u32,
            kind: ffi::IME_MARK,
            focus_token: 7,
            serial: 3,
            range_start: -1,
            range_end: -1,
            selection_start: 0,
            selection_end: 2,
            text: ffi::Str::new("🚀"),
        };
        let decode = |event: &ffi::ImeEdit| unsafe { ime_value(event) };
        let edit = decode(&event).unwrap();
        assert!(edit.targets(7));
        assert!(!edit.targets(8));
        assert!(!edit.targets(0));
        assert!(matches!(
            edit.action,
            ImeAction::Mark {
                range: None,
                selection: Some(_),
                ..
            }
        ));
        event.selection_end = 3;
        assert!(decode(&event).is_none());
        event.selection_start = -1;
        assert!(decode(&event).is_none());
        event.selection_end = -1;
        event.kind = ffi::IME_SELECT;
        assert!(decode(&event).is_none());
        event.kind = ffi::IME_REPLACE;
        assert!(decode(&event).is_some());
        for (start, end) in [(3, 2), (-1, 2), (-2, -2)] {
            event.range_start = start;
            event.range_end = end;
            assert!(decode(&event).is_none());
        }
        event.range_start = 0;
        event.range_end = 1;
        event.kind = 99;
        assert!(decode(&event).is_none());
    }
}
