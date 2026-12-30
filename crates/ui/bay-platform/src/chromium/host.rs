//! GPUI's supplied window backend over Chromium's typed host contract.
use bay_engine::chromium::{self as engine, ffi, shell};
use gpui::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

type EditHandler = Rc<dyn Fn(AnyWindowHandle, FocusId, String)>;

thread_local! {
    static WINDOWS: RefCell<HashMap<AnyWindowHandle, Weak<Adapter>>> = RefCell::new(HashMap::new());
    static EDIT_HANDLER: RefCell<Option<EditHandler>> = const { RefCell::new(None) };
}

pub fn set_edit_handler(handler: impl Fn(AnyWindowHandle, FocusId, String) + 'static) {
    EDIT_HANDLER.with_borrow_mut(|slot| *slot = Some(Rc::new(handler)));
}

#[derive(Default)]
struct InputSnapshot {
    focus: Option<FocusId>,
    token: u64,
    serial: u64,
    start: u32,
    text: Option<String>,
    selection: Option<std::ops::Range<usize>>,
    marked: Option<std::ops::Range<usize>>,
}
pub(super) struct Adapter {
    weak: Weak<Adapter>,
    snapshot: RefCell<InputSnapshot>,
    refreshing: Cell<bool>,
    applied_edit: Cell<u64>,
    pub chrome: shell::ChromeWindow,
    handle: RefCell<Option<HostedWindowHandle>>,
    views: RefCell<HashMap<NativeViewId, u64>>,
    next_view: Cell<u64>,
    pages: RefCell<HashMap<NativeViewId, shell::PageView>>,
    text_input: Cell<ffi::TextInput>,
    a11y_active: Cell<bool>,
    detached: Cell<bool>,
    close_pending: Cell<bool>,
    registration: Cell<Option<AnyWindowHandle>>,
}
impl Adapter {
    pub fn new(chrome: &shell::ChromeWindow) -> Rc<Self> {
        Rc::new_cyclic(|weak| Self {
            weak: weak.clone(),
            snapshot: RefCell::default(),
            refreshing: Cell::new(false),
            applied_edit: Cell::new(0),
            chrome: chrome.clone(),
            handle: RefCell::new(None),
            views: RefCell::new(HashMap::new()),
            next_view: Cell::new(0),
            pages: RefCell::new(HashMap::new()),
            text_input: Cell::new(ffi::TextInput::default()),
            a11y_active: Cell::new(false),
            detached: Cell::new(false),
            close_pending: Cell::new(false),
            registration: Cell::new(None),
        })
    }
    pub fn backend(self: &Rc<Self>) -> gpui::Result<Box<dyn PlatformWindow>> {
        let renderer = match crate::hosted::WgpuHostedRenderer::new() {
            Ok(renderer) => renderer,
            Err(error) => {
                self.chrome.clone().close();
                return Err(error);
            }
        };
        self.backend_with_renderer(Box::new(renderer))
    }
    pub fn backend_with_renderer(
        self: &Rc<Self>,
        renderer: Box<dyn HostedRenderer>,
    ) -> gpui::Result<Box<dyn PlatformWindow>> {
        let initial_state = self.chrome.state();
        let (window, handle) =
            HostedWindow::new(self.clone(), renderer, hosted_state(initial_state))?;
        if initial_state.flags & ffi::WINDOW_A11Y_ACTIVE != 0 {
            self.a11y_active.set(true);
            handle.activate_a11y();
        }
        *self.handle.borrow_mut() = Some(handle);
        self.chrome.set_listener(self.clone());
        Ok(Box::new(window))
    }
    fn handle(&self) -> Option<HostedWindowHandle> {
        self.handle.borrow().clone()
    }
    fn native_id(&self, id: NativeViewId) -> Option<u64> {
        self.views.borrow().get(&id).copied()
    }
    fn view_id(&self, native: u64) -> Option<NativeViewId> {
        self.views
            .borrow()
            .iter()
            .find_map(|(view, id)| (*id == native).then_some(*view))
    }
    fn input(&self, input: PlatformInput) {
        if let Some(handle) = self.handle() {
            handle.dispatch_input(input, |result| {
                if let Err(error) = result {
                    eprintln!("bay hosted input: {error}");
                }
            });
        }
    }
    fn configure_text(&self) {
        if let Some(h) = engine::host() {
            let snapshot = self.snapshot.borrow();
            let mut input = self.text_input.get();
            input.focus_token = snapshot.token;
            input.edit_serial = snapshot.serial;
            input.text_start = snapshot.start;
            if let Some(selection) = &snapshot.selection {
                input.selection_start = selection.start.min(i32::MAX as usize) as i32;
                input.selection_end = selection.end.min(i32::MAX as usize) as i32;
            } else {
                input.r#type = ffi::TEXT_INPUT_NONE;
            }
            if let Some(marked) = &snapshot.marked {
                input.composition_start = marked.start.min(i32::MAX as usize) as i32;
                input.composition_end = marked.end.min(i32::MAX as usize) as i32;
            }
            if input.r#type != ffi::TEXT_INPUT_NONE {
                input.has_text = snapshot.text.is_some().into();
                input.surrounding_text =
                    ffi::Str::new(snapshot.text.as_deref().unwrap_or_default());
                if snapshot.text.is_none() {
                    input.r#type = ffi::TEXT_INPUT_PASSWORD;
                }
            }
            unsafe { h.window_set_text_input.unwrap()(h.host, self.chrome.native(), &input) };
        }
    }
    fn refresh_text(&self) {
        if self.refreshing.replace(true) {
            return;
        }
        let Some(handle) = self.handle() else {
            self.refreshing.set(false);
            return;
        };
        let weak = self.weak.clone();
        let reply = weak.clone();
        handle.with_input_handler(
            move |handler| {
                if !handler.query_accepts_focused_text_input() {
                    return InputSnapshot::default();
                }
                let focus = handler.focus_id();
                let selection = handler.selected_text_range(true).map(|s| s.range);
                let marked = handler.marked_text_range();
                let mut actual = None;
                let text = selection.as_ref().and_then(|selection| {
                    let start = selection.start.saturating_sub(4096);
                    let end = selection
                        .end
                        .saturating_add(4096)
                        .min(start.saturating_add(16384));
                    handler.text_for_range(start..end, &mut actual)
                });
                let serial = weak
                    .upgrade()
                    .map_or(0, |adapter| adapter.applied_edit.get());
                InputSnapshot {
                    focus,
                    token: 0,
                    serial,
                    start: actual.map_or(0, |r| r.start.min(u32::MAX as usize) as u32),
                    text,
                    selection,
                    marked,
                }
            },
            move |result| {
                let Some(adapter) = reply.upgrade() else {
                    return;
                };
                adapter.refreshing.set(false);
                if let Ok(mut snapshot) = result {
                    let previous = adapter.snapshot.borrow();
                    snapshot.token = if previous.token == 0 || previous.focus != snapshot.focus {
                        previous.token.wrapping_add(1).max(1)
                    } else {
                        previous.token
                    };
                    drop(previous);
                    *adapter.snapshot.borrow_mut() = snapshot;
                    adapter.configure_text();
                } else {
                    let token = adapter.snapshot.borrow().token.wrapping_add(1).max(1);
                    *adapter.snapshot.borrow_mut() = InputSnapshot {
                        token,
                        ..Default::default()
                    };
                    adapter.configure_text();
                }
            },
        );
    }
}

struct Reservation {
    window: shell::ChromeWindow,
    params: HostedFrameParams,
    token: Option<u64>,
    views: HashMap<NativeViewId, u64>,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        if let Some(token) = self.token.take()
            && let Some(h) = engine::host()
        {
            unsafe { h.frame_cancel.unwrap()(h.host, self.window.native(), token) };
        }
    }
}
fn rect(bounds: Bounds<ScaledPixels>) -> ffi::Rect {
    ffi::Rect {
        x: bounds.origin.x.0,
        y: bounds.origin.y.0,
        width: bounds.size.width.0,
        height: bounds.size.height.0,
    }
}
impl HostedFrameReservation for Reservation {
    fn submit(
        mut self: Box<Self>,
        image: &HostedFrame,
        views: &[PaintNativeView],
    ) -> gpui::Result<()> {
        let h = engine::host().ok_or_else(|| anyhow::anyhow!("host stopped"))?;
        let placements = views
            .iter()
            .map(|v| {
                Ok(ffi::Placement {
                    id: *self
                        .views
                        .get(&v.id)
                        .ok_or_else(|| anyhow::anyhow!("unregistered native view"))?,
                    order: v.order as u64,
                    bounds: rect(v.bounds),
                    content_mask: rect(v.content_mask.bounds),
                    layout_width: v.layout_size.width.0,
                    layout_height: v.layout_size.height.0,
                    scale: v.scale,
                    axis_scale_x: v.axis_scale.x,
                    axis_scale_y: v.axis_scale.y,
                    opacity: v.opacity,
                    corner_radii: [
                        v.corner_radii.top_left.0,
                        v.corner_radii.top_right.0,
                        v.corner_radii.bottom_right.0,
                        v.corner_radii.bottom_left.0,
                    ],
                })
            })
            .collect::<gpui::Result<Vec<_>>>()?;
        let frame = ffi::Frame {
            abi_version: 1,
            generation: self.params.generation,
            pixel_width: image.pixel_width,
            pixel_height: image.pixel_height,
            stride_bytes: image.stride_bytes,
            scale_factor: self.params.scale_factor,
            rgba: image.rgba.as_ptr(),
            rgba_bytes: image.rgba.len(),
            placements: placements.as_ptr(),
            placement_count: placements.len(),
        };
        let token = self
            .token
            .take()
            .ok_or_else(|| anyhow::anyhow!("reservation consumed"))?;
        let result =
            unsafe { h.frame_submit.unwrap()(h.host, self.window.native(), token, &frame) };
        anyhow::ensure!(
            result == ffi::SUBMIT_ACCEPTED as i32,
            "Chromium rejected the reserved frame"
        );
        Ok(())
    }
}
impl HostedWindowHost for Adapter {
    fn defer(&self, callback: Box<dyn FnOnce()>) {
        engine::defer(callback);
    }
    fn request_frame(&self) {
        self.chrome.request_frame();
    }
    fn reserve_frame(
        &self,
        params: HostedFrameParams,
    ) -> gpui::Result<Option<Box<dyn HostedFrameReservation>>> {
        if self.chrome.pending_mounts() > 0 {
            return Ok(None);
        }
        let h = engine::host().ok_or_else(|| anyhow::anyhow!("host stopped"))?;
        let request = ffi::FrameParams {
            generation: params.generation,
            pixel_width: params.pixel_width,
            pixel_height: params.pixel_height,
            scale_factor: params.scale_factor,
        };
        let mut token = 0;
        let status =
            unsafe { h.frame_reserve.unwrap()(h.host, self.chrome.native(), &request, &mut token) };
        match status as u32 {
            ffi::RESERVE_READY => {
                anyhow::ensure!(token != 0, "host returned an empty reservation");
                Ok(Some(Box::new(Reservation {
                    window: self.chrome.clone(),
                    params,
                    token: Some(token),
                    views: self.views.borrow().clone(),
                })))
            }
            ffi::RESERVE_DEFERRED => Ok(None),
            _ => Err(anyhow::anyhow!("Chromium composition unavailable")),
        }
    }
    fn command(&self, command: HostedWindowCommand) -> gpui::Result<()> {
        let h = engine::host().ok_or_else(|| anyhow::anyhow!("host stopped"))?;
        let native = self.chrome.native();
        let command = match command {
            HostedWindowCommand::Resize(size) => {
                let mut frame = self.chrome.state().frame;
                frame.width = f64::from(size.width);
                frame.height = f64::from(size.height);
                unsafe { h.window_place.unwrap()(h.host, native, &frame, 0., 0.) };
                return Ok(());
            }
            HostedWindowCommand::Activate => ffi::COMMAND_ACTIVATE,
            HostedWindowCommand::Minimize => ffi::COMMAND_MINIMIZE,
            HostedWindowCommand::Zoom => ffi::COMMAND_TOGGLE_MAXIMIZE,
            HostedWindowCommand::ToggleFullscreen => ffi::COMMAND_TOGGLE_FULLSCREEN,
            HostedWindowCommand::SetTitle(title) => {
                self.chrome.set_title(&title);
                return Ok(());
            }
            HostedWindowCommand::SetBackground(_) => {
                return Ok(());
            }
            HostedWindowCommand::SetCursor(style) => {
                self.chrome.set_cursor(cursor(style));
                return Ok(());
            }
            HostedWindowCommand::StartWindowMove => ffi::COMMAND_START_MOVE,
            HostedWindowCommand::ShowWindowMenu(position) => {
                let chrome = self.chrome.clone();
                let args = serde_json::json!([f32::from(position.x), f32::from(position.y)]);
                engine::defer(move || {
                    engine::services::call_parented(
                        Some(chrome),
                        "BayShell",
                        "showWindowMenu",
                        &args,
                        |_| {},
                    );
                });
                return Ok(());
            }
            HostedWindowCommand::FocusNativeView(Some(view)) => {
                let page = self
                    .pages
                    .borrow()
                    .get(&view)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("unknown native view"))?;
                page.command("focus");
                return Ok(());
            }
            HostedWindowCommand::FocusNativeView(None) => ffi::COMMAND_FOCUS_CONTENT,
            HostedWindowCommand::TextInputConfiguration(_) => return Ok(()),
            HostedWindowCommand::TextInputStateChanged(change) => {
                let mut input = self.text_input.get();
                match change {
                    TextInputStateChange::FocusGained => input.r#type = ffi::TEXT_INPUT_TEXT,
                    TextInputStateChange::FocusLost => {
                        input.r#type = ffi::TEXT_INPUT_NONE;
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.token = snapshot.token.wrapping_add(1).max(1);
                        snapshot.focus = None;
                        snapshot.text = None;
                        snapshot.selection = None;
                        snapshot.marked = None;
                    }
                    _ => {}
                }
                self.text_input.set(input);
                self.configure_text();
                self.refresh_text();
                return Ok(());
            }
            HostedWindowCommand::ImePosition(bounds) => {
                let caret = ffi::Rect {
                    x: f32::from(bounds.origin.x),
                    y: f32::from(bounds.origin.y),
                    width: f32::from(bounds.size.width),
                    height: f32::from(bounds.size.height),
                };
                let mut input = self.text_input.get();
                if input.caret.x == caret.x
                    && input.caret.y == caret.y
                    && input.caret.width == caret.width
                    && input.caret.height == caret.height
                {
                    return Ok(());
                }
                input.caret = caret;
                self.text_input.set(input);
                if self.refreshing.get() {
                    self.configure_text();
                } else {
                    self.refresh_text();
                }
                return Ok(());
            }
            HostedWindowCommand::Decorations(_) => return Ok(()),
            HostedWindowCommand::A11yTreeUpdate(tree_json) => {
                self.chrome.set_a11y_tree(&tree_json);
                return Ok(());
            }
        };
        anyhow::ensure!(self.chrome.command(command), "native window command failed");
        Ok(())
    }
    fn operation_failed(&self, error: anyhow::Error) {
        eprintln!("bay hosted window {}: {error:#}", self.chrome.id());
    }
    fn detach(&self) {
        if let Some(window) = self.registration.take() {
            WINDOWS.with_borrow_mut(|all| all.remove(&window));
        }
        if self.detached.replace(true) {
            return;
        }
        if self.chrome.is_auxiliary() {
            // This adapter owns the utility frame. Close before detaching composition.
            self.chrome.clone().close();
        } else {
            self.chrome.emit_renderer_lost();
            if let Some(h) = engine::host() {
                unsafe { h.window_detach.unwrap()(h.host, self.chrome.native()) };
            }
        }
    }
}
impl shell::WindowListener for Adapter {
    fn close_requested(&self) {
        if self.detached.get() || self.close_pending.replace(true) {
            return;
        }
        let Some(handle) = self.handle() else {
            self.close_pending.set(false);
            return;
        };
        let weak = self.weak.clone();
        handle.should_close(move |approved| {
            if let Some(adapter) = weak.upgrade() {
                adapter.close_pending.set(false);
                if approved && !adapter.detached.get() {
                    adapter.chrome.clone().close();
                }
            }
        });
    }
    fn state(&self, state: ffi::WindowState) {
        if let Some(h) = self.handle() {
            if state.flags & ffi::WINDOW_A11Y_ACTIVE != 0 && !self.a11y_active.replace(true) {
                h.activate_a11y();
            }
            if let Err(e) = h.update_state(hosted_state(state)) {
                self.operation_failed(e);
            }
        }
    }
    fn frame(&self) {
        if let Some(h) = self.handle() {
            h.request_frame(RequestFrameOptions::default());
        }
    }
    fn frame_ready(&self) {
        if let Some(h) = self.handle() {
            h.resource_ready();
        }
    }
    fn hit_test(&self, x: f32, y: f32) -> Option<u64> {
        let h = self.handle()?;
        let generation = h.accepted_generation()?;
        let view = h
            .hit_test_native_view_now(generation, point(px(x), px(y)))
            .ok()??;
        self.native_id(view)
    }
    fn focused(&self, id: u64) {
        if let Some(h) = self.handle()
            && let Some(view) = self.view_id(id)
        {
            h.native_view_focused(view);
        }
    }
    fn pointer(&self, e: ffi::PointerEvent) {
        if let Some(input) = pointer_input(e) {
            self.input(input);
        }
    }
    fn page_pointer(&self, e: ffi::PointerEvent, generation: u64) {
        if let Some(handle) = self.handle()
            && let Some(input) = pointer_input(e)
        {
            // Its result cannot consume Chrome's event. Stale observations are
            // expected when a frame is accepted before the queued task runs.
            handle.observe_native_pointer(generation, input, |_| {});
        }
    }
    fn file_drop(&self, event: shell::FileDrop) {
        let position = point(px(event.x), px(event.y));
        let drop = match event.kind {
            ffi::FILE_DROP_ENTERED => FileDropEvent::Entered {
                position,
                paths: ExternalPaths(event.paths.into()),
            },
            ffi::FILE_DROP_PENDING => FileDropEvent::Pending { position },
            ffi::FILE_DROP_SUBMIT => FileDropEvent::Submit { position },
            ffi::FILE_DROP_EXITED => FileDropEvent::Exited,
            _ => return,
        };
        self.input(PlatformInput::FileDrop(drop));
    }
    fn a11y_action(&self, node_id: u64, action_json: String) {
        if let Some(handle) = self.handle()
            && let Some(request) = decode_a11y_action(node_id, &action_json)
        {
            handle.dispatch_a11y_action(request);
        }
    }
    fn wheel(&self, e: ffi::WheelEvent) {
        let delta = if e.unit == ffi::WHEEL_PIXELS {
            ScrollDelta::Pixels(point(px(e.delta_x), px(e.delta_y)))
        } else {
            ScrollDelta::Lines(point(e.delta_x, e.delta_y))
        };
        self.input(PlatformInput::Scroll(ScrollEvent {
            position: point(px(e.x), px(e.y)),
            modifiers: modifiers(e.modifiers),
            delta,
            touch_phase: match e.phase {
                ffi::PHASE_STARTED => TouchPhase::Started,
                ffi::PHASE_ENDED => TouchPhase::Ended,
                _ => TouchPhase::Moved,
            },
            ..Default::default()
        }));
    }
    fn key(&self, e: shell::KeyEvent, reply: Option<u64>) {
        let Some(h) = self.handle() else {
            if let Some(token) = reply {
                self.chrome.reply_key(token, false);
            }
            return;
        };
        let keystroke = Keystroke {
            modifiers: modifiers(e.modifiers),
            key: e.key,
            key_char: (!e.key_char.is_empty()).then_some(e.key_char),
        };
        if let Some(token) = reply {
            let window = self.chrome.clone();
            if e.kind == ffi::KEY_DOWN {
                h.key_down_before_native_view(
                    KeyDownEvent {
                        keystroke,
                        is_held: e.is_repeat,
                        prefer_character_input: false,
                    },
                    move |result| window.reply_key(token, result.unwrap_or(false)),
                );
            } else {
                window.reply_key(token, false);
            }
            return;
        }
        let input = match e.kind {
            ffi::KEY_DOWN => PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: e.is_repeat,
                prefer_character_input: false,
            }),
            ffi::KEY_UP => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
            _ => PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: keystroke.modifiers,
                capslock: Capslock {
                    on: e.modifiers & ffi::MOD_CAPS_LOCK != 0,
                },
            }),
        };
        let weak = self.weak.clone();
        h.dispatch_input(input, move |_| {
            if let Some(adapter) = weak.upgrade() {
                adapter.refresh_text();
            }
        });
    }
    fn dispatch_key(&self, event: shell::KeyEvent, token: u64) {
        let Some(handle) = self.handle() else {
            self.chrome.reply_key(token, false);
            return;
        };
        let kind = event.kind;
        let keystroke = Keystroke {
            modifiers: modifiers(event.modifiers),
            key: event.key,
            key_char: None,
        };
        let input = match kind {
            ffi::KEY_DOWN => PlatformInput::KeyDown(KeyDownEvent {
                keystroke,
                is_held: event.is_repeat,
                prefer_character_input: false,
            }),
            ffi::KEY_UP => PlatformInput::KeyUp(KeyUpEvent { keystroke }),
            _ => PlatformInput::ModifiersChanged(ModifiersChangedEvent {
                modifiers: keystroke.modifiers,
                capslock: Capslock {
                    on: event.modifiers & ffi::MOD_CAPS_LOCK != 0,
                },
            }),
        };
        let window = self.chrome.clone();
        handle.dispatch_input(input, move |result| {
            let handled = kind == ffi::KEY_DOWN
                && result.is_ok_and(|result| !result.propagate || result.default_prevented);
            window.reply_key(token, handled);
        });
    }
    fn composition(&self, text: String, selection: Option<std::ops::Range<usize>>) {
        if let Some(h) = self.handle() {
            h.with_input_handler(
                move |handler| {
                    if !handler.query_accepts_focused_text_input() {
                        return;
                    }
                    if text.is_empty() && selection.is_none() {
                        handler.unmark_text();
                    } else {
                        handler.replace_and_mark_text_in_range(None, &text, selection);
                    }
                },
                |_| {},
            );
        }
    }
    fn commit(&self, text: String) {
        if let Some(h) = self.handle() {
            h.with_input_handler(
                move |handler| {
                    if handler.query_accepts_focused_text_input() {
                        handler.replace_text_in_range(None, &text);
                    }
                },
                |_| {},
            );
        }
    }
    fn ime_edit(&self, edit: shell::ImeEdit) {
        let snapshot = self.snapshot.borrow();
        if !edit.targets(snapshot.token) {
            return;
        }
        let focus = snapshot.focus;
        drop(snapshot);
        if let shell::ImeAction::Command(command) = edit.action {
            if let (Some(window), Some(focus)) = (self.registration.get(), focus) {
                self.applied_edit.set(edit.serial);
                let handler = EDIT_HANDLER.with_borrow(Clone::clone);
                if let Some(handler) = handler {
                    handler(window, focus, command);
                }
            }
            return;
        }
        let Some(handle) = self.handle() else {
            return;
        };
        let weak = self.weak.clone();
        let answer = weak.clone();
        handle.with_input_handler(
            move |handler| {
                if handler.focus_id() != focus || !handler.query_accepts_focused_text_input() {
                    return;
                }
                let Some(adapter) = weak.upgrade() else {
                    return;
                };
                if !edit.targets(adapter.snapshot.borrow().token) {
                    return;
                }
                match edit.action {
                    shell::ImeAction::Select(range) => handler.set_selected_text_range(range),
                    shell::ImeAction::Replace { range, text } => {
                        handler.replace_text_in_range(range, &text)
                    }
                    shell::ImeAction::Mark {
                        range,
                        text,
                        selection,
                    } => handler.replace_and_mark_text_in_range(range, &text, selection),
                    shell::ImeAction::Unmark => handler.unmark_text(),
                    shell::ImeAction::Command(_) => return,
                }
                adapter.applied_edit.set(edit.serial);
            },
            move |_| {
                if let Some(adapter) = answer.upgrade() {
                    adapter.refresh_text();
                }
            },
        );
    }
    fn detached(&self) {
        if self.chrome.is_auxiliary() {
            // Native detach may follow a compositor failure while its frame still exists.
            self.chrome.clone().close();
        } else if !self.detached.get() {
            // Host-initiated detach (e.g. compositor shutdown) before GPUI detached.
            self.chrome.emit_renderer_lost();
        }
        self.detached.set(true);
        if let Some(h) = self.handle() {
            h.closed();
        }
    }
}
fn modifiers(bits: u32) -> Modifiers {
    Modifiers {
        shift: bits & ffi::MOD_SHIFT != 0,
        control: bits & ffi::MOD_CONTROL != 0,
        alt: bits & ffi::MOD_ALT != 0,
        platform: bits & ffi::MOD_PLATFORM != 0,
        function: bits & ffi::MOD_FUNCTION != 0,
    }
}
fn button(value: u32) -> Option<MouseButton> {
    match value {
        ffi::BUTTON_LEFT => Some(MouseButton::Left),
        ffi::BUTTON_RIGHT => Some(MouseButton::Right),
        ffi::BUTTON_MIDDLE => Some(MouseButton::Middle),
        ffi::BUTTON_BACK => Some(MouseButton::Navigate(NavigationDirection::Back)),
        ffi::BUTTON_FORWARD => Some(MouseButton::Navigate(NavigationDirection::Forward)),
        _ => None,
    }
}
fn hosted_state(state: ffi::WindowState) -> HostedWindowState {
    let flag = |bit| state.flags & bit != 0;
    let bounds = Bounds::new(
        point(px(state.content_origin_x), px(state.content_origin_y)),
        size(px(state.content_width), px(state.content_height)),
    );
    HostedWindowState {
        bounds: if flag(ffi::WINDOW_FULLSCREEN) {
            WindowBounds::Fullscreen(bounds)
        } else if flag(ffi::WINDOW_MAXIMIZED) {
            WindowBounds::Maximized(bounds)
        } else {
            WindowBounds::Windowed(bounds)
        },
        content_size: bounds.size,
        scale_factor: state.scale_factor,
        display: None,
        appearance: if flag(ffi::WINDOW_DARK) {
            WindowAppearance::Dark
        } else {
            WindowAppearance::Light
        },
        active: flag(ffi::WINDOW_ACTIVE),
        visibility: if flag(ffi::WINDOW_VISIBLE) && !flag(ffi::WINDOW_MINIMIZED) {
            WindowVisibility::Visible
        } else {
            WindowVisibility::Hidden
        },
        hovered: flag(ffi::WINDOW_HOVERED),
        mouse_position: point(px(state.mouse_x), px(state.mouse_y)),
        modifiers: modifiers(state.modifiers),
        capslock: Capslock {
            on: state.modifiers & ffi::MOD_CAPS_LOCK != 0,
        },
    }
}
fn cursor(style: CursorStyle) -> u32 {
    match style {
        CursorStyle::Arrow => ffi::CURSOR_ARROW,
        CursorStyle::IBeam => ffi::CURSOR_TEXT,
        CursorStyle::Crosshair => ffi::CURSOR_CROSSHAIR,
        CursorStyle::ClosedHand => ffi::CURSOR_GRABBING,
        CursorStyle::OpenHand => ffi::CURSOR_GRAB,
        CursorStyle::PointingHand => ffi::CURSOR_POINTER,
        CursorStyle::ResizeLeft => ffi::CURSOR_W_RESIZE,
        CursorStyle::ResizeRight => ffi::CURSOR_E_RESIZE,
        CursorStyle::ResizeLeftRight => ffi::CURSOR_EW_RESIZE,
        CursorStyle::ResizeUp => ffi::CURSOR_N_RESIZE,
        CursorStyle::ResizeDown => ffi::CURSOR_S_RESIZE,
        CursorStyle::ResizeUpDown => ffi::CURSOR_NS_RESIZE,
        CursorStyle::ResizeUpLeftDownRight => ffi::CURSOR_NWSE_RESIZE,
        CursorStyle::ResizeUpRightDownLeft => ffi::CURSOR_NESW_RESIZE,
        CursorStyle::ResizeColumn => ffi::CURSOR_COL_RESIZE,
        CursorStyle::ResizeRow => ffi::CURSOR_ROW_RESIZE,
        CursorStyle::IBeamCursorForVerticalLayout => ffi::CURSOR_VERTICAL_TEXT,
        CursorStyle::OperationNotAllowed => ffi::CURSOR_NOT_ALLOWED,
        CursorStyle::DragLink => ffi::CURSOR_ALIAS,
        CursorStyle::DragCopy => ffi::CURSOR_COPY,
        CursorStyle::ContextualMenu => ffi::CURSOR_CONTEXT_MENU,
    }
}
pub(super) fn register(window: AnyWindowHandle, adapter: &Rc<Adapter>) {
    adapter.registration.set(Some(window));
    WINDOWS.with_borrow_mut(|all| all.insert(window, Rc::downgrade(adapter)));
}
/// Only a currently registered, attached GPUI window may parent native UI.
pub fn registered_window(window: AnyWindowHandle) -> Option<shell::ChromeWindow> {
    WINDOWS.with_borrow(|all| {
        let adapter = all.get(&window)?.upgrade()?;
        (!adapter.detached.get() && adapter.chrome.is_live()).then(|| adapter.chrome.clone())
    })
}
struct LoadingPill {
    chrome: shell::ChromeWindow,
    view: u64,
    lease: u64,
    color: Rgba,
    scale: f32,
}

impl Drop for LoadingPill {
    fn drop(&mut self) {
        if self.chrome.is_live()
            && let Some(h) = engine::host()
            && let Some(set) = h.page_loading_pill
        {
            // Only this lease may remove the pill. A split may have already moved it.
            unsafe {
                set(
                    h.host,
                    self.chrome.native(),
                    self.view,
                    self.lease,
                    std::ptr::null(),
                )
            };
        }
    }
}

/// Keep the decoration for as long as GPUI keeps this pane. Older hosts draw it in GPUI.
pub fn animate_loading_pill(page: &NativeView, color: Rgba, window: &mut Window) -> bool {
    use bay_widgets::loading_pill::{HEIGHT, TURN, widths};

    let Some(h) = engine::host() else {
        return false;
    };
    let Some(set) = h.page_loading_pill else {
        return false;
    };
    let Some(adapter) =
        WINDOWS.with_borrow(|all| all.get(&window.window_handle()).and_then(Weak::upgrade))
    else {
        return false;
    };
    let Some(view) = adapter.native_id(page.id()) else {
        return false;
    };
    if adapter.detached.get() || !adapter.chrome.is_live() {
        return false;
    }
    window.with_global_id(("loading-pill", view).into(), |id, window| {
        window.with_element_state(id, |state: Option<Option<LoadingPill>>, window| {
            let scale = window.interface_scale();
            let pill = state
                .flatten()
                .filter(|p| p.color == color && p.scale == scale)
                .or_else(|| {
                    let style = ffi::LoadingPill {
                        rgba: [color.r, color.g, color.b, color.a],
                        height: HEIGHT * scale,
                        duration_ms: TURN.as_millis() as u32,
                        widths: widths(scale),
                    };
                    // The host copies the style before returning. The window owns its native handle.
                    let lease = unsafe { set(h.host, adapter.chrome.native(), view, 0, &style) };
                    (lease != 0).then(|| LoadingPill {
                        chrome: adapter.chrome.clone(),
                        view,
                        lease,
                        color,
                        scale,
                    })
                });
            (pill.is_some(), pill)
        })
    })
}

pub(super) fn attach_page(
    page: &shell::PageView,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Result<NativeView> {
    let adapter = WINDOWS
        .with_borrow(|all| all.get(&window.window_handle()).and_then(Weak::upgrade))
        .ok_or_else(|| anyhow::anyhow!("no Chromium host for GPUI window"))?;
    NativeView::with_attachment(window, cx, move |view| {
        let id = adapter.next_view.get();
        adapter.next_view.set(id + 1);
        adapter.views.borrow_mut().insert(view, id);
        adapter.pages.borrow_mut().insert(view, page.clone());
        let weak = Rc::downgrade(&adapter);
        page.attach(&adapter.chrome, id, move |result| {
            if let Some(adapter) = weak.upgrade() {
                // The window stays, with nothing drawn where the page would be.
                if let Err(e) = result {
                    adapter.operation_failed(anyhow::anyhow!(e));
                }
                if let Some(h) = adapter.handle() {
                    h.resource_ready();
                }
            }
        });
        struct Attachment {
            _page: shell::PageView,
            adapter: Rc<Adapter>,
            view: NativeViewId,
        }
        impl Drop for Attachment {
            fn drop(&mut self) {
                self.adapter.views.borrow_mut().remove(&self.view);
                self.adapter.pages.borrow_mut().remove(&self.view);
                self._page.detach();
            }
        }
        Ok(Box::new(Attachment {
            _page: page.clone(),
            adapter,
            view,
        }))
    })
}

fn pointer_input(e: ffi::PointerEvent) -> Option<PlatformInput> {
    let position = point(px(e.x), px(e.y));
    let modifiers = modifiers(e.modifiers);
    let button = button(e.button);
    match e.kind {
        ffi::POINTER_DOWN => Some(PlatformInput::MouseDown(MouseDownEvent {
            position,
            modifiers,
            button: button.unwrap_or_default(),
            click_count: e.click_count as usize,
            first_mouse: e.first_mouse != 0,
        })),
        ffi::POINTER_UP => Some(PlatformInput::MouseUp(MouseUpEvent {
            position,
            modifiers,
            button: button.unwrap_or_default(),
            click_count: e.click_count as usize,
        })),
        ffi::POINTER_MOVE => Some(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            modifiers,
            pressed_button: button,
        })),
        ffi::POINTER_EXIT => Some(PlatformInput::MouseExited(MouseExitEvent {
            position,
            modifiers,
            pressed_button: button,
        })),
        _ => None,
    }
}
