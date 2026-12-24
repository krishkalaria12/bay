//! One window backend for desktop windows owned by an external compositor.
//!
//! No OS window or display connection is created here. The host queues events on
//! its UI sequence and implements native operations and composition reservations.
use crate::*;
use anyhow::{Result, anyhow, bail, ensure};
use raw_window_handle::{HandleError, HasDisplayHandle, HasWindowHandle};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Arc,
};

/// Geometry captured by the host on its UI sequence, in logical pixels.
#[derive(Clone)]
pub struct HostedWindowState {
    /// Outer bounds and window mode.
    pub bounds: WindowBounds,
    /// Full content size.
    pub content_size: Size<Pixels>,
    /// Device pixels per logical pixel.
    pub scale_factor: f32,
    /// Current display, if known.
    pub display: Option<Rc<dyn PlatformDisplay>>,
    /// System appearance.
    pub appearance: WindowAppearance,
    /// Whether the host window has keyboard focus.
    pub active: bool,
    /// Whether content is visible.
    pub visibility: WindowVisibility,
    /// Whether the pointer is over content.
    pub hovered: bool,
    /// Pointer position in content coordinates.
    pub mouse_position: Point<Pixels>,
    /// Current keyboard modifiers.
    pub modifiers: Modifiers,
    /// Current caps lock state.
    pub capslock: Capslock,
}

impl HostedWindowState {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.scale_factor.is_finite() && self.scale_factor > 0.,
            "invalid hosted scale factor"
        );
        let width = f32::from(self.content_size.width) * self.scale_factor;
        let height = f32::from(self.content_size.height) * self.scale_factor;
        ensure!(
            width.is_finite()
                && height.is_finite()
                && width > 0.
                && height > 0.
                && width.ceil() < i32::MAX as f32
                && height.ceil() < i32::MAX as f32,
            "invalid hosted content size"
        );
        Ok(())
    }
}

/// Parameters that stay fixed from reservation through synchronous submission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HostedFrameParams {
    /// Strictly increasing composition generation, beginning with one.
    pub generation: u64,
    /// Physical texture width.
    pub pixel_width: u32,
    /// Physical texture height.
    pub pixel_height: u32,
    /// Device pixels per logical pixel.
    pub scale_factor: f32,
}

/// Owned top-left RGBA8 pixels, premultiplied alpha with sRGB color channels.
pub struct HostedFrame {
    /// Physical texture width.
    pub pixel_width: u32,
    /// Physical texture height.
    pub pixel_height: u32,
    /// Row distance in bytes.
    pub stride_bytes: usize,
    /// Complete pixel buffer.
    pub rgba: Vec<u8>,
}

/// Renderer resources owned by the shared backend, including its sprite atlas.
pub trait HostedRenderer {
    /// The atlas used by GPUI while painting.
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas>;
    /// Renders and reads back a complete transparent overlay.
    fn render(&mut self, scene: &Scene, size: Size<DevicePixels>) -> Result<HostedFrame>;
}

/// Exclusive host capacity. Dropping an unsubmitted reservation must cancel it.
///
/// The lease must pin the host/context/page resources required for submission.
/// Once painting begins, submission can only succeed or fail terminally. Ordinary
/// backpressure belongs in `HostedWindowHost::reserve_frame`, before cache replay.
pub trait HostedFrameReservation {
    /// Submits against the exact reserved parameters. Placements are full scene-scaled
    /// records from `Scene::attached_native_views`, including already scaled corners.
    /// Success means compositor acceptance, not display/vsync acknowledgement.
    fn submit(self: Box<Self>, frame: &HostedFrame, placements: &[PaintNativeView]) -> Result<()>;
}

/// Native operations forwarded to the real window owner. An unsupported operation
/// must return an error, which the backend reports through `operation_failed`.
#[allow(missing_docs)]
pub enum HostedWindowCommand {
    Resize(Size<Pixels>),
    Activate,
    Minimize,
    Zoom,
    ToggleFullscreen,
    SetTitle(String),
    SetBackground(WindowBackgroundAppearance),
    SetCursor(CursorStyle),
    FocusNativeView(Option<NativeViewId>),
    TextInputConfiguration(TextInputConfiguration),
    TextInputStateChanged(TextInputStateChange),
    ImePosition(Bounds<Pixels>),
    Decorations(WindowDecorations),
    StartWindowMove,
    ShowWindowMenu(Point<Pixels>),
    A11yTreeUpdate(String),
}

/// Borrowed Chromium/OS resources and scheduling supplied by the host adapter.
pub trait HostedWindowHost {
    /// Queues work on the host UI sequence. Must never invoke it inline, including
    /// when called on that sequence; GPUI may have an App/Window borrow on the stack.
    fn defer(&self, callback: Box<dyn FnOnce()>);
    /// Requests one coalesced future frame callback; must never deliver it inline.
    fn request_frame(&self);
    /// Nonblocking preflight. `None` means wait for `resource_ready`, with no polling.
    /// A host without reservation support must explicitly return `None` or an error.
    fn reserve_frame(
        &self,
        params: HostedFrameParams,
    ) -> Result<Option<Box<dyn HostedFrameReservation>>>;
    /// Performs an operation on the real borrowed native window.
    fn command(&self, command: HostedWindowCommand) -> Result<()>;
    /// Reports an unsupported or failed native operation to the integration.
    fn operation_failed(&self, error: anyhow::Error);
    /// Detaches GPUI composition and input exactly once. It must not destroy the
    /// borrowed OS window; all reserved submissions must cease using host resources.
    fn detach(&self);
}

type NativeHitTest = Rc<dyn Fn(Point<Pixels>) -> Option<NativeViewId>>;
type Callback<T> = RefCell<Option<Box<dyn FnMut(T)>>>;
type Query<T, R> = RefCell<Option<Box<dyn FnMut(T) -> R>>>;

#[derive(Default)]
struct Callbacks {
    frame: Callback<RequestFrameOptions>,
    input: Query<PlatformInput, DispatchEventResult>,
    active: Callback<bool>,
    visibility: Callback<WindowVisibility>,
    hovered: Callback<bool>,
    resize: Query<(Size<Pixels>, f32), ()>,
    moved: Callback<()>,
    display: Callback<()>,
    appearance: Callback<()>,
    should_close: Query<(), bool>,
    window_control: Query<(), Option<WindowControlArea>>,
    native_hit: Query<Point<Pixels>, Option<NativeViewId>>,
    native_focus: Callback<NativeViewId>,
    pre_key: Query<KeyDownEvent, bool>,
    close: RefCell<Option<Box<dyn FnOnce()>>>,
}

struct ReservedFrame {
    params: HostedFrameParams,
    lease: Box<dyn HostedFrameReservation>,
}

struct Inner {
    weak_self: Weak<Inner>,
    submitting: Cell<bool>,
    host: Rc<dyn HostedWindowHost>,
    renderer: RefCell<Box<dyn HostedRenderer>>,
    state: RefCell<HostedWindowState>,
    callbacks: Callbacks,
    input_handler: RefCell<Option<PlatformInputHandler>>,
    reservation: RefCell<Option<ReservedFrame>>,
    generation: Cell<u64>,
    accepted_hit_test: RefCell<Option<(u64, NativeHitTest)>>,
    blocked: Cell<bool>,
    closed: Cell<bool>,
    background: Cell<WindowBackgroundAppearance>,
    cursor: Cell<CursorStyle>,
    title: RefCell<String>,
    a11y: RefCell<Option<A11yCallbacks>>,
    a11y_active: Cell<bool>,
    a11y_pending_activate: Cell<bool>,
}

impl Inner {
    fn command(&self, command: HostedWindowCommand) {
        if self.closed.get() {
            return;
        }
        if self.submitting.get() || self.reservation.borrow().is_some() {
            let weak = self.weak_self.clone();
            self.host.defer(Box::new(move || {
                if let Some(inner) = weak.upgrade()
                    && !inner.closed.get()
                {
                    // A deferred callback cannot interrupt painting. Cancel an unused
                    // reservation before applying a native geometry/focus operation.
                    inner.reservation.borrow_mut().take();
                    inner.command(command);
                }
            }));
        } else if let Err(error) = self.host.command(command) {
            self.host.operation_failed(error);
        }
    }

    fn request_frame(&self) {
        if !self.closed.get() && !self.blocked.get() {
            self.host.request_frame();
        }
    }

    fn close(&self) {
        if self.closed.replace(true) {
            return;
        }
        self.deactivate_a11y();
        self.reservation.borrow_mut().take();
        self.host.detach();
        if let Some(callback) = self.callbacks.close.borrow_mut().take() {
            self.host.defer(callback);
        }
    }

    fn activate_a11y(&self) {
        if self.closed.get() || self.a11y_active.get() {
            return;
        }
        let initial = {
            let callbacks = self.a11y.borrow();
            let Some(callbacks) = callbacks.as_ref() else {
                self.a11y_pending_activate.set(true);
                return;
            };
            self.a11y_pending_activate.set(false);
            self.a11y_active.set(true);
            (callbacks.activation)()
        };
        if let Some(tree_update) = initial {
            let scale = self.state.borrow().scale_factor;
            let json = serialize_a11y_tree_update(&tree_update, scale);
            self.command(HostedWindowCommand::A11yTreeUpdate(json));
        }
    }

    fn deactivate_a11y(&self) {
        self.a11y_pending_activate.set(false);
        if !self.a11y_active.replace(false) {
            return;
        }
        if let Some(callbacks) = self.a11y.borrow().as_ref() {
            (callbacks.deactivation)();
        }
    }

    fn fail(&self, error: anyhow::Error) {
        self.host.operation_failed(error);
        self.close();
    }

    fn reserve(&self) -> bool {
        if self.closed.get() || self.blocked.get() {
            return false;
        }
        if self.reservation.borrow().is_some() {
            return true;
        }
        let state = self.state.borrow();
        let Some(generation) = self.generation.get().checked_add(1) else {
            drop(state);
            self.fail(anyhow!("hosted composition generation exhausted"));
            return false;
        };
        let params = HostedFrameParams {
            generation,
            pixel_width: (f32::from(state.content_size.width) * state.scale_factor).ceil() as u32,
            pixel_height: (f32::from(state.content_size.height) * state.scale_factor).ceil() as u32,
            scale_factor: state.scale_factor,
        };
        drop(state);
        match self.host.reserve_frame(params) {
            Ok(Some(lease)) => {
                self.reservation
                    .replace(Some(ReservedFrame { params, lease }));
                true
            }
            Ok(None) => {
                self.blocked.set(true);
                false
            }
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }

    fn submit(&self, scene: &Scene, cached: bool) -> bool {
        let Some(reserved) = self.reservation.borrow_mut().take() else {
            return false;
        };
        let params = reserved.params;
        self.submitting.set(true);
        let frame = self.renderer.borrow_mut().render(
            scene,
            size(
                DevicePixels(params.pixel_width as i32),
                DevicePixels(params.pixel_height as i32),
            ),
        );
        let result = frame.and_then(|frame| {
            ensure!(
                frame.pixel_width == params.pixel_width
                    && frame.pixel_height == params.pixel_height,
                "hosted renderer returned dimensions different from reservation"
            );
            ensure!(
                frame.stride_bytes == params.pixel_width as usize * 4
                    && frame.rgba.len() == frame.stride_bytes * params.pixel_height as usize,
                "hosted renderer returned invalid RGBA layout"
            );
            let placements: Vec<_> = scene.attached_native_views().copied().collect();
            reserved.lease.submit(&frame, &placements)
        });
        self.submitting.set(false);
        match result {
            Ok(()) => {
                self.generation.set(params.generation);
                if cached
                    && let Some((generation, _)) = self.accepted_hit_test.borrow_mut().as_mut()
                {
                    *generation = params.generation;
                }
                true
            }
            Err(error) => {
                self.fail(error);
                false
            }
        }
    }
}

/// Shared `PlatformWindow` implementation. Owns GPU resources, never the host window.
pub struct HostedWindow(Rc<Inner>);

/// Weak event endpoint. Late events after drop/close are harmless and never resurrect a window.
#[derive(Clone)]
pub struct HostedWindowHandle(Weak<Inner>);

impl HostedWindow {
    /// Constructs a backend without opening an OS window or display connection.
    pub fn new(
        host: Rc<dyn HostedWindowHost>,
        renderer: Box<dyn HostedRenderer>,
        state: HostedWindowState,
    ) -> Result<(Self, HostedWindowHandle)> {
        state.validate()?;
        let inner = Rc::new_cyclic(|weak| Inner {
            weak_self: weak.clone(),
            submitting: Cell::new(false),
            host,
            renderer: RefCell::new(renderer),
            state: RefCell::new(state),
            callbacks: Callbacks::default(),
            input_handler: RefCell::default(),
            reservation: RefCell::default(),
            generation: Cell::new(0),
            accepted_hit_test: RefCell::default(),
            blocked: Cell::new(false),
            closed: Cell::new(false),
            background: Cell::new(WindowBackgroundAppearance::Transparent),
            cursor: Cell::new(CursorStyle::Arrow),
            title: RefCell::default(),
            a11y: RefCell::default(),
            a11y_active: Cell::new(false),
            a11y_pending_activate: Cell::new(false),
        });
        let handle = HostedWindowHandle(Rc::downgrade(&inner));
        Ok((Self(inner), handle))
    }
}

impl Drop for HostedWindow {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn notify<T>(slot: &Callback<T>, value: T) {
    // Only this callback slot is borrowed, never geometry or the whole window.
    if let Some(callback) = slot.borrow_mut().as_mut() {
        callback(value);
    }
}

impl HostedWindowHandle {
    fn enqueue(&self, action: impl FnOnce(&Inner) + 'static) {
        if let Some(inner) = self.0.upgrade() {
            let weak = self.0.clone();
            inner.host.defer(Box::new(move || {
                if let Some(inner) = weak.upgrade()
                    && !inner.closed.get()
                {
                    action(&inner);
                }
            }));
        }
    }

    /// Queues new authoritative geometry/focus state. A resize cancels an unused
    /// reservation before a new one is made. Never call host callbacks inline.
    pub fn update_state(&self, state: HostedWindowState) -> Result<()> {
        state.validate()?;
        self.enqueue(move |inner| {
            let previous = inner.state.replace(state.clone());
            let resized = previous.content_size != state.content_size
                || previous.scale_factor != state.scale_factor;
            if resized {
                inner.reservation.borrow_mut().take();
                inner.blocked.set(false);
                if let Some(callback) = inner.callbacks.resize.borrow_mut().as_mut() {
                    callback((state.content_size, state.scale_factor));
                }
            }
            if previous.bounds.get_bounds().origin != state.bounds.get_bounds().origin {
                notify(&inner.callbacks.moved, ());
            }
            let display_changed =
                previous.display.as_ref().map(|d| d.id()) != state.display.as_ref().map(|d| d.id());
            if display_changed {
                notify(&inner.callbacks.display, ());
            }
            let active_changed = previous.active != state.active;
            if active_changed {
                notify(&inner.callbacks.active, state.active);
            }
            let visibility_changed = previous.visibility != state.visibility;
            if visibility_changed {
                notify(&inner.callbacks.visibility, state.visibility);
            }
            let hovered_changed = previous.hovered != state.hovered;
            if hovered_changed {
                notify(&inner.callbacks.hovered, state.hovered);
            }
            let appearance_changed = previous.appearance != state.appearance;
            if appearance_changed {
                notify(&inner.callbacks.appearance, ());
            }
            if resized
                || previous.bounds != state.bounds
                || display_changed
                || active_changed
                || visibility_changed
                || hovered_changed
                || appearance_changed
                || previous.modifiers != state.modifiers
                || previous.capslock != state.capslock
            {
                inner.request_frame();
            }
        });
        Ok(())
    }

    /// Queues compositor-paced frame delivery. Closed/backpressured hosts do not draw.
    pub fn request_frame(&self, options: RequestFrameOptions) {
        self.enqueue(move |inner| {
            if !inner.blocked.get() {
                notify(&inner.callbacks.frame, options);
            }
        });
    }

    /// Queues the one retry after a previously unavailable resource becomes ready.
    pub fn resource_ready(&self) {
        self.enqueue(|inner| {
            if inner.blocked.replace(false) {
                inner.request_frame();
            }
        });
    }

    /// Queues closure caused by destruction of the borrowed native window.
    pub fn closed(&self) {
        self.enqueue(Inner::close);
    }

    /// Asks GPUI whether the user's native close request may proceed. A queued
    /// reply occurs exactly once even after drop. An expired endpoint replies immediately.
    pub fn should_close(&self, reply: impl FnOnce(bool) + 'static) {
        self.query(
            move |inner| {
                Ok(inner
                    .callbacks
                    .should_close
                    .borrow_mut()
                    .as_mut()
                    .is_none_or(|callback| callback(())))
            },
            move |result| reply(result.unwrap_or(true)),
        );
    }

    fn query<T: 'static>(
        &self,
        query: impl FnOnce(&Inner) -> Result<T> + 'static,
        reply: impl FnOnce(Result<T>) + 'static,
    ) {
        let weak = self.0.clone();
        if let Some(inner) = weak.upgrade() {
            inner.host.defer(Box::new(move || {
                let result = weak
                    .upgrade()
                    .filter(|inner| !inner.closed.get())
                    .ok_or_else(|| anyhow!("hosted window is detached"))
                    .and_then(|inner| query(&inner));
                reply(result);
            }));
        } else {
            reply(Err(anyhow!("hosted window was dropped")));
        }
    }

    /// Queues ordinary input without dropping keys or replaying pointer input onto
    /// a later target. Backpressure leaves the complete accepted GPUI frame intact.
    pub fn dispatch_input(
        &self,
        input: PlatformInput,
        reply: impl FnOnce(Result<DispatchEventResult>) + 'static,
    ) {
        self.dispatch_input_at_generation(input, None, reply);
    }

    /// Observes a pointer event Chrome already delivered to a native page.
    /// An intervening accepted frame discards it before any GPUI callback runs.
    pub fn observe_native_pointer(
        &self,
        generation: u64,
        input: PlatformInput,
        reply: impl FnOnce(Result<DispatchEventResult>) + 'static,
    ) {
        if !matches!(
            input,
            PlatformInput::MouseDown(_)
                | PlatformInput::MouseUp(_)
                | PlatformInput::MouseMove(_)
                | PlatformInput::MouseExited(_)
        ) {
            reply(Err(anyhow!("native observation requires pointer input")));
            return;
        }
        self.dispatch_input_at_generation(input, Some(generation), reply);
    }

    fn dispatch_input_at_generation(
        &self,
        input: PlatformInput,
        generation: Option<u64>,
        reply: impl FnOnce(Result<DispatchEventResult>) + 'static,
    ) {
        self.query(
            move |inner| {
                ensure!(
                    inner.generation.get() != 0,
                    "hosted window has no accepted frame"
                );
                ensure!(
                    generation.is_none_or(|expected| expected == inner.generation.get()),
                    "stale native pointer observation"
                );
                inner
                    .callbacks
                    .input
                    .borrow_mut()
                    .as_mut()
                    .map(|callback| callback(input))
                    .ok_or_else(|| anyhow!("GPUI input callback is not registered"))
            },
            reply,
        );
    }

    /// Queries host chrome controls against the accepted frame's hit state.
    pub fn hit_test_window_control(
        &self,
        reply: impl FnOnce(Result<Option<WindowControlArea>>) + 'static,
    ) {
        self.query(
            |inner| {
                ensure!(
                    inner.generation.get() != 0,
                    "hosted window has no accepted frame"
                );
                inner
                    .callbacks
                    .window_control
                    .borrow_mut()
                    .as_mut()
                    .map(|callback| callback(()))
                    .ok_or_else(|| anyhow!("GPUI window control callback is not registered"))
            },
            reply,
        );
    }

    /// Offers reserved keys to GPUI before the native page receives them.
    pub fn key_down_before_native_view(
        &self,
        key: KeyDownEvent,
        reply: impl FnOnce(Result<bool>) + 'static,
    ) {
        self.query(
            move |inner| {
                ensure!(
                    inner.generation.get() != 0,
                    "hosted window has no accepted frame"
                );
                inner
                    .callbacks
                    .pre_key
                    .borrow_mut()
                    .as_mut()
                    .map(|callback| callback(key))
                    .ok_or_else(|| anyhow!("GPUI native key callback is not registered"))
            },
            reply,
        );
    }

    /// Returns the last compositor-accepted generation while the endpoint is alive.
    pub fn accepted_generation(&self) -> Option<u64> {
        self.0
            .upgrade()
            .filter(|inner| !inner.closed.get())
            .map(|inner| inner.generation.get())
            .filter(|generation| *generation != 0)
    }

    /// Answers Chromium's synchronous native hit test using an immutable snapshot.
    /// This does not borrow App/Window, even when the caller already holds App.
    /// Reserved/submitting, stale, detached or not-yet-published generations fail explicitly.
    pub fn hit_test_native_view_now(
        &self,
        generation: u64,
        position: Point<Pixels>,
    ) -> Result<Option<NativeViewId>> {
        let inner = self
            .0
            .upgrade()
            .ok_or_else(|| anyhow!("hosted window was dropped"))?;
        ensure!(!inner.closed.get(), "hosted window is detached");
        ensure!(
            !inner.submitting.get() && inner.reservation.borrow().is_none(),
            "hosted frame is reserved"
        );
        let hit_test = inner.accepted_hit_test.borrow();
        let (accepted, hit_test) = hit_test
            .as_ref()
            .ok_or_else(|| anyhow!("no accepted hosted hit snapshot"))?;
        ensure!(
            generation != 0 && generation == *accepted && generation == inner.generation.get(),
            "stale hosted hit-test generation"
        );
        Ok(hit_test(position))
    }

    /// Hit-tests the accepted generation, independently of overlay texture alpha.
    /// A stale generation fails instead of routing a click against newer geometry.
    pub fn hit_test_native_view(
        &self,
        generation: u64,
        position: Point<Pixels>,
        reply: impl FnOnce(Result<Option<NativeViewId>>) + 'static,
    ) {
        self.query(
            move |inner| {
                ensure!(
                    generation != 0 && generation == inner.generation.get(),
                    "stale hosted hit-test generation"
                );
                inner
                    .callbacks
                    .native_hit
                    .borrow_mut()
                    .as_mut()
                    .map(|callback| callback(position))
                    .ok_or_else(|| anyhow!("GPUI native hit callback is not registered"))
            },
            reply,
        );
    }

    /// Queues a native page focus transition before its subsequent input.
    pub fn native_view_focused(&self, id: NativeViewId) {
        self.enqueue(move |inner| notify(&inner.callbacks.native_focus, id));
    }

    /// Activates GPUI accessibility tree updates for this hosted window.
    /// Safe to call before or after `PlatformWindow::a11y_init`.
    pub fn activate_a11y(&self) {
        self.enqueue(Inner::activate_a11y);
    }

    /// Deactivates GPUI accessibility tree updates for this hosted window.
    pub fn deactivate_a11y(&self) {
        self.enqueue(Inner::deactivate_a11y);
    }

    /// Dispatches an accessibility action requested by the host onto GPUI's
    /// registered `A11yCallbacks::action`.
    pub fn dispatch_a11y_action(&self, request: accesskit::ActionRequest) {
        self.enqueue(move |inner| {
            if let Some(callbacks) = inner.a11y.borrow().as_ref() {
                (callbacks.action)(request);
            }
        });
    }

    /// Runs an IME edit/query outside App borrows and restores the handler unless
    /// its callback detached the window. The reply is delivered exactly once.
    pub fn with_input_handler<T: 'static>(
        &self,
        edit: impl FnOnce(&mut PlatformInputHandler) -> T + 'static,
        reply: impl FnOnce(Result<T>) + 'static,
    ) {
        self.query(
            move |inner| {
                let mut handler = inner
                    .input_handler
                    .borrow_mut()
                    .take()
                    .ok_or_else(|| anyhow!("no GPUI text input handler"))?;
                let result = edit(&mut handler);
                if !inner.closed.get() && inner.input_handler.borrow().is_none() {
                    inner.input_handler.replace(Some(handler));
                }
                Ok(result)
            },
            reply,
        );
    }
}

impl HasWindowHandle for HostedWindow {
    fn window_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}
impl HasDisplayHandle for HostedWindow {
    fn display_handle(
        &self,
    ) -> std::result::Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl PlatformWindow for HostedWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        self.0.state.borrow().bounds.get_bounds()
    }
    fn window_bounds(&self) -> WindowBounds {
        self.0.state.borrow().bounds
    }
    fn content_size(&self) -> Size<Pixels> {
        self.0.state.borrow().content_size
    }
    fn is_maximized(&self) -> bool {
        matches!(self.window_bounds(), WindowBounds::Maximized(_))
    }
    fn is_fullscreen(&self) -> bool {
        matches!(self.window_bounds(), WindowBounds::Fullscreen(_))
    }
    fn resize(&mut self, size: Size<Pixels>) {
        self.0.command(HostedWindowCommand::Resize(size));
    }
    fn set_cursor_style(&self, style: CursorStyle) -> bool {
        if self.0.cursor.replace(style) != style {
            self.0.command(HostedWindowCommand::SetCursor(style));
        }
        true
    }
    fn scale_factor(&self) -> f32 {
        self.0.state.borrow().scale_factor
    }
    fn appearance(&self) -> WindowAppearance {
        self.0.state.borrow().appearance
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.0.state.borrow().display.clone()
    }
    fn mouse_position(&self) -> Point<Pixels> {
        self.0.state.borrow().mouse_position
    }
    fn modifiers(&self) -> Modifiers {
        self.0.state.borrow().modifiers
    }
    fn capslock(&self) -> Capslock {
        self.0.state.borrow().capslock
    }
    fn is_active(&self) -> bool {
        self.0.state.borrow().active
    }
    fn visibility(&self) -> WindowVisibility {
        self.0.state.borrow().visibility
    }
    fn is_hovered(&self) -> bool {
        self.0.state.borrow().hovered
    }
    fn set_input_handler(&mut self, handler: PlatformInputHandler) {
        self.0.input_handler.replace(Some(handler));
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.input_handler.borrow_mut().take()
    }
    fn set_text_input_configuration(&mut self, configuration: TextInputConfiguration) {
        self.0
            .command(HostedWindowCommand::TextInputConfiguration(configuration));
    }
    fn text_input_state_changed(&self, change: TextInputStateChange) {
        self.0
            .command(HostedWindowCommand::TextInputStateChanged(change));
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.0.command(HostedWindowCommand::ImePosition(bounds));
    }
    fn set_focused_native_view(&self, id: Option<NativeViewId>) {
        self.0.command(HostedWindowCommand::FocusNativeView(id));
    }
    fn prompt(
        &self,
        _: PromptLevel,
        _: &str,
        _: Option<&str>,
        _: &[PromptButton],
    ) -> Option<futures::channel::oneshot::Receiver<usize>> {
        self.0
            .host
            .operation_failed(anyhow!("hosted native prompts are not wired"));
        None
    }
    fn activate(&self) {
        self.0.command(HostedWindowCommand::Activate);
    }
    fn minimize(&self) {
        self.0.command(HostedWindowCommand::Minimize);
    }
    fn zoom(&self) {
        self.0.command(HostedWindowCommand::Zoom);
    }
    fn toggle_fullscreen(&self) {
        self.0.command(HostedWindowCommand::ToggleFullscreen);
    }
    fn start_window_move(&self) {
        self.0.command(HostedWindowCommand::StartWindowMove);
    }
    fn show_window_menu(&self, position: Point<Pixels>) {
        self.0
            .command(HostedWindowCommand::ShowWindowMenu(position));
    }
    fn set_title(&mut self, title: &str) {
        self.0.title.replace(title.to_owned());
        self.0
            .command(HostedWindowCommand::SetTitle(title.to_owned()));
    }
    fn get_title(&self) -> String {
        self.0.title.borrow().clone()
    }
    fn set_background_appearance(&self, appearance: WindowBackgroundAppearance) {
        self.0.background.set(appearance);
        self.0
            .command(HostedWindowCommand::SetBackground(appearance));
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.0.background.get()
    }
    fn request_decorations(&self, decorations: WindowDecorations) {
        self.0
            .command(HostedWindowCommand::Decorations(decorations));
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let weak = Rc::downgrade(&self.0);
        Some(Rc::new(move || {
            if let Some(inner) = weak.upgrade() {
                inner.request_frame();
            }
        }))
    }
    fn schedule_frame(&self) {
        self.0.request_frame();
    }
    fn reserve_frame(&self) -> Option<bool> {
        Some(self.0.reserve())
    }
    fn cancel_frame_reservation(&self) {
        let unused = self.0.reservation.borrow_mut().take();
        drop(unused);
    }
    fn draw_before_commit(&self, scene: &Scene) -> Option<bool> {
        Some(self.0.submit(scene, false))
    }
    fn publish_native_view_hit_test(
        &self,
        hit_test: Rc<dyn Fn(Point<Pixels>) -> Option<NativeViewId>>,
    ) {
        self.0
            .accepted_hit_test
            .replace(Some((self.0.generation.get(), hit_test)));
    }
    fn present_scene(&self, scene: &Scene) -> bool {
        self.0.reserve() && self.0.submit(scene, true)
    }
    fn draw(&self, scene: &Scene) {
        self.present_scene(scene);
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.renderer.borrow().sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }
    fn map_window(&mut self) -> Result<()> {
        bail!("the external host owns hosted window mapping")
    }
    #[cfg(target_os = "windows")]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        panic!("a hosted Chromium window does not expose an HWND; use host operations")
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.callbacks.frame.replace(Some(callback));
    }
    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.callbacks.input.replace(Some(callback));
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.active.replace(Some(callback));
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.0.callbacks.visibility.replace(Some(callback));
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.callbacks.hovered.replace(Some(callback));
    }
    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0
            .callbacks
            .resize
            .replace(Some(Box::new(move |(size, scale)| callback(size, scale))));
    }
    fn on_moved(&self, mut callback: Box<dyn FnMut()>) {
        self.0
            .callbacks
            .moved
            .replace(Some(Box::new(move |()| callback())));
    }
    fn on_display_changed(&self, mut callback: Box<dyn FnMut()>) {
        self.0
            .callbacks
            .display
            .replace(Some(Box::new(move |()| callback())));
    }
    fn on_should_close(&self, mut callback: Box<dyn FnMut() -> bool>) {
        self.0
            .callbacks
            .should_close
            .replace(Some(Box::new(move |()| callback())));
    }
    fn on_hit_test_window_control(
        &self,
        mut callback: Box<dyn FnMut() -> Option<WindowControlArea>>,
    ) {
        self.0
            .callbacks
            .window_control
            .replace(Some(Box::new(move |()| callback())));
    }
    fn on_hit_test_native_view(
        &self,
        callback: Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>,
    ) {
        self.0.callbacks.native_hit.replace(Some(callback));
    }
    fn on_native_view_focused(&self, callback: Box<dyn FnMut(NativeViewId)>) {
        self.0.callbacks.native_focus.replace(Some(callback));
    }
    fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(KeyDownEvent) -> bool>) {
        self.0.callbacks.pre_key.replace(Some(callback));
    }
    fn on_appearance_changed(&self, mut callback: Box<dyn FnMut()>) {
        self.0
            .callbacks
            .appearance
            .replace(Some(Box::new(move |()| callback())));
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.callbacks.close.replace(Some(callback));
    }
    fn a11y_init(&self, callbacks: A11yCallbacks) {
        self.0.a11y.replace(Some(callbacks));
        if self.0.a11y_pending_activate.get() {
            let weak = self.0.weak_self.clone();
            self.0.host.defer(Box::new(move || {
                if let Some(inner) = weak.upgrade()
                    && !inner.closed.get()
                {
                    inner.activate_a11y();
                }
            }));
        }
    }
    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        let scale = self.0.state.borrow().scale_factor;
        let json = serialize_a11y_tree_update(&tree_update, scale);
        self.0.command(HostedWindowCommand::A11yTreeUpdate(json));
    }
}

/// Serializes an AccessKit [`accesskit::TreeUpdate`] into a compact JSON
/// snapshot for external accessibility bridges. Node IDs are encoded as decimal
/// strings so 64-bit hashes survive JSON parsing without precision loss, and
/// node bounds are converted from physical pixels into content-relative DIPs.
pub fn serialize_a11y_tree_update(update: &accesskit::TreeUpdate, scale_factor: f32) -> String {
    use serde_json::{Map, Value, json};

    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        f64::from(scale_factor)
    } else {
        1.0
    };

    let mut nodes = Vec::with_capacity(update.nodes.len());
    for (id, node) in &update.nodes {
        let mut entry = Map::new();
        entry.insert("id".into(), Value::String(id.0.to_string()));
        entry.insert("role".into(), Value::String(format!("{:?}", node.role())));
        if let Some(label) = node.label() {
            entry.insert("label".into(), Value::String(label.to_owned()));
        }
        if let Some(value) = node.value() {
            entry.insert("value".into(), Value::String(value.to_owned()));
        }
        if let Some(description) = node.description() {
            entry.insert("description".into(), Value::String(description.to_owned()));
        }
        if let Some(placeholder) = node.placeholder() {
            entry.insert("placeholder".into(), Value::String(placeholder.to_owned()));
        }
        if let Some(role_desc) = node.role_description() {
            entry.insert(
                "roleDescription".into(),
                Value::String(role_desc.to_owned()),
            );
        }
        if let Some(bounds) = node.bounds() {
            entry.insert(
                "bounds".into(),
                json!([
                    bounds.x0 / scale,
                    bounds.y0 / scale,
                    bounds.width() / scale,
                    bounds.height() / scale,
                ]),
            );
        }
        if !node.children().is_empty() {
            let children: Vec<Value> = node
                .children()
                .iter()
                .map(|child| Value::String(child.0.to_string()))
                .collect();
            entry.insert("children".into(), Value::Array(children));
        }
        if node.supports_action(accesskit::Action::Focus) {
            entry.insert("focusable".into(), Value::Bool(true));
        }
        if node.is_disabled() {
            entry.insert("disabled".into(), Value::Bool(true));
        }
        if let Some(toggled) = node.toggled() {
            entry.insert("toggled".into(), Value::String(format!("{toggled:?}")));
        }
        if let Some(expanded) = node.is_expanded() {
            entry.insert("expanded".into(), Value::Bool(expanded));
        }
        if let Some(selected) = node.is_selected() {
            entry.insert("selected".into(), Value::Bool(selected));
        }
        if node.role() == accesskit::Role::PasswordInput {
            entry.insert("protected".into(), Value::Bool(true));
        }
        if let Some(value) = node.numeric_value() {
            entry.insert("numericValue".into(), json!(value));
        }
        if let Some(value) = node.min_numeric_value() {
            entry.insert("minNumericValue".into(), json!(value));
        }
        if let Some(value) = node.max_numeric_value() {
            entry.insert("maxNumericValue".into(), json!(value));
        }
        if let Some(value) = node.numeric_value_step() {
            entry.insert("numericValueStep".into(), json!(value));
        }
        if let Some(level) = node.level() {
            entry.insert("level".into(), json!(level));
        }
        if let Some(pos) = node.position_in_set() {
            entry.insert("posInSet".into(), json!(pos));
        }
        if let Some(size) = node.size_of_set() {
            entry.insert("setSize".into(), json!(size));
        }
        let mut actions = Vec::new();
        for (action, name) in [
            (accesskit::Action::Click, "click"),
            (accesskit::Action::Focus, "focus"),
            (accesskit::Action::Blur, "blur"),
            (accesskit::Action::SetValue, "setValue"),
            (accesskit::Action::Increment, "increment"),
            (accesskit::Action::Decrement, "decrement"),
        ] {
            if node.supports_action(action) {
                actions.push(Value::String(name.to_owned()));
            }
        }
        if !actions.is_empty() {
            entry.insert("actions".into(), Value::Array(actions));
        }
        nodes.push(Value::Object(entry));
    }

    let root = update
        .tree
        .as_ref()
        .map_or(0u64, |tree| tree.root.0)
        .to_string();
    json!({
        "root": root,
        "focus": update.focus.0.to_string(),
        "nodes": nodes,
    })
    .to_string()
}

/// Decodes a compact JSON action envelope from the host accessibility bridge
/// into an AccessKit [`accesskit::ActionRequest`].
pub fn decode_a11y_action(node_id: u64, action_json: &str) -> Option<accesskit::ActionRequest> {
    let payload: serde_json::Value = serde_json::from_str(action_json).ok()?;
    let (action, data) = match payload["action"].as_str()? {
        "click" => (accesskit::Action::Click, None),
        "focus" => (accesskit::Action::Focus, None),
        "blur" => (accesskit::Action::Blur, None),
        "increment" => (accesskit::Action::Increment, None),
        "decrement" => (accesskit::Action::Decrement, None),
        "setValue" => {
            let value = payload["value"].as_str()?;
            (
                accesskit::Action::SetValue,
                Some(accesskit::ActionData::Value(
                    value.to_owned().into_boxed_str(),
                )),
            )
        }
        _ => return None,
    };
    Some(accesskit::ActionRequest {
        action,
        target_tree: accesskit::TreeId::ROOT,
        target_node: accesskit::NodeId(node_id),
        data,
    })
}
