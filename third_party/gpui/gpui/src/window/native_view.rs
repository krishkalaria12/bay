use crate::{Action, KeyBinding, KeyDownEvent, PlatformInput};
use crate::{
    AnyWindowHandle, App, Bounds, ContentMask, Corners, Element, ElementId, FocusHandle, FocusId,
    Focusable, GlobalElementId, Hitbox, HitboxBehavior, HitboxId, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, PaintNativeView, ParentElement, Pixels, Point,
    ScaledPixels, Style, Styled, Window, div, px, scene::PaintTransform,
};
use anyhow::{Context as _, Result};
use gpui_util::collections::FxHashSet;
use std::{
    any::{Any, TypeId},
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::NonNull,
    rc::{Rc, Weak},
};

/// Identifies a [`NativeView`] within its window.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct NativeViewId(u64);

impl NativeViewId {
    pub(crate) const LIQUID_GLASS: Self = Self(u64::MAX);
}

/// A view owned by the platform's UI toolkit, shown inside a GPUI window.
///
/// Toolkit views use [`NativeView::new`], which currently accepts an `NSView`
/// on macOS. Compositor-owned pages use [`NativeView::with_attachment`] with
/// a host registration lease instead of an OS view pointer.
///
/// The view is composited beneath the window's GPUI content and shows through
/// wherever this handle is used as an element, so elements painted after it
/// cover it like they would cover any other element. The view is treated as
/// opaque.
///
/// Inside [`Window::with_transform_xy`], or an element styled with `scale` or
/// `scale_xy`, the view keeps its layout size and is scaled along each axis as
/// a whole about its center, so its content isn't laid out again while the
/// transform animates. A view is never turned: inside `rotate`, it stays
/// upright like an image, scaled by how much the transform stretches each of
/// its axes and centered where the transform moves its center, so a parent's
/// uneven scale under a turn doesn't shear it. Its frame, its hitbox and what
/// the renderer erases for it are then the same rectangle. Inside element
/// opacity, the view fades with its element. A fading view shows what is
/// behind the window's content, such as a native view beneath it, rather than
/// what the window painted beneath it.
///
/// A pinch over the view reaches the elements that hold it, which hear it
/// with [`InteractiveElement::on_pinch`], and not the elements behind it.
///
/// Mouse input over the view goes to the view, and to nothing behind it,
/// wherever the view would be hovered as an element: wherever no element
/// painted after it blocks the mouse, as one that calls
/// [`occlude`](InteractiveElement::occlude) or
/// [`block_mouse_except_scroll`](InteractiveElement::block_mouse_except_scroll)
/// does. An element over the view that doesn't block the mouse is told of a
/// mouse press there before the view is, and keeps the press, and the drag and
/// release that follow it, by stopping its propagation or preventing its
/// default. Otherwise it shares the press with the view, as it would with an
/// element behind it. It hears no mouse moves or scrolling over the view. The
/// window's own content is still told of a mouse press on the view, as a press
/// outside every element behind it. An element behind the view hears
/// no mouse moves while the pointer is over it, so follow a drag that can cross
/// the view with `on_drag_move`, or with an element in front of the view.
///
/// The view takes keyboard input directly from the platform while its
/// [`FocusHandle`] is focused, which a click on the view does, as can an
/// assistive technology such as VoiceOver moving its cursor into the view.
/// A key the view doesn't use is then dispatched from the view's element like
/// any other key press, so key bindings apply to what the view leaves.
///
/// The view is a tab stop. Tab goes through what it holds first, and then to
/// the tab stop after it, as Shift-Tab does to the one before.
///
/// Two kinds of key reach key bindings before the view. Bindings for actions
/// passed to [`reserve_action`](Self::reserve_action) apply first, and their
/// keys never reach the view. A key held with Command or Control is offered to
/// the view as a key equivalent, which is how a web view takes it; a view that
/// only takes such keys as ordinary key presses, as AppKit's text views do,
/// gets one after key bindings have had it.
///
/// The view may take a moment to leave a key, so the keys of any other
/// multi-key binding can reach the view when they are typed quickly.
///
/// The view stays attached to the window it was created in, hidden when it
/// isn't painted, until the last clone of this handle is dropped. Painted more
/// than once in a frame, it shows only where it was painted first. It shows
/// nothing as an element of any other window, so showing the same platform
/// view in another window takes dropping this handle and creating one there.
#[derive(Clone)]
pub struct NativeView(Rc<NativeViewState>);

pub(crate) struct NativeViewState {
    id: NativeViewId,
    window: AnyWindowHandle,
    focus_handle: FocusHandle,
    background: Cell<Hsla>,
    /// The hitbox of the occurrence that shows the view, which is the one
    /// painted first in a frame that paints the view more than once.
    shown_hitbox: Cell<Option<HitboxId>>,
    corner_radii: Cell<Corners<Pixels>>,
    /// The hitbox of the element that holds the shown occurrence, which a
    /// position in a rounded corner sees through along with the view.
    holder_hitbox: Cell<Option<HitboxId>>,
    reserved_actions: RefCell<FxHashSet<TypeId>>,
    _attachment: Box<dyn Any>,
}

/// Immutable hit geometry for the last compositor-accepted hosted generation.
/// Live NativeViewState may already reflect app changes whose draw is backpressured.
pub(super) struct NativeViewHitSnapshot {
    hitboxes: Vec<Hitbox>,
    views: Vec<(PaintNativeView, Option<HitboxId>)>,
    scale_factor: f32,
    interface_scale: f32,
}

impl NativeViewHitSnapshot {
    pub(super) fn capture(window: &Window) -> Self {
        let views: Vec<_> = window
            .next_frame
            .scene
            .attached_native_views()
            .map(|placement| {
                let holder = window
                    .native_views
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|state| state.id == placement.id)
                    .and_then(|state| state.holder_hitbox.get());
                (*placement, holder)
            })
            .collect();
        let hitboxes = if views.is_empty() {
            Vec::new()
        } else {
            window.next_frame.hitboxes.clone()
        };
        Self {
            hitboxes,
            views,
            scale_factor: window.scale_factor(),
            interface_scale: window.interface_scale(),
        }
    }

    pub(super) fn hit_test(&self, position: Point<Pixels>) -> Option<NativeViewId> {
        let position = position / self.interface_scale;
        let mut see_through = None;
        for hitbox in self.hitboxes.iter().rev() {
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            if !bounds.contains(&position) {
                continue;
            }
            let Some((view, holder)) = self
                .views
                .iter()
                .find(|(view, _)| view.hitbox_id == hitbox.id)
            else {
                if see_through == Some(hitbox.id) || !blocks_native_view(hitbox) {
                    continue;
                }
                return None;
            };
            let frame = to_logical(view.bounds, self.scale_factor);
            let radii = view
                .corner_radii
                .map(|radius| px(radius.0 / self.scale_factor));
            if rounded_bounds_contain(frame, radii, position) {
                return Some(view.id);
            }
            see_through = *holder;
        }
        None
    }
}

impl NativeViewState {
    pub(super) fn id(&self) -> NativeViewId {
        self.id
    }
}

impl NativeView {
    /// Attaches a platform view to the window.
    ///
    /// # Errors
    ///
    /// Fails on platforms that cannot composite native views, which is every
    /// platform but macOS for now.
    ///
    /// # Safety
    ///
    /// `view` must point to a live view of the kind the window's platform
    /// embeds, which is an `NSView` on macOS, and that view must not be in
    /// another view hierarchy.
    ///
    /// GPUI retains the view and puts it inside a view of its own, until the
    /// last clone of the returned handle is dropped. Until then GPUI decides the
    /// view's frame, whether it is hidden, and its order among the window's other
    /// views, so the caller must leave those alone and must not move the view to
    /// another superview.
    pub unsafe fn new(view: NonNull<c_void>, window: &mut Window, cx: &mut App) -> Result<Self> {
        let id = NativeViewId(window.next_native_view_id);
        // SAFETY: The caller upholds the platform's requirements for `view`.
        let attachment = unsafe { window.platform_window.attach_native_view(id, view) }
            .context("this platform cannot show native views")?;
        Self::with_attachment(window, cx, |_| Ok(attachment))
    }

    /// Registers a host-owned page with a typed attachment lease, without a native pointer.
    /// The factory associates the window-local ID with the host's page lease. The returned
    /// attachment is retained while the handle or an accepted hosted frame still uses it.
    pub fn with_attachment(
        window: &mut Window,
        cx: &mut App,
        attach: impl FnOnce(NativeViewId) -> Result<Box<dyn Any>>,
    ) -> Result<Self> {
        let id = NativeViewId(window.next_native_view_id);
        let attachment = attach(id)?;
        window.next_native_view_id += 1;
        let state = Rc::new(NativeViewState {
            id,
            window: window.handle,
            focus_handle: cx.focus_handle().tab_stop(true),
            background: Cell::new(Hsla::transparent_black()),
            shown_hitbox: Cell::new(None),
            corner_radii: Cell::new(Corners::default()),
            holder_hitbox: Cell::new(None),
            reserved_actions: RefCell::default(),
            _attachment: attachment,
        });
        window.native_views.push(Rc::downgrade(&state));
        Ok(Self(state))
    }
}

impl NativeView {
    #[allow(missing_docs)]
    pub fn id(&self) -> NativeViewId {
        self.0.id
    }

    /// Let a previously laid-out view resume painting ahead of the next scene.
    pub fn prepare_to_show(&self, cx: &mut App) {
        let _ = self.0.window.update(cx, |_, window, _| {
            window.platform_window.prepare_native_view(self.0.id);
            // Schedule placement without invalidating unrelated cached views.
            window.invalidator.set_dirty(true);
        });
    }

    /// Moves focus on from the view, for a host whose page says that Tab has gone
    /// through what it holds, or Shift-Tab (`backwards`). A platform view says
    /// so to the window itself.
    pub fn tab_out(&self, backwards: bool, cx: &mut App) {
        let id = self.0.id;
        let _ = self.0.window.update(cx, |_, window, cx| {
            window.tab_out_of_native_view(id, backwards, cx)
        });
    }

    /// Sets the color shown where the view has not caught up with its element.
    ///
    /// The platform moves the view through its own compositor, so for a frame
    /// or two after its element moves or resizes, part of the element can be
    /// uncovered. A color close to the view's own background hides that. A
    /// window showing several native views uses the color of the one painted
    /// last.
    pub fn set_background(&self, color: impl Into<Hsla>, cx: &mut App) {
        let color = color.into();
        if self.0.background.replace(color) == color {
            return;
        }
        // The color is part of what the element paints.
        let window = self.0.window;
        cx.defer(move |cx| {
            window.update(cx, |_, window, _| window.refresh()).ok();
        });
    }

    /// The view as an element the keyboard can't reach, for one drawn out of sight.
    pub fn without_focus(self) -> impl IntoElement {
        div().size_full().child(NativeViewElement(self))
    }

    /// Makes key bindings for `A` apply before the view sees the key.
    ///
    /// The view otherwise sees every key first and can keep any of them, so
    /// this is for the few bindings that must work whatever the view shows.
    /// The view never sees a key that such a binding starts with, even when the
    /// rest of the binding's keys don't follow.
    pub fn reserve_action<A: Action>(&self) {
        self.0
            .reserved_actions
            .borrow_mut()
            .insert(TypeId::of::<A>());
    }
}

impl Focusable for NativeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.0.focus_handle.clone()
    }
}

impl IntoElement for NativeView {
    type Element = crate::Div;

    fn into_element(self) -> Self::Element {
        div()
            .track_focus(&self.0.focus_handle)
            .size_full()
            .child(NativeViewElement(self))
    }
}

struct NativeViewElement(NativeView);

impl Element for NativeViewElement {
    type RequestLayoutState = ();
    /// `None` in a window other than the one the view is attached to.
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = crate::relative(1.).into();
        style.size.height = crate::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Option<Hitbox> {
        let state = &self.0.0;
        if state.window != window.handle {
            return None;
        }
        // The view is only where it is painted first, so a later occurrence
        // must not keep mouse input from what is behind it. It still has a
        // hitbox, which becomes the view's if a frame reuses this occurrence
        // after the first one has gone. An occurrence that is clipped away
        // paints nothing, and doesn't count as the first.
        let is_visible = !bounds.intersect(&window.content_mask().bounds).is_empty();
        let is_shown_elsewhere = state.shown_hitbox.get().is_some_and(|shown| {
            window
                .next_frame
                .hitboxes
                .iter()
                .any(|hitbox| hitbox.id == shown)
        });
        let shows_view = is_visible && !is_shown_elsewhere;
        let behavior = if shows_view {
            HitboxBehavior::BlockMouse
        } else {
            HitboxBehavior::Normal
        };
        let holder = window.next_frame.hitboxes.last().cloned();
        let mut hitbox = window.insert_hitbox(bounds, behavior);
        // Both hitboxes are in window space, transformed alike.
        let holder = holder
            .filter(|holder| holder.bounds == hitbox.bounds)
            .map(|holder| holder.id);
        if let Some(transform) = window.next_frame.scene.paint_transform() {
            let scale_factor = window.scale_factor();
            let upright = upright_bounds(&transform, bounds.scale(scale_factor));
            hitbox.bounds = to_logical(upright, scale_factor);
            if let Some(inserted) = window.next_frame.hitboxes.last_mut() {
                inserted.bounds = hitbox.bounds;
            }
        }
        if shows_view {
            state.shown_hitbox.set(Some(hitbox.id));
            state.holder_hitbox.set(holder);
        }
        Some(hitbox)
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        _cx: &mut App,
    ) {
        let Some(hitbox) = hitbox else {
            return;
        };
        let id = self.0.0.id;
        // The view keeps its layout size, so the platform scales it as a
        // whole instead of laying out its content again each frame.
        let unscaled = crate::point(1., 1.);
        let (bounds, layout_size, scale, axis_scale) =
            match window.next_frame.scene.paint_transform() {
                Some(transform) => {
                    let layout = window.snap_bounds(bounds);
                    let scales = transform.scale();
                    let (scale, axis_scale) = if transform.is_uniform() {
                        (scales.x, unscaled)
                    } else {
                        (1., scales)
                    };
                    (
                        upright_bounds(&transform, layout),
                        layout.size,
                        scale,
                        axis_scale,
                    )
                }
                None => {
                    let bounds = window.snap_bounds(hitbox.bounds);
                    (bounds, bounds.size, 1., unscaled)
                }
            };
        let content_mask = ContentMask {
            bounds: window.cover_bounds(hitbox.content_mask.bounds),
        };
        let opacity = window.element_opacity();
        // The platform rounds the view; what was painted under its corners stays.
        let painted_scale = window.scale_factor() * scale * axis_scale.x.min(axis_scale.y);
        let corner_radii = self
            .0
            .0
            .corner_radii
            .get()
            .map(|radius| radius.scale(painted_scale));
        window.next_frame.scene.insert_primitive(PaintNativeView {
            order: 0,
            id,
            hitbox_id: hitbox.id,
            bounds,
            content_mask,
            background: self.0.0.background.get(),
            layout_size,
            scale,
            axis_scale,
            opacity: if opacity.is_nan() {
                1.
            } else {
                opacity.clamp(0., 1.)
            },
            corner_radii,
        });
    }
}

impl Window {
    /// Tells the platform which native view, if any, the focused handle belongs to.
    pub(super) fn sync_native_view_focus(&mut self) {
        self.native_views.retain(|view| view.strong_count() > 0);
        if self.native_views.is_empty() {
            return;
        }
        let focused = self
            .focus
            .and_then(|focus| self.native_view_for_focus(focus));
        self.platform_window.set_focused_native_view(focused);
    }

    /// Ends an unfinished composition in the window's own content when keyboard
    /// input is about to move to a native view.
    ///
    /// The platform also asks for this as its own view loses keyboard input, but
    /// that request needs the app, which is already borrowed when focus is moved
    /// from inside an update. The entity being updated may also be the one that
    /// holds the composition, so this waits for the update to end.
    pub(super) fn end_composition_before_focusing_native_view(
        &mut self,
        focus: FocusId,
        cx: &mut App,
    ) {
        if self.native_view_for_focus(focus).is_none() {
            return;
        }
        self.defer(cx, |window, cx| {
            if let Some(mut input_handler) = window.platform_window.take_input_handler() {
                input_handler.unmark_text_during_update(window, cx);
                window.platform_window.set_input_handler(input_handler);
            }
        });
    }

    fn native_view_for_focus(&self, focus: FocusId) -> Option<NativeViewId> {
        self.native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| view.focus_handle.id == focus)
            .map(|view| view.id)
    }

    /// The native view that a mouse event at this position reaches, which is
    /// the one whose hitbox is hovered there, as [`Hitbox::is_hovered`] has it:
    /// only an element above it that blocks the mouse covers it. A native
    /// view's rounded corners are see-through, so a position in one reaches
    /// whatever is beneath the view and the element that holds it.
    pub(super) fn hit_test_native_view(&self, position: Point<Pixels>) -> Option<NativeViewId> {
        if let Some(snapshot) = &self.accepted_native_hit_test {
            return snapshot.hit_test(position);
        }
        let position = position / self.interface_scale;
        let mut see_through: Option<HitboxId> = None;
        for hitbox in self.rendered_frame.hitboxes.iter().rev() {
            let bounds = hitbox.bounds.intersect(&hitbox.content_mask.bounds);
            if !bounds.contains(&position) {
                continue;
            }
            let native_view = self
                .rendered_frame
                .scene
                .attached_native_views()
                .find(|native_view| native_view.hitbox_id == hitbox.id);
            let Some(native_view) = native_view else {
                if see_through == Some(hitbox.id) || !blocks_native_view(hitbox) {
                    continue;
                }
                return None;
            };
            let state = self
                .native_views
                .iter()
                .filter_map(Weak::upgrade)
                .find(|view| view.id == native_view.id);
            let radii = state
                .as_ref()
                .map(|state| state.corner_radii.get())
                .unwrap_or_default();
            let contains = if native_view.is_transformed() {
                let (frame, position) = untransformed(native_view, self.scale_factor(), position);
                rounded_bounds_contain(frame, radii, position)
            } else {
                rounded_bounds_contain(hitbox.bounds, radii, position)
            };
            if contains {
                return Some(native_view.id);
            }
            see_through = state.and_then(|state| state.holder_hitbox.get());
        }
        None
    }

    /// Dispatches a key press that the focused native view has not seen yet, if
    /// it continues a pending binding or is bound to an action the view reserved.
    pub(super) fn dispatch_key_down_before_native_view(
        &mut self,
        event: KeyDownEvent,
        cx: &mut App,
    ) -> bool {
        let Some(view) = self
            .native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| Some(view.focus_handle.id) == self.focus)
        else {
            return false;
        };
        let node_id = self.focus_node_id_in_rendered_frame(self.focus);
        let dispatch_path = self.rendered_frame.dispatch_tree.dispatch_path(node_id);
        let dispatch_tree = &self.rendered_frame.dispatch_tree;
        let pending = self.pending_input_keystrokes();
        let is_pending = pending.is_some();
        let continues_pending = pending.is_some_and(|pending| {
            let mut input = pending.to_vec();
            input.push(event.keystroke.clone());
            let (bindings, is_pending, _) =
                dispatch_tree.bindings_for_input(&input, &dispatch_path);
            is_pending || !bindings.is_empty()
        });
        let is_reserved = !continues_pending && {
            let input = std::slice::from_ref(&event.keystroke);
            let (bindings, _, context_stack) =
                dispatch_tree.bindings_for_input(input, &dispatch_path);
            let reserved_actions = view.reserved_actions.borrow();
            let is_reserved = |binding: &KeyBinding| {
                reserved_actions.contains(&binding.action.as_any().type_id())
            };
            // The first key of a longer binding is reserved too, or the view
            // could keep that key and the binding would never begin.
            bindings.first().is_some_and(is_reserved)
                || dispatch_tree
                    .possible_next_bindings_for_input(input, &context_stack)
                    .iter()
                    .any(is_reserved)
        };
        if is_pending && !continues_pending {
            // The pending binding ends here, as it would in the window's own
            // content. Left pending, it would be completed by a later key even
            // after the view had used this one.
            self.flush_pending_input(cx);
        }
        if !continues_pending && !is_reserved {
            // The key is left for the view like any other. Dispatching it here
            // as well would dispatch it twice when the view then leaves it.
            return false;
        }
        // The key is GPUI's whether or not anything acts on it. Leaving it to
        // the view as well would have it dispatched again when the view left it.
        self.dispatch_event(PlatformInput::KeyDown(event), cx);
        true
    }

    /// Focuses the handle of a native view that the platform gave keyboard input to.
    pub(super) fn focus_native_view(&mut self, id: NativeViewId, cx: &mut App) {
        let view = self
            .native_views
            .iter()
            .filter_map(Weak::upgrade)
            .find(|view| view.id == id);
        if let Some(view) = view {
            self.focus(&view.focus_handle, cx);
        }
    }

    /// Moves focus to the tab stop after the view, or before it, once Tab has
    /// gone through what the view holds. Focus that has moved on stays there.
    pub(super) fn tab_out_of_native_view(
        &mut self,
        id: NativeViewId,
        backwards: bool,
        cx: &mut App,
    ) {
        let focused = self
            .native_views
            .iter()
            .filter_map(Weak::upgrade)
            .any(|view| view.id == id && view.focus_handle.is_focused(self));
        if !focused {
            return;
        }
        if backwards {
            self.focus_prev(cx);
        } else {
            self.focus_next(cx);
        }
    }

    #[allow(missing_docs)]
    pub fn set_native_view_corner_radius(
        &self,
        view: &NativeView,
        radii: impl Into<crate::Corners<Pixels>>,
    ) {
        if view.0.window == self.handle {
            let radii = radii.into().map(|radius| (*radius).max(Pixels::ZERO));
            view.0.corner_radii.set(radii);
            self.platform_window
                .set_native_view_corner_radius(view.0.id, radii);
        }
    }
}

/// Where a native view shows under `transform`: `bounds` scaled by how much
/// the transform stretches each of its axes, about where the transform moves
/// its center, and never turned.
///
/// A matrix that turns, or that shears because an uneven scale is applied
/// after a turn, leaves the view upright with only the length each of its
/// axes is stretched to, so its frame, its hitbox and the rect the renderer
/// erases for it stay the same axis-aligned rectangle.
fn upright_bounds(
    transform: &PaintTransform,
    bounds: Bounds<ScaledPixels>,
) -> Bounds<ScaledPixels> {
    let center = transform.point(bounds.center());
    let scale = transform.scale();
    let size = crate::size(
        ScaledPixels(bounds.size.width.0 * scale.x),
        ScaledPixels(bounds.size.height.0 * scale.y),
    );
    Bounds {
        origin: crate::point(center.x - size.width / 2., center.y - size.height / 2.),
        size,
    }
}

fn to_logical(bounds: Bounds<ScaledPixels>, scale_factor: f32) -> Bounds<Pixels> {
    Bounds {
        origin: crate::point(
            px(bounds.origin.x.0 / scale_factor),
            px(bounds.origin.y.0 / scale_factor),
        ),
        size: crate::size(
            px(bounds.size.width.0 / scale_factor),
            px(bounds.size.height.0 / scale_factor),
        ),
    }
}

/// The frame a scaled native view is laid out in, in logical pixels, and
/// `position` moved back by the view's scale into that frame.
fn untransformed(
    native_view: &PaintNativeView,
    scale_factor: f32,
    position: Point<Pixels>,
) -> (Bounds<Pixels>, Point<Pixels>) {
    let center = native_view.bounds.center();
    let center = Point::new(center.x.0 / scale_factor, center.y.0 / scale_factor);
    let size = crate::size(
        px(native_view.layout_size.width.0 / scale_factor),
        px(native_view.layout_size.height.0 / scale_factor),
    );
    let frame = Bounds {
        origin: crate::point(
            px(center.x) - size.width / 2.,
            px(center.y) - size.height / 2.,
        ),
        size,
    };
    let scales = native_view.scales();
    let (scale_x, scale_y) = (scales.x.max(f32::EPSILON), scales.y.max(f32::EPSILON));
    let position = crate::point(
        px(center.x + (position.x.0 - center.x) / scale_x),
        px(center.y + (position.y.0 - center.y) / scale_y),
    );
    (frame, position)
}

/// Whether `hitbox`, above a native view, keeps the mouse from the view, as it
/// keeps hover from every element behind it.
fn blocks_native_view(hitbox: &Hitbox) -> bool {
    hitbox.pointer_events_enabled && hitbox.behavior != HitboxBehavior::Normal
}

fn rounded_bounds_contain(
    bounds: Bounds<Pixels>,
    radii: Corners<Pixels>,
    position: Point<Pixels>,
) -> bool {
    if !bounds.contains(&position) {
        return false;
    }
    let (left, top) = (bounds.origin.x.0, bounds.origin.y.0);
    let (right, bottom) = (left + bounds.size.width.0, top + bounds.size.height.0);
    let limit = bounds.size.width.0.min(bounds.size.height.0) / 2.;
    let radius = |corner: Pixels| corner.0.max(0.).min(limit);
    let (x, y) = (position.x.0, position.y.0);
    [
        (radius(radii.top_left), [left, top], [-1., -1.]),
        (radius(radii.top_right), [right, top], [1., -1.]),
        (radius(radii.bottom_right), [right, bottom], [1., 1.]),
        (radius(radii.bottom_left), [left, bottom], [-1., 1.]),
    ]
    .into_iter()
    .all(|(radius, [corner_x, corner_y], [side_x, side_y])| {
        let (dx, dy) = (
            x - (corner_x - side_x * radius),
            y - (corner_y - side_y * radius),
        );
        dx * side_x <= 0. || dy * side_y <= 0. || dx * dx + dy * dy <= radius * radius
    })
}
