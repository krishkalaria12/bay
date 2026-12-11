use crate::{Bounds, ScaledPixels, scene::PrimitiveKind};
use std::cmp::{self, Ordering};

/// Maximum entries per page. Eight lanes of each coordinate fit in two 16-byte
/// aligned vectors for 32-bit coordinates.
const PAGE_CAPACITY: usize = 8;

/// When a full page receives a ninth entry, this many entries stay in the
/// original page and the rest move to a new sibling page.
const SPLIT_LEFT_LEN: usize = 4;

/// Bounds are stored in separate trees by size relative to everything inserted
/// so far, so that large bounds don't inflate the pages holding small ones.
const TIER_COUNT: usize = 3;
const LARGE_TIER_MIN_FRACTION: f32 = 0.25;
const MEDIUM_TIER_MIN_FRACTION: f32 = 0.0625;

/// Maps between `f32` bits and integers ordered exactly like
/// [`f32::total_cmp`], which `ScaledPixels` uses for its ordering. The mapping
/// is its own inverse.
///
/// As `i32`, negative floats already sort below non-negative ones, but in
/// reverse order; flipping their low 31 bits corrects that.
///
/// If `ScaledPixels` stops ordering by `total_cmp`, this must change with it,
/// or the tree's intersections will disagree with [`Bounds::intersects`].
#[inline]
fn total_order_bits(bits: i32) -> i32 {
    bits ^ (((bits >> 31) as u32 >> 1) as i32)
}

#[inline]
fn encode_scaled_pixels(value: ScaledPixels) -> i32 {
    total_order_bits(value.0.to_bits() as i32)
}

#[inline]
fn decode_scaled_pixels(key: i32) -> f32 {
    f32::from_bits(total_order_bits(key) as u32)
}

fn clamped_extent(min: f32, max: f32) -> f32 {
    let extent = max - min;
    if extent > 0.0 { extent } else { 0.0 }
}

/// The approximate length from `min` to `max`, or zero if `max` isn't greater.
/// Only used to decide where bounds are stored.
fn heuristic_extent(min: i32, max: i32) -> f32 {
    clamped_extent(decode_scaled_pixels(min), decode_scaled_pixels(max))
}

/// The approximate midpoint of `min` and `max`. Only used to decide where
/// bounds are stored.
fn heuristic_center(min: i32, max: i32) -> f32 {
    decode_scaled_pixels(min) * 0.5 + decode_scaled_pixels(max) * 0.5
}

/// A spatial tree optimized for finding the maximum key among intersecting bounds.
///
/// This is a paged R-tree specifically designed for assigning z-order to
/// overlapping UI elements. Each bounds has an ordering and a kind; bounds
/// sharing an ordering are drawn in the order of their kinds.
///
/// Every page stores its entries' bounds in structure-of-arrays lanes along with
/// their keys sorted ascending, so searches can scan from the highest key down and
/// stop as soon as no remaining entry can improve on the best match. Within each
/// size tier, all leaf pages are at the same depth.
///
/// Bounds that can never affect a future query result are not stored: a new
/// bounds contained in an intersecting bounds with an equal or greater key is
/// dropped, and a stored bounds contained in a new bounds with an equal or greater
/// key is overwritten by it.
///
/// Tiers, split axes and subtree choice only affect speed, never orderings.
/// Search pruning requires each internal slot's key to equal its child's
/// maximum key exactly, though its bounds may be looser.
#[derive(Debug, Default)]
pub(crate) struct BoundsTree {
    /// From largest to smallest bounds.
    tiers: [PageTree; TIER_COUNT],
    /// The union of every stored bounds.
    scene_bounds: Option<NodeBounds>,
    /// The bounds and key of a stored bounds with the greatest key, which answers
    /// any query that intersects it without searching.
    max_leaf: Option<(NodeBounds, Key)>,
    /// Reusable stack of the internal pages and slots visited while inserting.
    insert_path: Vec<PathStep>,
    /// Reusable stack of internal page indices and their max keys for searching.
    search_stack: Vec<(usize, Key)>,
}

#[derive(Debug, Default)]
struct PageTree {
    leaf_pages: Vec<LeafPage>,
    internal_pages: Vec<InternalPage>,
    root: Option<NodeId>,
    /// The union of every bounds in this tree, valid when `root` is set.
    root_bounds: NodeBounds,
    /// The greatest key in this tree, valid when `root` is set.
    root_max_key: Key,
}

/// The ordering of a bounds in the high bits, then its kind, which orders the
/// bounds that share an ordering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Key(u64);

impl Key {
    /// Orderings start at 1, so this compares below every stored key.
    const MIN: Key = Key(0);

    fn new(ordering: u32, kind: PrimitiveKind) -> Self {
        debug_assert!(
            (kind as u64) < 1 << 8,
            "{kind:?} doesn't fit in the kind bits"
        );
        Self((u64::from(ordering) << 8) | kind as u64)
    }

    fn ordering(self) -> u32 {
        (self.0 >> 8) as u32
    }
}

/// Identifies a leaf page or an internal page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NodeId(u32);

enum PageIndex {
    Leaf(usize),
    Internal(usize),
}

impl NodeId {
    const LEAF_PAGE_BIT: u32 = 1 << 31;

    fn leaf_page(index: usize) -> Self {
        debug_assert!(
            index < Self::LEAF_PAGE_BIT as usize,
            "page index {index} collides with the leaf page bit"
        );
        Self(index as u32 | Self::LEAF_PAGE_BIT)
    }

    fn internal_page(index: usize) -> Self {
        debug_assert!(
            index < Self::LEAF_PAGE_BIT as usize,
            "page index {index} collides with the leaf page bit"
        );
        Self(index as u32)
    }

    fn is_leaf_page(self) -> bool {
        self.0 & Self::LEAF_PAGE_BIT != 0
    }

    fn index(self) -> usize {
        (self.0 & !Self::LEAF_PAGE_BIT) as usize
    }

    fn page_index(self) -> PageIndex {
        if self.is_leaf_page() {
            PageIndex::Leaf(self.index())
        } else {
            PageIndex::Internal(self.index())
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct PathStep {
    page_index: usize,
    slot: usize,
}

/// Bounds stored as encoded corners.
///
/// Coordinates are stored as [`total_order_bits`] integers so comparisons match
/// `ScaledPixels`'s `Ord` (`f32::total_cmp`). The corners are not reordered for
/// negative sizes, so `intersects` agrees with [`Bounds::intersects`] for every
/// input.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NodeBounds {
    min_x: i32,
    min_y: i32,
    max_x: i32,
    max_y: i32,
}

impl NodeBounds {
    fn from_bounds(bounds: &Bounds<ScaledPixels>) -> Self {
        let max_x = bounds.origin.x + bounds.size.width;
        let max_y = bounds.origin.y + bounds.size.height;
        Self {
            min_x: encode_scaled_pixels(bounds.origin.x),
            min_y: encode_scaled_pixels(bounds.origin.y),
            max_x: encode_scaled_pixels(max_x),
            max_y: encode_scaled_pixels(max_y),
        }
    }

    fn heuristic_half_perimeter(&self) -> f32 {
        heuristic_extent(self.min_x, self.max_x) + heuristic_extent(self.min_y, self.max_y)
    }

    #[inline]
    fn intersects(&self, other: &Self) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_y < other.max_y
            && self.max_y > other.min_y
    }

    /// Whenever this holds, every bounds that intersects `inner` also intersects
    /// `self`, regardless of the sign of either size.
    #[inline]
    fn contains(&self, inner: &Self) -> bool {
        self.min_x <= inner.min_x
            && inner.max_x <= self.max_x
            && self.min_y <= inner.min_y
            && inner.max_y <= self.max_y
    }

    #[inline]
    fn union(&self, other: &Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_y: self.min_y.min(other.min_y),
            max_x: self.max_x.max(other.max_x),
            max_y: self.max_y.max(other.max_y),
        }
    }
}

#[derive(Clone, Debug)]
#[repr(C, align(16))]
struct BoundsLanes {
    min_x: [i32; PAGE_CAPACITY],
    min_y: [i32; PAGE_CAPACITY],
    max_x: [i32; PAGE_CAPACITY],
    max_y: [i32; PAGE_CAPACITY],
}

impl BoundsLanes {
    fn new() -> Self {
        Self {
            min_x: [0; PAGE_CAPACITY],
            min_y: [0; PAGE_CAPACITY],
            max_x: [0; PAGE_CAPACITY],
            max_y: [0; PAGE_CAPACITY],
        }
    }

    fn get(&self, slot: usize) -> NodeBounds {
        NodeBounds {
            min_x: self.min_x[slot],
            min_y: self.min_y[slot],
            max_x: self.max_x[slot],
            max_y: self.max_y[slot],
        }
    }

    fn set(&mut self, slot: usize, bounds: NodeBounds) {
        self.min_x[slot] = bounds.min_x;
        self.min_y[slot] = bounds.min_y;
        self.max_x[slot] = bounds.max_x;
        self.max_y[slot] = bounds.max_y;
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.min_x.swap(a, b);
        self.min_y.swap(a, b);
        self.max_x.swap(a, b);
        self.max_y.swap(a, b);
    }

    /// Returns a bit per slot, including unused slots, set when the slot
    /// intersects `query`.
    #[inline(always)]
    fn intersection_mask(&self, query: &NodeBounds) -> u8 {
        let mut mask = 0u8;
        // Non-short-circuiting `&` keeps this loop branch-free so it can be
        // vectorized across all lanes.
        for slot in 0..PAGE_CAPACITY {
            let hit = (self.min_x[slot] < query.max_x)
                & (self.max_x[slot] > query.min_x)
                & (self.min_y[slot] < query.max_y)
                & (self.max_y[slot] > query.min_y);
            mask |= (hit as u8) << slot;
        }
        mask
    }

    #[inline(always)]
    fn slot_contains(&self, slot: usize, inner: &NodeBounds) -> bool {
        self.min_x[slot] <= inner.min_x
            && inner.max_x <= self.max_x[slot]
            && self.min_y[slot] <= inner.min_y
            && inner.max_y <= self.max_y[slot]
    }

    #[inline(always)]
    fn is_contained_by(&self, slot: usize, outer: &NodeBounds) -> bool {
        outer.min_x <= self.min_x[slot]
            && self.max_x[slot] <= outer.max_x
            && outer.min_y <= self.min_y[slot]
            && self.max_y[slot] <= outer.max_y
    }
}

/// An entry being moved into a page.
#[derive(Clone, Copy, Debug)]
struct Entry<Child> {
    bounds: NodeBounds,
    key: Key,
    child: Child,
}

/// Up to [`PAGE_CAPACITY`] entries, sorted ascending by key.
///
/// Never empty, since splits leave entries on both sides and nothing is removed.
///
/// In a leaf page, each entry is a stored bounds and its key. In an internal
/// page, each entry is a child page with the union of its bounds and its
/// maximum key.
#[derive(Clone, Debug)]
struct Page<Child> {
    lanes: BoundsLanes,
    keys: [Key; PAGE_CAPACITY],
    children: [Child; PAGE_CAPACITY],
    len: u8,
}

type LeafPage = Page<()>;
type InternalPage = Page<NodeId>;

impl<Child: Copy + Default> Page<Child> {
    fn new() -> Self {
        Self {
            lanes: BoundsLanes::new(),
            keys: [Key::MIN; PAGE_CAPACITY],
            children: [Child::default(); PAGE_CAPACITY],
            len: 0,
        }
    }

    fn len(&self) -> usize {
        self.len as usize
    }

    fn is_full(&self) -> bool {
        self.len() == PAGE_CAPACITY
    }

    fn max_key(&self) -> Key {
        self.keys[self.len() - 1]
    }

    /// Bits of the slots that `query` intersects, excluding unused slots.
    #[inline(always)]
    fn intersection_mask(&self, query: &NodeBounds) -> u8 {
        let used_slots = ((1u16 << self.len) - 1) as u8;
        self.lanes.intersection_mask(query) & used_slots
    }

    fn entry(&self, slot: usize) -> Entry<Child> {
        Entry {
            bounds: self.lanes.get(slot),
            key: self.keys[slot],
            child: self.children[slot],
        }
    }

    fn bounds(&self) -> NodeBounds {
        let mut bounds = self.lanes.get(0);
        for slot in 1..self.len() {
            bounds = bounds.union(&self.lanes.get(slot));
        }
        bounds
    }

    fn swap_slots(&mut self, a: usize, b: usize) {
        self.lanes.swap(a, b);
        self.keys.swap(a, b);
        self.children.swap(a, b);
    }

    fn restore_key_order(&mut self, mut slot: usize) {
        while slot > 0 && self.keys[slot - 1] > self.keys[slot] {
            self.swap_slots(slot - 1, slot);
            slot -= 1;
        }
        while slot + 1 < self.len() && self.keys[slot + 1] < self.keys[slot] {
            self.swap_slots(slot, slot + 1);
            slot += 1;
        }
    }

    fn update_slot(&mut self, slot: usize, bounds: NodeBounds, key: Key) {
        self.lanes.set(slot, bounds);
        self.keys[slot] = key;
        self.restore_key_order(slot);
    }

    fn push(&mut self, entry: Entry<Child>) {
        debug_assert!(!self.is_full());
        let slot = self.len();
        self.lanes.set(slot, entry.bounds);
        self.keys[slot] = entry.key;
        self.children[slot] = entry.child;
        self.len += 1;
        self.restore_key_order(slot);
    }

    /// Splits this full page and `extra` along the longer axis of their union,
    /// keeping [`SPLIT_LEFT_LEN`] entries here and returning the rest as a new page.
    fn split(&mut self, extra: Entry<Child>) -> Self {
        debug_assert!(self.is_full());
        let mut entries: [Entry<Child>; PAGE_CAPACITY + 1] = std::array::from_fn(|slot| {
            if slot < PAGE_CAPACITY {
                self.entry(slot)
            } else {
                extra
            }
        });

        let mut union = entries[0].bounds;
        for entry in &entries[1..] {
            union = union.union(&entry.bounds);
        }
        let width = heuristic_extent(union.min_x, union.max_x);
        let height = heuristic_extent(union.min_y, union.max_y);
        let split_along_x = height.partial_cmp(&width) != Some(Ordering::Greater);
        let mut centers: [f32; PAGE_CAPACITY + 1] = std::array::from_fn(|slot| {
            let bounds = &entries[slot].bounds;
            if split_along_x {
                heuristic_center(bounds.min_x, bounds.max_x)
            } else {
                heuristic_center(bounds.min_y, bounds.max_y)
            }
        });

        // Insertion sort with `total_cmp` handles NaN centers without panicking.
        for start in 1..entries.len() {
            let mut slot = start;
            while slot > 0 && centers[slot - 1].total_cmp(&centers[slot]) == Ordering::Greater {
                centers.swap(slot - 1, slot);
                entries.swap(slot - 1, slot);
                slot -= 1;
            }
        }

        let mut entries = entries.into_iter();
        self.len = 0;
        for entry in entries.by_ref().take(SPLIT_LEFT_LEN) {
            self.push(entry);
        }
        let mut sibling = Self::new();
        for entry in entries {
            sibling.push(entry);
        }
        sibling
    }
}

impl LeafPage {
    /// Finds a stored bounds that `bounds` with `key` makes redundant.
    ///
    /// Best effort: other pages aren't checked and only the first match is
    /// replaced, so redundant bounds can remain.
    fn subsumed_slot(&self, bounds: &NodeBounds, key: Key) -> Option<usize> {
        (0..self.len())
            .find(|&slot| self.keys[slot] <= key && self.lanes.is_contained_by(slot, bounds))
    }

    #[inline(always)]
    fn scan(&self, tier: usize, page_index: usize, query: &NodeBounds, best: &mut SearchResult) {
        if self.max_key() <= best.key {
            return;
        }
        let mask = self.intersection_mask(query);
        if mask == 0 {
            return;
        }
        // Keys ascend with slots, so the highest set bit has the greatest key.
        let slot = highest_slot(mask);
        if self.keys[slot] > best.key {
            best.key = self.keys[slot];
            best.location = Some(WinnerLocation::Leaf {
                tier,
                page_index,
                slot,
            });
        }
    }
}

impl InternalPage {
    fn choose_subtree(&self, bounds: &NodeBounds) -> usize {
        let lanes = &self.lanes;
        let half_perimeters: [f32; PAGE_CAPACITY] = std::array::from_fn(|slot| {
            heuristic_extent(lanes.min_x[slot], lanes.max_x[slot])
                + heuristic_extent(lanes.min_y[slot], lanes.max_y[slot])
        });
        let enlargements: [f32; PAGE_CAPACITY] = std::array::from_fn(|slot| {
            let union_width = heuristic_extent(
                lanes.min_x[slot].min(bounds.min_x),
                lanes.max_x[slot].max(bounds.max_x),
            );
            let union_height = heuristic_extent(
                lanes.min_y[slot].min(bounds.min_y),
                lanes.max_y[slot].max(bounds.max_y),
            );
            union_width + union_height - half_perimeters[slot]
        });

        let mut best_slot = 0;
        for slot in 1..self.len() {
            let is_better = match enlargements[slot].partial_cmp(&enlargements[best_slot]) {
                Some(Ordering::Less) => true,
                Some(Ordering::Equal) => half_perimeters[slot] < half_perimeters[best_slot],
                _ => false,
            };
            if is_better {
                best_slot = slot;
            }
        }
        best_slot
    }
}

#[inline(always)]
fn highest_slot(mask: u8) -> usize {
    debug_assert_ne!(mask, 0, "callers skip pages with no intersecting slots");
    7 - mask.leading_zeros() as usize
}

/// Where the bounds with the greatest intersecting key is stored.
#[derive(Clone, Copy, Debug)]
enum WinnerLocation {
    MaxLeaf,
    Leaf {
        tier: usize,
        page_index: usize,
        slot: usize,
    },
}

struct SearchResult {
    key: Key,
    location: Option<WinnerLocation>,
}

/// A page that split while inserting, described for its parent.
struct Split {
    left: Entry<NodeId>,
    right: Entry<NodeId>,
}

impl PageTree {
    fn clear(&mut self) {
        self.leaf_pages.clear();
        self.internal_pages.clear();
        self.root = None;
    }

    fn search(
        &self,
        tier: usize,
        query: &NodeBounds,
        global_max_key: Key,
        best: &mut SearchResult,
        search_stack: &mut Vec<(usize, Key)>,
    ) {
        let Some(root) = self.root else {
            return;
        };
        if self.root_max_key <= best.key || !self.root_bounds.intersects(query) {
            return;
        }
        search_stack.clear();
        match root.page_index() {
            PageIndex::Leaf(page_index) => {
                self.leaf_pages[page_index].scan(tier, page_index, query, best);
            }
            PageIndex::Internal(page_index) => {
                search_stack.push((page_index, self.root_max_key));
            }
        }

        while let Some((page_index, max_key)) = search_stack.pop() {
            if max_key <= best.key {
                continue;
            }
            let page = &self.internal_pages[page_index];
            let mut mask = page.intersection_mask(query);
            if mask == 0 {
                continue;
            }
            if page.children[0].is_leaf_page() {
                while mask != 0 {
                    let slot = highest_slot(mask);
                    mask &= !(1 << slot);
                    if page.keys[slot] <= best.key {
                        break;
                    }
                    let leaf_index = page.children[slot].index();
                    self.leaf_pages[leaf_index].scan(tier, leaf_index, query, best);
                }
            } else {
                // Pushing in ascending key order pops the highest key first.
                while mask != 0 {
                    let slot = mask.trailing_zeros() as usize;
                    mask &= mask - 1;
                    if page.keys[slot] > best.key {
                        search_stack.push((page.children[slot].index(), page.keys[slot]));
                    }
                }
            }
            if best.key == global_max_key {
                break;
            }
        }
        search_stack.clear();
    }

    fn insert(&mut self, bounds: NodeBounds, key: Key, insert_path: &mut Vec<PathStep>) {
        let Some(root) = self.root else {
            let mut page = LeafPage::new();
            page.push(Entry {
                bounds,
                key,
                child: (),
            });
            self.root = Some(NodeId::leaf_page(self.leaf_pages.len()));
            self.root_bounds = bounds;
            self.root_max_key = key;
            self.leaf_pages.push(page);
            return;
        };
        self.root_bounds = self.root_bounds.union(&bounds);
        self.root_max_key = cmp::max(self.root_max_key, key);

        insert_path.clear();
        let mut node = root;
        let leaf_index = loop {
            match node.page_index() {
                PageIndex::Leaf(page_index) => break page_index,
                PageIndex::Internal(page_index) => {
                    let page = &self.internal_pages[page_index];
                    let slot = page.choose_subtree(&bounds);
                    insert_path.push(PathStep { page_index, slot });
                    node = page.children[slot];
                }
            }
        };

        let mut split = None;
        let leaf_page = &mut self.leaf_pages[leaf_index];
        // The overwritten bounds is contained in the new one, whose key is at
        // least as great, so it can never decide a future query.
        if let Some(slot) = leaf_page.subsumed_slot(&bounds, key) {
            leaf_page.update_slot(slot, bounds, key);
        } else if !leaf_page.is_full() {
            leaf_page.push(Entry {
                bounds,
                key,
                child: (),
            });
        } else {
            let sibling = leaf_page.split(Entry {
                bounds,
                key,
                child: (),
            });
            let left = Entry {
                bounds: leaf_page.bounds(),
                key: leaf_page.max_key(),
                child: NodeId::leaf_page(leaf_index),
            };
            let right = Entry {
                bounds: sibling.bounds(),
                key: sibling.max_key(),
                child: NodeId::leaf_page(self.leaf_pages.len()),
            };
            self.leaf_pages.push(sibling);
            split = Some(Split { left, right });
        }

        for step in insert_path.iter().rev() {
            let page = &mut self.internal_pages[step.page_index];
            let Some(Split { left, right }) = split.take() else {
                // Neither this child's bounds nor its max key change, so no
                // ancestor's does either.
                if key <= page.keys[step.slot] && page.lanes.slot_contains(step.slot, &bounds) {
                    break;
                }
                // Pages below only redistributed their contents, so this page
                // gains exactly the new bounds.
                let merged_bounds = page.lanes.get(step.slot).union(&bounds);
                let merged_key = cmp::max(page.keys[step.slot], key);
                page.update_slot(step.slot, merged_bounds, merged_key);
                continue;
            };

            page.update_slot(step.slot, left.bounds, left.key);
            if !page.is_full() {
                page.push(right);
                continue;
            }
            let sibling = page.split(right);
            let left = Entry {
                bounds: page.bounds(),
                key: page.max_key(),
                child: NodeId::internal_page(step.page_index),
            };
            let right = Entry {
                bounds: sibling.bounds(),
                key: sibling.max_key(),
                child: NodeId::internal_page(self.internal_pages.len()),
            };
            self.internal_pages.push(sibling);
            split = Some(Split { left, right });
        }

        if let Some(Split { left, right }) = split {
            let mut new_root = InternalPage::new();
            new_root.push(left);
            new_root.push(right);
            self.root = Some(NodeId::internal_page(self.internal_pages.len()));
            self.internal_pages.push(new_root);
        }
    }
}

impl BoundsTree {
    /// Clears all bounds from the tree.
    pub fn clear(&mut self) {
        for tier in &mut self.tiers {
            tier.clear();
        }
        self.scene_bounds = None;
        self.max_leaf = None;
        self.insert_path.clear();
        self.search_stack.clear();
    }

    /// Inserts bounds of the given kind into the tree and returns its assigned
    /// ordering.
    ///
    /// The ordering is one greater than the maximum ordering of any existing
    /// bounds that intersect with the new bounds. The new bounds share that
    /// maximum ordering instead if every intersecting bounds there has a kind
    /// of at most `max_shared_kind`, since those are drawn first.
    pub fn insert(
        &mut self,
        new_bounds: Bounds<ScaledPixels>,
        kind: PrimitiveKind,
        max_shared_kind: PrimitiveKind,
    ) -> u32 {
        let new_bounds = NodeBounds::from_bounds(&new_bounds);
        let max_intersecting = self.find_max_key(&new_bounds);
        let ordering = match &max_intersecting {
            None => 1,
            Some((max_key, _)) if *max_key <= Key::new(max_key.ordering(), max_shared_kind) => {
                max_key.ordering()
            }
            Some((max_key, _)) => max_key.ordering() + 1,
        };
        let key = Key::new(ordering, kind);

        // Any query intersecting the new bounds would also intersect the winner,
        // whose key is at least as great, so storing the new bounds changes nothing.
        // This holds later too: the winner is only overwritten by bounds that
        // contain it with a key at least as great.
        if let Some((max_key, winner)) = max_intersecting
            && key <= max_key
            && self.winner_contains(winner, &new_bounds)
        {
            return ordering;
        }

        let is_new_max = match &self.max_leaf {
            None => true,
            Some((_, max_key)) => key >= *max_key,
        };
        if is_new_max {
            self.max_leaf = Some((new_bounds, key));
        }
        let scene_bounds = match &self.scene_bounds {
            None => new_bounds,
            Some(scene_bounds) => scene_bounds.union(&new_bounds),
        };
        self.scene_bounds = Some(scene_bounds);
        let tier = Self::tier_for(&new_bounds, &scene_bounds);
        self.tiers[tier].insert(new_bounds, key, &mut self.insert_path);

        ordering
    }

    fn tier_for(bounds: &NodeBounds, scene_bounds: &NodeBounds) -> usize {
        let half_perimeter = bounds.heuristic_half_perimeter();
        let scene_half_perimeter = scene_bounds.heuristic_half_perimeter();
        if half_perimeter > scene_half_perimeter * LARGE_TIER_MIN_FRACTION {
            0
        } else if half_perimeter > scene_half_perimeter * MEDIUM_TIER_MIN_FRACTION {
            1
        } else {
            2
        }
    }

    fn winner_contains(&self, winner: WinnerLocation, inner: &NodeBounds) -> bool {
        match winner {
            WinnerLocation::MaxLeaf => self
                .max_leaf
                .as_ref()
                .is_some_and(|(bounds, _)| bounds.contains(inner)),
            WinnerLocation::Leaf {
                tier,
                page_index,
                slot,
            } => self.tiers[tier].leaf_pages[page_index]
                .lanes
                .slot_contains(slot, inner),
        }
    }

    /// Finds the maximum key among all bounds that intersect with the query,
    /// along with where the bounds that has it is stored.
    fn find_max_key(&mut self, query: &NodeBounds) -> Option<(Key, WinnerLocation)> {
        let (global_max_bounds, global_max_key) = self.max_leaf.as_ref()?;
        if global_max_bounds.intersects(query) {
            return Some((*global_max_key, WinnerLocation::MaxLeaf));
        }
        let global_max_key = *global_max_key;

        let mut best = SearchResult {
            key: Key::MIN,
            location: None,
        };
        for (tier_index, tier) in self.tiers.iter().enumerate() {
            tier.search(
                tier_index,
                query,
                global_max_key,
                &mut best,
                &mut self.search_stack,
            );
            if best.key == global_max_key {
                break;
            }
        }
        Some((best.key, best.location?))
    }
}
