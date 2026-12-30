//! Sidebar folds and rows entering and leaving (Fold.tsx and RowMotion.tsx).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use bay_state::{Browser, model::Tab};

use crate::sidebar::{Row, RowKind, Section, SidebarLayout};
use crate::sidebar_motion::Slide;

const FOLD_CURVE: [f64; 4] = [0.2, 0.9, 0.3, 1.];

#[derive(Clone, Debug)]
struct Node {
    row: Option<Row>,
    key: String,
    children: Vec<Node>,
    gap: f64,
    pad: f64,
    space_fold: bool,
}

impl Node {
    fn natural_height(&self) -> f64 {
        self.row.as_ref().map_or(0., |r| r.height)
            + self.pad
            + self
                .children
                .iter()
                .map(|n| n.natural_height() + n.gap)
                .sum::<f64>()
    }

    fn contains(&self, tab: &str) -> bool {
        self.leaf(tab).is_some()
    }

    /// The tab's (or its split's) row, this node's or a descendant's.
    fn leaf(&self, tab: &str) -> Option<&Row> {
        self.row
            .as_ref()
            .filter(|r| {
                matches!(r.kind, RowKind::Tab(_) | RowKind::Split { .. })
                    && r.tab_ids.iter().any(|id| id == tab)
            })
            .or_else(|| self.children.iter().find_map(|child| child.leaf(tab)))
    }
}

/// A recursive layout: the header stays whole, the children fold in a clipped body.
#[derive(Clone, Debug)]
pub struct Frame {
    pub key: String,
    pub row: Option<Row>,
    pub children: Vec<Frame>,
    pub header: f64,
    pub body: f64,
    pub pad: f64,
    pub height: f64,
    pub gap: f64,
    pub lead: f64,
    pub opacity: f64,
    pub body_opacity: f64,
    pub interactive: bool,
    pub clip: bool,
    pub body_clip: bool,
    pub progress: f64,
    pub ghost: Option<(Tab, bool)>,
}

impl Frame {
    fn contains_key(&self, key: &str) -> bool {
        self.key == key || self.children.iter().any(|child| child.contains_key(key))
    }

    /// Visit children in the visible band, keeping an in-place editor mounted as it scrolls away.
    /// Each band starts from its own frame's top. The spacer preserves the position of the next
    /// drawn child. The body already reserves the trailing space. Returns the number skipped.
    pub fn for_each_visible_child<'a>(
        &'a self,
        band: Range<f64>,
        editing: Option<&str>,
        mut draw: impl FnMut(&'a Frame, f64, Range<f64>),
    ) -> usize {
        let mut skipped = self.children.len();
        if self.body <= 0. || self.children.is_empty() {
            return skipped;
        }
        let mut y = self.lead + self.header + self.pad;
        let bottom = self.lead + self.height;
        let end = band.end.min(bottom);
        let mut space = 0.;
        for child in &self.children {
            if y >= bottom || (y >= end && editing.is_none()) {
                break;
            }
            let top = y + child.lead;
            let height = child.lead + child.height + child.gap;
            let visible = top < end && top + child.height > band.start;
            if child.height > 0. && (visible || editing.is_some_and(|key| child.contains_key(key)))
            {
                draw(child, space, band.start - y..end - y);
                skipped -= 1;
                space = 0.;
            } else {
                space += height;
            }
            y += height;
        }
        skipped
    }

    fn scale(&mut self, p: f64) {
        self.height *= p;
        self.gap *= p;
        self.opacity *= p;
        self.clip = true;
        self.interactive = false;
    }

    pub fn place(&mut self, y: f64, rows: &mut Vec<Row>) {
        self.place_in(y, rows, true);
    }

    fn place_in(&mut self, y: f64, rows: &mut Vec<Row>, enabled: bool) {
        let y = y + self.lead;
        if let Some(row) = &mut self.row {
            row.y = y;
            if enabled && self.interactive && self.height > 0.01 && self.ghost.is_none() {
                rows.push(row.clone());
            }
        }
        let mut y = y + self.header + self.pad;
        for child in &mut self.children {
            child.place_in(y, rows, enabled && self.interactive);
            y += child.height + child.gap + child.lead;
        }
    }
}

#[derive(Clone, Debug)]
struct RowRun {
    node: Node,
    at: f64,
    opening: bool,
    ghost: Option<(Tab, bool)>,
    after: Option<String>,
    order: usize,
}

/// State belongs to one visible space. The caller supplies both clocks and the current store projection.
#[derive(Default)]
pub struct Rows {
    space: Option<String>,
    before: Vec<Node>,
    tabs: HashMap<String, Tab>,
    active: Option<String>,
    folds: HashMap<String, Slide>,
    runs: HashMap<String, RowRun>,
    order: Vec<String>,
    switch: Option<Switch>,
}

#[derive(Clone, Debug)]
struct Switch {
    from: String,
    to: String,
    direction: f64,
    at: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Highlight {
    pub opacity: f64,
    pub offset: f64,
}

struct FrameInput<'a> {
    b: &'a Browser,
    window: &'a str,
    space: &'a str,
    active: Option<&'a str>,
    now: f64,
    reduced: bool,
}

fn nodes_grouped<'a>(
    by_parent: &HashMap<Option<&'a str>, Vec<&'a Row>>,
    y_by_key: &HashMap<&'a str, f64>,
    parent: Option<&'a str>,
) -> Vec<Node> {
    let Some(roots) = by_parent.get(&parent) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(roots.len());
    for (i, &row) in roots.iter().enumerate() {
        let id = match &row.kind {
            RowKind::Group { id, .. } | RowKind::Folder { id, .. } => Some(id.as_str()),
            _ => None,
        };
        let children = id.map_or_else(Vec::new, |id| nodes_grouped(by_parent, y_by_key, Some(id)));
        let end = children.last().map_or(row.y + row.height, |n| {
            let last = y_by_key.get(n.key.as_str()).copied().unwrap_or(row.y);
            last + n.natural_height()
        });
        let gap = roots.get(i + 1).map_or(0., |next| (next.y - end).max(0.));
        let pad = children
            .first()
            .and_then(|n| y_by_key.get(n.key.as_str()).copied())
            .map_or(0., |y| (y - row.y - row.height).max(0.));
        out.push(Node {
            row: Some(row.clone()),
            key: row.key.clone(),
            children,
            gap,
            pad,
            space_fold: false,
        });
    }
    out
}

/// A row of the Pinned section's fold: its own rows and the Finder files under them.
fn pinned_row(r: &Row) -> bool {
    r.section == Some(Section::Pinned) || matches!(r.kind, RowKind::File(_))
}

fn tree(rows: &[Row]) -> Vec<Node> {
    let mut by_parent: HashMap<Option<&str>, Vec<&Row>> = HashMap::new();
    let mut y_by_key: HashMap<&str, f64> = HashMap::with_capacity(rows.len());
    for row in rows {
        by_parent
            .entry(row.parent.as_deref())
            .or_default()
            .push(row);
        y_by_key.insert(row.key.as_str(), row.y);
    }
    let mut out = Vec::new();
    let mut source = nodes_grouped(&by_parent, &y_by_key, None)
        .into_iter()
        .peekable();
    while let Some(mut node) = source.next() {
        let pinned = node.row.as_ref().is_some_and(pinned_row);
        let groups = node
            .row
            .as_ref()
            .is_some_and(|r| r.section == Some(Section::PinnedGroups));
        if pinned || groups {
            let mut children = vec![node];
            while source.peek().is_some_and(|n| {
                n.row.as_ref().is_some_and(|r| {
                    if pinned {
                        pinned_row(r)
                    } else {
                        r.section == Some(Section::PinnedGroups)
                    }
                })
            }) {
                if let Some(next) = source.next() {
                    children.push(next);
                }
            }
            let mut pad = 0.;
            if pinned && let Some(previous) = out.last_mut() {
                let previous: &mut Node = previous;
                if previous.key == "space-title" {
                    pad = previous.gap;
                    previous.gap = 0.;
                }
            }
            // The seven points below pinned groups belong to the folded block.
            let gap = if pinned {
                children
                    .last_mut()
                    .map_or(0., |n| std::mem::take(&mut n.gap))
            } else {
                0.
            };
            node = Node {
                row: None,
                key: if pinned {
                    "fold:pinned"
                } else {
                    "fold:pinned-groups"
                }
                .into(),
                children,
                gap,
                pad,
                space_fold: true,
            };
        }
        let empty_pinned = node.key == "space-title"
            && !source
                .peek()
                .is_some_and(|n| n.row.as_ref().is_some_and(pinned_row));
        if empty_pinned {
            let pad = std::mem::take(&mut node.gap);
            out.push(node);
            out.push(Node {
                row: None,
                key: "fold:pinned".into(),
                children: Vec::new(),
                gap: 0.,
                pad,
                space_fold: true,
            });
        } else {
            out.push(node);
        }
    }
    out
}

impl Rows {
    pub fn has_switch(&self, now: f64, reduced: bool) -> bool {
        !reduced && self.switch.as_ref().is_some_and(|sw| now - sw.at < 0.15)
    }

    pub fn has_folds(&self) -> bool {
        !self.folds.is_empty()
    }

    pub fn highlight(
        &self,
        tabs: &[String],
        selected: bool,
        now: f64,
        reduced: bool,
    ) -> Option<Highlight> {
        let switch = self
            .switch
            .as_ref()
            .filter(|sw| now - sw.at < 0.15 && !reduced)?;
        let coming = tabs.contains(&switch.to);
        let leaving = tabs.contains(&switch.from);
        if coming == leaving || selected != coming {
            return None;
        }
        let t = ((now - switch.at) / 0.15).clamp(0., 1.);
        let p = if t == 0. {
            0.
        } else {
            crate::motion::cubic_bezier(0.2, 0.8, 0.2, 1., t)
        };
        Some(Highlight {
            opacity: if coming { p } else { 1. - p },
            offset: 6. * switch.direction * if coming { 1. - p } else { -p },
        })
    }
    pub fn progress(&self, key: &str, now: f64) -> Option<f64> {
        self.folds.get(key).map(|f| f.value(now))
    }
    pub fn moving(&self, now: f64) -> bool {
        self.switch.as_ref().is_some_and(|sw| now - sw.at < 0.15)
            || self.folds.values().any(|f| f.moving(now))
            || self.runs.values().any(|r| now - r.at < 0.18)
    }

    pub fn sample(
        &mut self,
        b: &Browser,
        window: &str,
        expanded: &SidebarLayout,
        now: f64,
        reduced: bool,
    ) -> Vec<Frame> {
        let Some(w) = b.windows.get(window) else {
            return Vec::new();
        };
        let space = &w.space_id;
        let current = tree(&expanded.rows);
        let active = b.active_tab_id(window, None);
        if self.space.as_ref() != Some(space) {
            *self = Self {
                space: Some(space.clone()),
                ..Default::default()
            };
            self.before = current.clone();
        }
        let mut order = Vec::with_capacity(expanded.rows.len());
        for row in &expanded.rows {
            match &row.kind {
                RowKind::Tab(id) => order.push(id.clone()),
                RowKind::Tiles { ids, .. } | RowKind::Split { tabs: ids, .. } => {
                    order.extend(ids.iter().cloned());
                }
                _ => {}
            }
        }
        if active != self.active {
            self.switch = self
                .active
                .as_ref()
                .zip(active.as_ref())
                .filter(|(from, _)| b.tabs.contains_key(*from))
                .map(|(from, to)| {
                    let order = if self.order.contains(to) {
                        &self.order
                    } else {
                        &order
                    };
                    let direction = order
                        .iter()
                        .position(|id| id == from)
                        .zip(order.iter().position(|id| id == to))
                        .map_or(0., |(a, b)| f64::from(b.cmp(&a) as i8));
                    Switch {
                        from: from.clone(),
                        to: to.clone(),
                        direction,
                        at: now,
                    }
                });
        }
        if reduced {
            self.switch = None;
        }
        self.order = order;
        let listed = current
            .iter()
            .map(|n| n.key.as_str())
            .collect::<HashSet<_>>();
        let before = self
            .before
            .iter()
            .map(|n| n.key.as_str())
            .collect::<HashSet<_>>();
        self.runs.retain(|key, run| {
            now - run.at < 0.18
                && if run.opening {
                    listed.contains(key.as_str())
                } else {
                    run.after
                        .as_ref()
                        .is_none_or(|a| listed.contains(a.as_str()))
                }
        });
        if reduced {
            self.runs.clear();
        }
        let fresh = current
            .iter()
            .filter(|n| {
                !before.contains(n.key.as_str())
                    && n.row.as_ref().is_some_and(|r| {
                        r.parent.is_none()
                            && r.section == Some(Section::List)
                            && matches!(r.kind, RowKind::Tab(_))
                            && r.tab_ids
                                .first()
                                .and_then(|id| b.tabs.get(id))
                                .is_some_and(|t| b.now() - t.created_at.0 <= 500.)
                    })
            })
            .collect::<Vec<_>>();
        if !reduced && fresh.len() <= 3 {
            for node in fresh {
                self.runs.insert(
                    node.key.clone(),
                    RowRun {
                        node: node.clone(),
                        at: now,
                        opening: true,
                        ghost: None,
                        after: None,
                        order: 0,
                    },
                );
            }
        }
        let closed = self
            .before
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                !listed.contains(n.key.as_str())
                    && n.row.as_ref().is_some_and(|r| {
                        r.section == Some(Section::List)
                            && matches!(r.kind, RowKind::Tab(_))
                            && r.tab_ids.first().is_some_and(|id| !b.tabs.contains_key(id))
                    })
            })
            .collect::<Vec<_>>();
        if !reduced && closed.len() <= 3 {
            for (i, node) in closed {
                let Some(tab) = node
                    .row
                    .as_ref()
                    .and_then(|r| r.tab_ids.first())
                    .and_then(|id| self.tabs.get(id))
                    .cloned()
                else {
                    continue;
                };
                let was_active = self.active.as_deref() == Some(tab.id.as_str());
                let after = self.before[..i]
                    .iter()
                    .rev()
                    .find(|n| listed.contains(n.key.as_str()))
                    .map(|n| n.key.clone());
                self.runs.insert(
                    node.key.clone(),
                    RowRun {
                        node: node.clone(),
                        at: now,
                        opening: false,
                        ghost: Some((tab, was_active)),
                        after,
                        order: i,
                    },
                );
            }
        }
        self.before = current.clone();
        // Update cached ghost tabs in place instead of cloning all 500 tabs from scratch every frame.
        let mut live_tab_keys: HashSet<&str> = HashSet::with_capacity(expanded.rows.len());
        for r in &expanded.rows {
            if let RowKind::Tab(id) = &r.kind
                && let Some(t) = b.tabs.get(id)
            {
                live_tab_keys.insert(id.as_str());
                match self.tabs.get_mut(id) {
                    Some(prev) if prev == t => {}
                    Some(prev) => *prev = t.clone(),
                    None => {
                        self.tabs.insert(id.clone(), t.clone());
                    }
                }
            }
        }
        if self.tabs.len() != live_tab_keys.len() {
            self.tabs
                .retain(|id, _| live_tab_keys.contains(id.as_str()));
        }
        self.folds.retain(|key, _| {
            key.strip_prefix("t:")
                .is_none_or(|id| live_tab_keys.contains(id) || self.runs.contains_key(key))
        });
        self.active = active.clone();
        let mut ghosts = self
            .runs
            .values()
            .filter(|r| !r.opening)
            .cloned()
            .collect::<Vec<_>>();
        ghosts.sort_by_key(|run| run.order);
        let mut ordered = ghosts
            .iter()
            .filter(|r| r.after.is_none())
            .map(|r| r.node.clone())
            .collect::<Vec<_>>();
        for node in current {
            let key = node.key.clone();
            ordered.push(node);
            ordered.extend(
                ghosts
                    .iter()
                    .filter(|r| r.after.as_ref() == Some(&key))
                    .map(|r| r.node.clone()),
            );
        }
        let input = FrameInput {
            b,
            window,
            space,
            active: active.as_deref(),
            now,
            reduced,
        };
        ordered
            .iter()
            .map(|node| self.frame(node, &input))
            .collect()
    }

    fn frame(&mut self, node: &Node, input: &FrameInput<'_>) -> Frame {
        let FrameInput {
            b,
            window,
            space,
            active,
            now,
            reduced,
        } = *input;
        let space_folded = !crate::sidebar::header_hidden(b)
            && b.spaces.get(space).is_some_and(|s| s.folded == Some(true));
        let collapsed = node.space_fold && space_folded
            || node.row.as_ref().is_some_and(|r| match &r.kind {
                RowKind::Group { collapsed, .. } | RowKind::Folder { collapsed, .. } => *collapsed,
                RowKind::Divider { .. } => {
                    space_folded && b.sidebar_entries(window, Some(space)).list.is_empty()
                }
                _ => false,
            });
        let fold = self.folds.entry(node.key.clone()).or_insert_with(|| {
            Slide::with_curve(if collapsed { 0. } else { 1. }, 0.15, FOLD_CURVE)
        });
        fold.set_target(if collapsed { 0. } else { 1. }, now, reduced);
        let p = fold.value(now);
        let moving = fold.moving(now);
        let mut child_nodes = node.children.clone();
        if collapsed
            && node
                .row
                .as_ref()
                .is_some_and(|r| matches!(r.kind, RowKind::Folder { .. }))
            && let Some(active) = active
        {
            for child in &mut child_nodes {
                if !child.children.is_empty()
                    && let Some(mut row) = child.leaf(active).cloned()
                {
                    row.indent =
                        node.row.as_ref().map_or(0., |r| r.indent) + crate::sidebar::FOLDER_INDENT;
                    row.parent = node
                        .row
                        .as_ref()
                        .and_then(|r| r.key.split_once(':').map(|(_, id)| id.to_owned()));
                    row.key = format!("t:{active}");
                    row.kind = RowKind::Tab(active.to_owned());
                    row.tab_ids = vec![active.to_owned()];
                    *child = Node {
                        key: row.key.clone(),
                        row: Some(row),
                        children: Vec::new(),
                        gap: child.gap,
                        pad: 0.,
                        space_fold: false,
                    };
                }
            }
        }
        let mut children = child_nodes
            .iter()
            .map(|child| self.frame(child, input))
            .collect::<Vec<_>>();
        let keep =
            !node.space_fold && active.is_some_and(|id| child_nodes.iter().any(|n| n.contains(id)));
        let total = node.pad + children.iter().map(|c| c.height + c.gap).sum::<f64>();
        let folding = keep && (collapsed || moving);
        if folding {
            for (child, frame) in child_nodes.iter().zip(&mut children) {
                if !active.is_some_and(|id| child.contains(id)) {
                    frame.scale(p);
                }
            }
        }
        let body = if folding {
            node.pad + children.iter().map(|c| c.height + c.gap).sum::<f64>()
        } else {
            total * p
        };
        let header = node.row.as_ref().map_or(0., |r| r.height);
        let mut frame = Frame {
            key: node.key.clone(),
            row: node.row.clone(),
            children,
            header,
            body,
            pad: node.pad,
            height: header + body,
            gap: node.gap,
            lead: 0.,
            opacity: 1.,
            body_opacity: if folding { 1. } else { p },
            interactive: true,
            clip: false,
            body_clip: !folding && (collapsed || moving),
            progress: p,
            ghost: None,
        };
        if collapsed && !keep {
            frame
                .children
                .iter_mut()
                .for_each(|c| c.interactive = false);
        }
        if node
            .row
            .as_ref()
            .is_some_and(|row| matches!(row.kind, RowKind::Divider { .. }))
        {
            frame.height *= p;
            frame.opacity = p;
            frame.interactive = !collapsed;
            frame.clip = true;
        }
        if let Some(run) = self.runs.get(&node.key) {
            let t = ((now - run.at) / 0.18).clamp(0., 1.);
            let p = if t < 0.5 {
                4. * t.powi(3)
            } else {
                1. - (-2. * t + 2.).powi(3) / 2.
            };
            let visible = if run.opening { p } else { 1. - p };
            frame.height *= visible;
            frame.gap *= visible;
            frame.opacity = if run.opening {
                ((p - 0.25) / 0.75).clamp(0., 1.)
            } else {
                (1. - p / 0.75).clamp(0., 1.)
            };
            frame.clip = true;
            frame.ghost = run.ghost.clone();
            frame.interactive = run.opening;
        }
        frame
    }
}
