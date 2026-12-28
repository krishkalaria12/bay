use super::is_macos_version_at_least;
use gpui::{
    BackdropAppearance, Bounds, DrawOrder, LiquidGlassRegion, LiquidGlassStyle, Rgba, ScaledPixels,
};
use objc2::{
    class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSColor, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState,
    NSVisualEffectView, NSWindowOrderingMode,
};
use objc2_core_graphics::CGColor;
use objc2_foundation::{
    NSComparisonResult, NSOperatingSystemVersion, NSPoint, NSRect, NSSize, NSString,
};
use std::{
    cmp::Ordering,
    ffi::{CStr, c_void},
    ptr::{self, NonNull},
    sync::OnceLock,
};

const SPARE_VIEWS: usize = 8;
const SPARE_IDLE_SYNCS: u32 = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GroupKey {
    id: u64,
    alpha: u32,
    clip: [f64; 4],
    run: u32,
}

pub(super) fn liquid_glass_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        is_macos_version_at_least(NSOperatingSystemVersion {
            majorVersion: 26,
            minorVersion: 0,
            patchVersion: 0,
        }) && AnyClass::get(c"NSGlassEffectView").is_some()
    })
}

fn glass_groups_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        liquid_glass_available()
            && AnyClass::get(c"NSGlassEffectContainerView")
                .is_some_and(|class| class.instance_method(sel!(setContentView:)).is_some())
    })
}

pub(super) fn transparent_class(
    name: &'static CStr,
    superclass: &'static AnyClass,
) -> &'static AnyClass {
    let Some(mut builder) = ClassBuilder::new(name, superclass) else {
        return AnyClass::get(name).unwrap_or(superclass);
    };
    unsafe {
        builder.add_method(
            sel!(hitTest:),
            ignore_hit_test as extern "C" fn(_, Sel, NSPoint) -> *mut AnyObject,
        );
    }
    builder.register()
}

extern "C" fn ignore_hit_test(_: &AnyObject, _: Sel, _: NSPoint) -> *mut AnyObject {
    ptr::null_mut()
}

fn glass_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| match AnyClass::get(c"NSGlassEffectView") {
        Some(glass) if liquid_glass_available() => transparent_class(c"GPUILiquidGlassView", glass),
        _ => transparent_class(c"GPUILiquidGlassVibrancyView", class!(NSVisualEffectView)),
    })
}

fn group_class() -> Option<&'static AnyClass> {
    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();
    *CLASS.get_or_init(|| {
        glass_groups_available()
            .then(|| AnyClass::get(c"NSGlassEffectContainerView"))
            .flatten()
            .map(|container| transparent_class(c"GPUILiquidGlassGroupView", container))
    })
}

fn slot_class() -> &'static AnyClass {
    static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
    CLASS.get_or_init(|| transparent_class(c"GPUILiquidGlassSlotView", class!(NSView)))
}

pub(super) trait PoolOps<V, P> {
    fn create(&mut self) -> V;
    fn apply(&mut self, view: &V, placement: &P, previous: Option<&P>);
    fn show(&mut self, view: &V);
    fn hide(&mut self, view: &V);
    fn discard(&mut self, view: V);
}

struct PoolEntry<V, K, P> {
    view: V,
    key: Option<K>,
    applied: Option<P>,
    shown: bool,
    idle_syncs: u32,
}

pub(super) struct Pool<V, K, P> {
    entries: Vec<PoolEntry<V, K, P>>,
}

impl<V, K, P> Default for Pool<V, K, P> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<V: Clone, K: Copy + PartialEq, P: Clone + PartialEq> Pool<V, K, P> {
    pub(super) fn sync(&mut self, wanted: &[(K, P)], ops: &mut impl PoolOps<V, P>) -> Vec<V> {
        let mut used = vec![false; self.entries.len()];
        let mut slots = Vec::with_capacity(wanted.len());
        for (key, _) in wanted {
            let unused_with_key =
                |index: &usize| !used[*index] && self.entries[*index].key.as_ref() == Some(key);
            let bound = (0..self.entries.len())
                .filter(unused_with_key)
                .find(|&index| self.entries[index].shown)
                .or_else(|| (0..self.entries.len()).find(unused_with_key));
            if let Some(index) = bound {
                used[index] = true;
            }
            slots.push(bound);
        }
        for (slot, (_, placement)) in slots.iter_mut().zip(wanted) {
            if slot.is_some() {
                continue;
            }
            let unused = |index: &usize| !used[*index];
            let index = (0..self.entries.len())
                .filter(unused)
                .find(|&index| self.entries[index].applied.as_ref() == Some(placement))
                .or_else(|| (0..self.entries.len()).find(unused))
                .unwrap_or_else(|| {
                    self.entries.push(PoolEntry {
                        view: ops.create(),
                        key: None,
                        applied: None,
                        shown: false,
                        idle_syncs: 0,
                    });
                    used.push(false);
                    self.entries.len() - 1
                });
            used[index] = true;
            *slot = Some(index);
        }
        for (entry, used) in self.entries.iter_mut().zip(&used) {
            if *used {
                continue;
            }
            if entry.shown {
                entry.shown = false;
                entry.idle_syncs = 0;
                ops.hide(&entry.view);
            } else {
                entry.idle_syncs = entry.idle_syncs.saturating_add(1);
            }
        }
        let mut views = Vec::with_capacity(wanted.len());
        for ((key, placement), index) in wanted.iter().zip(slots.into_iter().flatten()) {
            let entry = &mut self.entries[index];
            if entry.applied.as_ref() != Some(placement) {
                ops.apply(&entry.view, placement, entry.applied.as_ref());
                entry.applied = Some(placement.clone());
            }
            if !entry.shown {
                ops.show(&entry.view);
                entry.shown = true;
            }
            entry.key = Some(*key);
            entry.idle_syncs = 0;
            views.push(entry.view.clone());
        }
        let mut spares = 0;
        let mut index = 0;
        while index < self.entries.len() {
            let entry = &self.entries[index];
            if !entry.shown {
                if spares >= SPARE_VIEWS || entry.idle_syncs >= SPARE_IDLE_SYNCS {
                    ops.discard(self.entries.remove(index).view);
                    continue;
                }
                spares += 1;
            }
            index += 1;
        }
        views
    }

    /// Forgets how the hidden views `stale` picks were placed, so that they are placed again when they return.
    pub(super) fn forget_hidden(&mut self, stale: impl Fn(&V, &P) -> bool) {
        for entry in self.entries.iter_mut().filter(|entry| !entry.shown) {
            entry.applied.take_if(|applied| stale(&entry.view, applied));
        }
    }

    pub(super) fn views(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|entry| &entry.view)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.entries.iter().all(|entry| !entry.shown)
    }
}

fn is_finite(region: &LiquidGlassRegion) -> bool {
    let bounds = region.bounds;
    [
        bounds.origin.x,
        bounds.origin.y,
        bounds.size.width,
        bounds.size.height,
        region.corner_radius,
    ]
    .iter()
    .all(|value| value.0.is_finite())
}

fn native_alpha(region: &LiquidGlassRegion) -> f32 {
    if region.alpha.is_finite() {
        region.alpha.clamp(0., 1.)
    } else {
        1.
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GlassPlacement {
    pub(super) frame: [f64; 4],
    pub(super) clip: Option<[f64; 4]>,
    pub(super) corner_radius: f64,
    pub(super) tint: Option<Rgba>,
    pub(super) style: LiquidGlassStyle,
    pub(super) group: Option<GroupKey>,
    pub(super) appearance: Option<BackdropAppearance>,
    pub(super) alpha: f64,
}

impl GlassPlacement {
    fn new(
        region: &LiquidGlassRegion,
        scale_factor: f64,
        gpui_frame: [f64; 4],
        group: Option<GroupKey>,
        appearance: Option<BackdropAppearance>,
    ) -> Self {
        let points = |value: ScaledPixels| f64::from(value) / scale_factor;
        let [gpui_x, gpui_y, _, gpui_height] = gpui_frame;
        let bounds = region.bounds;
        let (x, top) = (points(bounds.origin.x), points(bounds.origin.y));
        let (width, height) = (points(bounds.size.width), points(bounds.size.height));
        let y = gpui_y + gpui_height - top - height;
        let frame = match group {
            Some(GroupKey {
                clip: [clip_x, clip_y, _, _],
                ..
            }) => [gpui_x + x - clip_x, y - clip_y, width, height],
            None => [gpui_x + x, y, width, height],
        };
        let clip = (group.is_none() && region.is_clipped()).then(|| {
            let visible = region.visible_bounds();
            let visible_height = points(visible.size.height);
            [
                points(visible.origin.x) - x,
                top + height - points(visible.origin.y) - visible_height,
                points(visible.size.width),
                visible_height,
            ]
        });
        Self {
            frame,
            clip,
            corner_radius: points(region.corner_radius),
            tint: region.tint,
            style: region.style,
            group,
            appearance,
            alpha: match group {
                Some(_) => 1.,
                None => f64::from(native_alpha(region)),
            },
        }
    }
}

/// A color under glass, in the window's coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
struct BackingPlacement {
    frame: [f64; 4],
    clip: Option<[f64; 4]>,
    corner_radius: f64,
    color: Rgba,
}

#[derive(Default, Debug, PartialEq)]
pub(super) struct GlassLayout {
    regions: Vec<(u64, DrawOrder, GlassPlacement)>,
    groups: Vec<(GroupKey, DrawOrder)>,
    backings: Vec<(u64, DrawOrder, BackingPlacement)>,
}

type AlphaGroup = (u64, u32, [f64; 4]);

fn clip_frame(
    content_mask: Bounds<ScaledPixels>,
    scale_factor: f64,
    [gpui_x, gpui_y, _, gpui_height]: [f64; 4],
) -> [f64; 4] {
    let points = |value: ScaledPixels| f64::from(value) / scale_factor;
    let height = points(content_mask.size.height);
    [
        gpui_x + points(content_mask.origin.x),
        gpui_y + gpui_height - points(content_mask.origin.y) - height,
        points(content_mask.size.width),
        height,
    ]
}

#[derive(Default)]
struct GroupRuns(Vec<(AlphaGroup, u32, Vec<Bounds<ScaledPixels>>)>);

impl GroupRuns {
    fn close_under(&mut self, bounds: &Bounds<ScaledPixels>, group: Option<AlphaGroup>) {
        for (id, run, members) in &mut self.0 {
            if Some(*id) != group && members.iter().any(|member| member.intersects(bounds)) {
                members.clear();
                *run += 1;
            }
        }
    }

    fn join(&mut self, group: AlphaGroup, bounds: Bounds<ScaledPixels>) -> GroupKey {
        let (id, alpha, clip) = group;
        let run = match self.0.iter_mut().find(|(joined, _, _)| *joined == group) {
            Some((_, run, members)) => {
                members.push(bounds);
                *run
            }
            None => {
                self.0.push((group, 0, vec![bounds]));
                0
            }
        };
        GroupKey {
            id,
            alpha,
            clip,
            run,
        }
    }
}

impl GlassLayout {
    pub(super) fn new(
        regions: &[LiquidGlassRegion],
        occluders: impl IntoIterator<Item = (DrawOrder, Bounds<ScaledPixels>)>,
        pages: &[(DrawOrder, Bounds<ScaledPixels>)],
        scale_factor: f64,
        gpui_frame: [f64; 4],
        appearance: Option<BackdropAppearance>,
    ) -> Self {
        let mut layout = Self::with_groups(
            regions,
            occluders,
            scale_factor,
            gpui_frame,
            appearance,
            group_class().is_some(),
        );
        layout.backings = regions
            .iter()
            .filter(|region| is_finite(region))
            .filter_map(|region| {
                let color = region.backing?;
                let placement = GlassPlacement::new(region, scale_factor, gpui_frame, None, None);
                // Under the first page the glass reaches over, which then hides the color.
                let order = pages
                    .iter()
                    .filter(|(_, bounds)| bounds.intersects(&region.visible_bounds()))
                    .map(|(order, _)| *order)
                    .fold(region.order, DrawOrder::min);
                let backing = BackingPlacement {
                    frame: placement.frame,
                    clip: placement.clip,
                    corner_radius: placement.corner_radius,
                    color,
                };
                Some((region.id, order, backing))
            })
            .collect();
        layout
    }

    pub(super) fn with_groups(
        regions: &[LiquidGlassRegion],
        occluders: impl IntoIterator<Item = (DrawOrder, Bounds<ScaledPixels>)>,
        scale_factor: f64,
        gpui_frame: [f64; 4],
        appearance: Option<BackdropAppearance>,
        groups_available: bool,
    ) -> Self {
        let mut layout = Self::default();
        let mut runs = GroupRuns::default();
        let mut occluders = occluders.into_iter().peekable();
        for region in regions.iter().filter(|region| is_finite(region)) {
            while let Some((_, bounds)) = occluders.next_if(|(order, _)| *order < region.order) {
                runs.close_under(&bounds, None);
            }
            let visible = region.visible_bounds();
            let group = region.group_id.filter(|_| groups_available).map(|group| {
                (
                    group,
                    native_alpha(region).to_bits(),
                    clip_frame(region.content_mask, scale_factor, gpui_frame),
                )
            });
            runs.close_under(&visible, group);
            let group = group.map(|group| runs.join(group, visible));
            if let Some(group) = group {
                match layout.groups.iter_mut().find(|(key, _)| *key == group) {
                    Some((_, order)) => *order = (*order).max(region.order),
                    None => layout.groups.push((group, region.order)),
                }
            }
            layout.regions.push((
                region.id,
                region.order,
                GlassPlacement::new(
                    region,
                    scale_factor,
                    gpui_frame,
                    group,
                    region.appearance.or(appearance),
                ),
            ));
        }
        layout
    }

    pub(super) fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    /// The views in the order they stack. A color comes first of those with the same order.
    pub(super) fn units<V: Clone>(
        &self,
        views: &[V],
        containers: &[V],
        backings: &[V],
    ) -> Vec<(DrawOrder, V)> {
        let glass = self
            .regions
            .iter()
            .zip(views)
            .filter(|((_, _, placement), _)| placement.group.is_none())
            .map(|((_, order, _), view)| (*order, view.clone()));
        let mut units = self
            .backings
            .iter()
            .zip(backings)
            .map(|((_, order, _), view)| (*order, view.clone()))
            .chain(glass)
            .chain(
                self.groups
                    .iter()
                    .zip(containers)
                    .map(|((_, order), container)| (*order, container.clone())),
            )
            .collect::<Vec<_>>();
        units.sort_by_key(|(order, _)| *order);
        units
    }
}

#[derive(Default)]
pub(super) struct GlassHost {
    views: Pool<Retained<NSView>, u64, GlassPlacement>,
    groups: Pool<Retained<NSView>, GroupKey, ([f64; 4], f64)>,
    backings: Pool<Retained<NSView>, u64, BackingPlacement>,
    slot_members: Vec<Vec<*const NSView>>,
}

impl GlassHost {
    pub(super) fn sync(
        &mut self,
        layout: &GlassLayout,
        host: &NSView,
        gpui_view: &NSView,
    ) -> Vec<(DrawOrder, Retained<NSView>)> {
        let group_frames = layout
            .groups
            .iter()
            .map(|(group, _)| (*group, (group.clip, f64::from(f32::from_bits(group.alpha)))))
            .collect::<Vec<_>>();
        let containers = self
            .groups
            .sync(&group_frames, &mut GroupOps { host, gpui_view });
        let slots = layout
            .groups
            .iter()
            .zip(&containers)
            .filter_map(|((group, _), container)| {
                let slot: Option<Retained<NSView>> =
                    unsafe { msg_send![&**container, contentView] };
                Some((*group, slot?))
            })
            .collect::<Vec<_>>();
        // A group's container serves another once the group goes. What was hidden in it is there still.
        self.views.forget_hidden(|view, placement| {
            slots
                .iter()
                .any(|(group, slot)| placement.group == Some(*group) && !is_subview(slot, view))
        });
        let wanted = layout
            .regions
            .iter()
            .map(|(id, _, placement)| (*id, *placement))
            .collect::<Vec<_>>();
        let views = self.views.sync(
            &wanted,
            &mut GlassOps {
                host,
                gpui_view,
                slots: &slots,
            },
        );
        let slot_members = slots
            .iter()
            .map(|(group, _)| {
                layout
                    .regions
                    .iter()
                    .zip(&views)
                    .filter(|((_, _, placement), _)| placement.group == Some(*group))
                    .map(|(_, view)| Retained::as_ptr(view))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        if slot_members != self.slot_members {
            for ((_, slot), members) in slots.iter().zip(&slot_members) {
                order_slot(slot, members);
            }
            self.slot_members = slot_members;
        }
        let backings = layout
            .backings
            .iter()
            .map(|(id, _, placement)| (*id, *placement))
            .collect::<Vec<_>>();
        let backings = self
            .backings
            .sync(&backings, &mut BackingOps { host, gpui_view });
        layout.units(&views, &containers, &backings)
    }

    pub(super) fn is_idle(&self) -> bool {
        self.views.is_idle() && self.groups.is_idle() && self.backings.is_idle()
    }

    pub(super) fn owned_views(&self) -> impl Iterator<Item = &Retained<NSView>> {
        self.groups
            .views()
            .chain(self.views.views())
            .chain(self.backings.views())
    }

    pub(super) fn remove(self) {
        for view in self.owned_views() {
            view.removeFromSuperview();
        }
    }
}

fn is_subview(parent: &NSView, view: &NSView) -> bool {
    unsafe { view.superview() }.is_some_and(|superview| ptr::eq(&*superview, parent))
}

fn is_below(host: &NSView, view: &NSView, gpui_view: &NSView) -> bool {
    if !is_subview(host, view) || !is_subview(host, gpui_view) {
        return false;
    }
    for subview in host.subviews().iter() {
        if ptr::eq(&*subview, view) {
            return true;
        }
        if ptr::eq(&*subview, gpui_view) {
            return false;
        }
    }
    false
}

fn order_slot(slot: &NSView, members: &[*const NSView]) {
    let current = slot
        .subviews()
        .iter()
        .map(|view| Retained::as_ptr(&view))
        .collect::<Vec<_>>();
    let in_order = current
        .iter()
        .filter(|view| members.contains(view))
        .eq(members.iter());
    if in_order {
        return;
    }
    let mut ranking = (members, current);
    unsafe {
        slot.sortSubviewsUsingFunction_context(compare_slot_order, (&raw mut ranking).cast());
    }
}

unsafe extern "C-unwind" fn compare_slot_order(
    first: NonNull<NSView>,
    second: NonNull<NSView>,
    ranking: *mut c_void,
) -> NSComparisonResult {
    let (members, current) = unsafe { &*ranking.cast::<(&[*const NSView], Vec<*const NSView>)>() };
    let rank = |view: NonNull<NSView>| {
        let view = view.as_ptr().cast_const();
        match members.iter().position(|member| *member == view) {
            Some(index) => (1, index),
            None => (
                0,
                current
                    .iter()
                    .position(|current| *current == view)
                    .unwrap_or_default(),
            ),
        }
    };
    match rank(first).cmp(&rank(second)) {
        Ordering::Less => NSComparisonResult::Ascending,
        Ordering::Equal => NSComparisonResult::Same,
        Ordering::Greater => NSComparisonResult::Descending,
    }
}

struct GlassOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
    slots: &'a [(GroupKey, Retained<NSView>)],
}

impl PoolOps<Retained<NSView>, GlassPlacement> for GlassOps<'_> {
    fn create(&mut self) -> Retained<NSView> {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let view: Retained<NSView> =
            unsafe { msg_send![msg_send![glass_class(), alloc], initWithFrame: frame] };
        view.setWantsLayer(true);
        view.setHidden(true);
        if let Some(vibrancy) = view.downcast_ref::<NSVisualEffectView>() {
            vibrancy.setMaterial(NSVisualEffectMaterial::Sidebar);
            vibrancy.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
            vibrancy.setState(NSVisualEffectState::FollowsWindowActiveState);
        }
        view
    }

    fn apply(
        &mut self,
        view: &Retained<NSView>,
        placement: &GlassPlacement,
        previous: Option<&GlassPlacement>,
    ) {
        let slot = placement
            .group
            .and_then(|group| self.slots.iter().find(|(id, _)| *id == group));
        let placed = match slot {
            Some((_, slot)) => is_subview(slot, view),
            None => is_below(self.host, view, self.gpui_view),
        };
        if !placed {
            note("add");
            match slot {
                Some((_, slot)) => slot.addSubview(view),
                None => self.host.addSubview_positioned_relativeTo(
                    view,
                    NSWindowOrderingMode::Below,
                    Some(self.gpui_view),
                ),
            }
        }
        if previous.is_none_or(|previous| previous.frame != placement.frame) {
            note("frame");
            view.setFrame(rect(placement.frame));
        }
        if previous.is_none_or(|previous| previous.appearance != placement.appearance) {
            note("appearance");
            view.setAppearance(appearance(placement.appearance).as_deref());
        }
        if previous.is_none_or(|previous| {
            previous.clip != placement.clip || previous.frame != placement.frame
        }) {
            note("clip");
            set_clip(view, placement.clip);
        }
        if previous.is_none_or(|previous| previous.alpha != placement.alpha) {
            note("alpha");
            view.setAlphaValue(placement.alpha);
        }
        if previous.is_none_or(|previous| {
            previous.corner_radius != placement.corner_radius
                || previous.tint != placement.tint
                || previous.style != placement.style
                || previous.frame != placement.frame
        }) {
            note("style");
            style_glass(view, placement);
        }
    }

    fn show(&mut self, view: &Retained<NSView>) {
        note("show");
        view.setHidden(false);
    }

    fn hide(&mut self, view: &Retained<NSView>) {
        note("hide");
        view.setHidden(true);
    }

    fn discard(&mut self, view: Retained<NSView>) {
        view.removeFromSuperview();
    }
}

struct BackingOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
}

impl PoolOps<Retained<NSView>, BackingPlacement> for BackingOps<'_> {
    fn create(&mut self) -> Retained<NSView> {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let view: Retained<NSView> =
            unsafe { msg_send![msg_send![slot_class(), alloc], initWithFrame: frame] };
        view.setWantsLayer(true);
        view.setHidden(true);
        view
    }

    fn apply(
        &mut self,
        view: &Retained<NSView>,
        placement: &BackingPlacement,
        _: Option<&BackingPlacement>,
    ) {
        if !is_below(self.host, view, self.gpui_view) {
            self.host.addSubview_positioned_relativeTo(
                view,
                NSWindowOrderingMode::Below,
                Some(self.gpui_view),
            );
        }
        view.setFrame(rect(placement.frame));
        set_clip(view, placement.clip);
        if let Some(layer) = layer_of(view) {
            unsafe {
                let _: () = msg_send![&*layer, setCornerRadius: placement.corner_radius];
                set_layer_color(&layer, Some(&ns_color(placement.color, false)));
            }
        }
    }

    fn show(&mut self, view: &Retained<NSView>) {
        view.setHidden(false);
    }

    fn hide(&mut self, view: &Retained<NSView>) {
        view.setHidden(true);
    }

    fn discard(&mut self, view: Retained<NSView>) {
        view.removeFromSuperview();
    }
}

struct GroupOps<'a> {
    host: &'a NSView,
    gpui_view: &'a NSView,
}

impl PoolOps<Retained<NSView>, ([f64; 4], f64)> for GroupOps<'_> {
    fn create(&mut self) -> Retained<NSView> {
        let frame = NSRect::new(NSPoint::new(0., 0.), NSSize::new(0., 0.));
        let class = group_class().unwrap_or(slot_class());
        unsafe {
            let container: Retained<NSView> =
                msg_send![msg_send![class, alloc], initWithFrame: frame];
            let slot: Retained<NSView> =
                msg_send![msg_send![slot_class(), alloc], initWithFrame: frame];
            if group_class().is_some() {
                let _: () = msg_send![&*container, setContentView: &*slot];
            }
            container.setWantsLayer(true);
            let _: () = msg_send![&*container, setClipsToBounds: true];
            container.setHidden(true);
            container
        }
    }

    fn apply(
        &mut self,
        container: &Retained<NSView>,
        (frame, alpha): &([f64; 4], f64),
        previous: Option<&([f64; 4], f64)>,
    ) {
        if !is_below(self.host, container, self.gpui_view) {
            note("group add");
            self.host.addSubview_positioned_relativeTo(
                container,
                NSWindowOrderingMode::Below,
                Some(self.gpui_view),
            );
        }
        if previous.is_none_or(|(previous, _)| previous != frame) {
            note("group frame");
            container.setFrame(rect(*frame));
            let slot: Option<Retained<NSView>> = unsafe { msg_send![&**container, contentView] };
            if let Some(slot) = slot {
                slot.setFrame(container.bounds());
            }
        }
        if previous.is_none_or(|(_, previous)| previous != alpha) {
            note("group alpha");
            container.setAlphaValue(*alpha);
        }
    }

    fn show(&mut self, container: &Retained<NSView>) {
        note("group show");
        container.setHidden(false);
    }

    fn hide(&mut self, container: &Retained<NSView>) {
        note("group hide");
        container.setHidden(true);
    }

    fn discard(&mut self, container: Retained<NSView>) {
        container.removeFromSuperview();
    }
}

fn note(_: &'static str) {}

fn rect([x, y, width, height]: [f64; 4]) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}

pub(super) fn appearance(appearance: Option<BackdropAppearance>) -> Option<Retained<NSAppearance>> {
    let name = unsafe {
        match appearance? {
            BackdropAppearance::Light => NSAppearanceNameAqua,
            BackdropAppearance::Dark => NSAppearanceNameDarkAqua,
        }
    };
    NSAppearance::appearanceNamed(name)
}

pub(super) fn ns_color(color: Rgba, display_p3: bool) -> Retained<NSColor> {
    let channel = |value: f32| f64::from(value.clamp(0., 1.));
    let (red, green, blue, alpha) = (
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    );
    if display_p3 {
        NSColor::colorWithDisplayP3Red_green_blue_alpha(red, green, blue, alpha)
    } else {
        NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, alpha)
    }
}

pub(super) unsafe fn set_layer_color(layer: &AnyObject, color: Option<&NSColor>) {
    unsafe {
        let cg_color: *const CGColor = match color {
            Some(color) => msg_send![color, CGColor],
            None => ptr::null(),
        };
        let _: () = msg_send![layer, setBackgroundColor: cg_color];
    }
}

pub(super) unsafe fn new_layer() -> Retained<AnyObject> {
    unsafe { msg_send![class!(CALayer), layer] }
}

fn layer_of(view: &NSView) -> Option<Retained<AnyObject>> {
    unsafe { msg_send![view, layer] }
}

fn set_clip(view: &NSView, clip: Option<[f64; 4]>) {
    let Some(layer) = layer_of(view) else {
        return;
    };
    unsafe {
        match clip {
            Some(clip) => {
                let mask = new_layer();
                let _: () = msg_send![&*mask, setFrame: rect(clip)];
                set_layer_color(&mask, Some(&NSColor::blackColor()));
                let _: () = msg_send![&*layer, setMask: &*mask];
            }
            None => {
                let _: () = msg_send![&*layer, setMask: ptr::null::<AnyObject>()];
            }
        }
    }
}

const TINT_LAYER: &str = "gpui.glass.tint";

fn style_glass(view: &NSView, placement: &GlassPlacement) {
    let responds =
        |selector: Sel| -> bool { unsafe { msg_send![view, respondsToSelector: selector] } };
    let tint = placement.tint.map(|tint| ns_color(tint, false));
    if view.downcast_ref::<NSVisualEffectView>().is_none() {
        unsafe {
            if responds(sel!(setCornerRadius:)) {
                let _: () = msg_send![view, setCornerRadius: placement.corner_radius];
            }
            if responds(sel!(setTintColor:)) {
                let _: () = msg_send![view, setTintColor: tint.as_deref()];
            }
            if responds(sel!(setStyle:)) {
                let style: isize = match placement.style {
                    LiquidGlassStyle::Regular => 0,
                    LiquidGlassStyle::Clear => 1,
                };
                let _: () = msg_send![view, setStyle: style];
            }
        }
        return;
    }
    let Some(layer) = layer_of(view) else {
        return;
    };
    unsafe {
        let _: () = msg_send![&*layer, setCornerRadius: placement.corner_radius];
        let _: () = msg_send![&*layer, setCornerCurve: &*NSString::from_str("continuous")];
        let _: () = msg_send![&*layer, setMasksToBounds: Bool::new(placement.corner_radius > 0.)];
        let name = NSString::from_str(TINT_LAYER);
        let sublayers: Option<Retained<objc2_foundation::NSArray<AnyObject>>> =
            msg_send![&*layer, sublayers];
        let existing = sublayers.and_then(|sublayers| {
            sublayers.iter().find(|sublayer| {
                let sublayer_name: Option<Retained<NSString>> = msg_send![&**sublayer, name];
                sublayer_name.is_some_and(|sublayer_name| sublayer_name.isEqualToString(&name))
            })
        });
        let tint_layer = match existing {
            Some(existing) => existing,
            None => {
                let tint_layer = new_layer();
                let _: () = msg_send![&*tint_layer, setName: &*name];
                let _: () = msg_send![&*layer, addSublayer: &*tint_layer];
                tint_layer
            }
        };
        let [_, _, width, height] = placement.frame;
        let _: () = msg_send![&*tint_layer, setFrame: rect([0., 0., width, height])];
        set_layer_color(&tint_layer, tint.as_deref());
    }
}

pub(super) fn with_disabled_actions<R>(f: impl FnOnce() -> R) -> R {
    unsafe {
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: Bool::YES];
    }
    let result = f();
    unsafe {
        let _: () = msg_send![class!(CATransaction), commit];
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Ops {
        made: u32,
        applied: Vec<(u32, u32)>,
    }

    impl PoolOps<u32, u32> for Ops {
        fn create(&mut self) -> u32 {
            self.made += 1;
            self.made
        }
        fn apply(&mut self, view: &u32, placement: &u32, _: Option<&u32>) {
            self.applied.push((*view, *placement));
        }
        fn show(&mut self, _: &u32) {}
        fn hide(&mut self, _: &u32) {}
        fn discard(&mut self, _: u32) {}
    }

    #[test]
    fn a_hidden_view_whose_place_went_is_placed_again() {
        let mut pool = Pool::<u32, u32, u32>::default();
        let mut ops = Ops::default();
        pool.sync(&[(1, 7), (2, 8)], &mut ops);
        pool.sync(&[(2, 8)], &mut ops);
        pool.sync(&[(1, 7), (2, 8)], &mut ops);
        assert_eq!(ops.applied, [(1, 7), (2, 8)], "its place is still there");

        pool.sync(&[(2, 8)], &mut ops);
        pool.forget_hidden(|_, _| true);
        pool.sync(&[(1, 7), (2, 8)], &mut ops);
        assert_eq!(ops.applied, [(1, 7), (2, 8), (1, 7)]);
    }
}
