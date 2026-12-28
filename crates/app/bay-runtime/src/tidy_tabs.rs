//! Tidy Tabs (@bay/core's tidyTabs.ts, lib/tidyTabs.ts and lib/tidyWorkService.ts): the on-device model proposes named
//! groups for a space's loose tabs. This says when Tidy is offered, what the model is asked (titles and sites only) and
//! what of its answer the sidebar may use. Where the model can't answer, the tabs are grouped by site.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use bay_state::Browser;
use bay_state::store::TabTidyPlan;
use regex::Regex;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::settings_panes::plural;

/// Tidy is offered once the list holds this many tabs, grouped ones included (Arc's canAutoOrganizeTodayTabs).
pub const MIN_TIDY_TABS: usize = 6;
/// The model reads about 4K tokens: a sidebar's worth of titles has to stop somewhere.
pub const MAX_TIDY_TABS: usize = 60;
/// A quick answer doesn't flash: the wave runs at least this long (ms).
pub const MINIMUM_RUN_MS: f64 = 900.;

const MAX_TITLE_LENGTH: usize = 80;
const MAX_GROUP_NAME_LENGTH: usize = 32;

/// Names for what fit nowhere: those tabs stay loose.
const CATCH_ALL_NAMES: [&str; 7] = [
    "other",
    "others",
    "misc",
    "miscellaneous",
    "general",
    "uncategorized",
    "various",
];

/// One group of the model's answer: `tabs` are ids from the prompt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Proposal {
    pub name: String,
    pub tabs: Vec<f64>,
}

/// The groups of an answer that may be used: new ones in the order of their first tab, and the tabs that join a group
/// the list already has (its place in the names given).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    pub new_groups: Vec<(String, Vec<usize>)>,
    pub joins: Vec<(usize, Vec<usize>)>,
}

fn clip(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    let mut short: String = line.chars().take(max - 1).collect();
    short.push('…');
    short
}

fn name_key(name: &str) -> String {
    name.nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect::<String>()
        .trim()
        .to_lowercase()
}

/// The request: each tab's (title and site) place in this list is its id. The existing groups let new tabs join what's
/// already sorted.
pub fn prompt(tabs: &[(String, String)], existing: &[String]) -> String {
    let mut lines = vec!["Here are my tabs, as 'id: title (site)':".to_owned()];
    for (id, (title, host)) in tabs.iter().take(MAX_TIDY_TABS).enumerate() {
        let title = clip(
            if title.is_empty() { host } else { title },
            MAX_TITLE_LENGTH,
        );
        lines.push(if host.is_empty() {
            format!("{id}: {title}")
        } else {
            format!("{id}: {title} ({host})")
        });
    }
    if !existing.is_empty() {
        // Without the second half this model filed whatever was left over under any name it was given.
        let names = existing
            .iter()
            .map(|n| format!("\"{n}\""))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(String::new());
        lines.push(format!("I already have these groups. Reuse a name exactly only for a tab about that group's subject; a tab that isn't stays out of it: {names}."));
    }
    lines.join("\n")
}

/// The model's answer, as its service gives it.
pub fn proposals(answer: &Value) -> Option<Vec<Proposal>> {
    Some(
        answer
            .as_array()?
            .iter()
            .filter_map(|g| {
                Some(Proposal {
                    name: g.get("name")?.as_str()?.to_owned(),
                    tabs: g
                        .get("tabs")?
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_f64)
                        .collect(),
                })
            })
            .collect(),
    )
}

/// The answer made safe: ids in range and used once (the first group wins), names trimmed and capped, a name matching
/// an existing group adds to it, two new groups with one name merge, and a new group needs two tabs.
pub fn plan(proposals: &[Proposal], tab_count: usize, existing: &[String]) -> Plan {
    static EDGES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[\s\p{P}]+|[\s\p{P}]+$").expect("a valid pattern"));
    let count = tab_count.min(MAX_TIDY_TABS);
    let existing: Vec<String> = existing.iter().map(|n| name_key(n)).collect();
    let mut used: HashSet<usize> = HashSet::new();
    let mut joins: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut fresh: Vec<(String, String, Vec<usize>)> = Vec::new();
    for proposal in proposals {
        let name = clip(
            &EDGES.replace_all(&proposal.name, ""),
            MAX_GROUP_NAME_LENGTH,
        );
        let key = name_key(&name);
        if key.is_empty() || CATCH_ALL_NAMES.contains(&key.as_str()) {
            continue;
        }
        let mut ids: Vec<usize> = Vec::new();
        for id in &proposal.tabs {
            let whole = id.fract() == 0. && *id >= 0. && *id < count as f64;
            let id = *id as usize;
            if whole && !used.contains(&id) && !ids.contains(&id) {
                ids.push(id);
            }
        }
        // A lone tab joins a group the list has; a new group waits to see whether it reaches two.
        if let Some(at) = existing.iter().position(|k| *k == key) {
            if ids.is_empty() {
                continue;
            }
            used.extend(&ids);
            match joins.iter_mut().find(|(g, _)| *g == at) {
                Some((_, tabs)) => tabs.extend(ids),
                None => joins.push((at, ids)),
            }
            continue;
        }
        used.extend(&ids);
        match fresh.iter_mut().find(|(k, _, _)| *k == key) {
            Some((_, _, tabs)) => tabs.extend(ids),
            None => fresh.push((key, name, ids)),
        }
    }
    let mut new_groups: Vec<(String, Vec<usize>)> = fresh
        .into_iter()
        .filter(|(_, _, tabs)| tabs.len() >= 2)
        .map(|(_, name, mut tabs)| {
            tabs.sort_unstable();
            (name, tabs)
        })
        .collect();
    new_groups.sort_by_key(|(_, tabs)| tabs[0]);
    for (_, tabs) in &mut joins {
        tabs.sort_unstable();
    }
    Plan { new_groups, joins }
}

/// Where the Mac's model stands (TidyModelStatus).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelStatus {
    Available,
    /// Apple Intelligence is off.
    Off,
    Preparing,
    Ineligible,
    NeedsNewerMacOs,
    Unavailable,
}

impl ModelStatus {
    pub fn parse(answer: &Value) -> Self {
        match answer.as_str() {
            Some("available") => Self::Available,
            Some("off") => Self::Off,
            Some("preparing") => Self::Preparing,
            Some("ineligible") => Self::Ineligible,
            Some("needsNewerMacOS") => Self::NeedsNewerMacOs,
            _ => Self::Unavailable,
        }
    }
}

/// What runs the Tidy features, for their settings (TidyModelNote): the sentence, and whether Open System Settings
/// follows it.
pub fn model_note(status: ModelStatus, available: &str, fallback: &str) -> (String, bool) {
    let why = match status {
        ModelStatus::Available => return (available.to_owned(), false),
        ModelStatus::Off => "Turn on Apple Intelligence for better results.",
        ModelStatus::Preparing => {
            "Apple Intelligence is still downloading; results improve once it’s ready."
        }
        ModelStatus::Ineligible => {
            "Better results need Apple Intelligence, which this Mac doesn’t support."
        }
        ModelStatus::NeedsNewerMacOs => {
            "Better results need Apple Intelligence, which needs macOS 26 or later."
        }
        ModelStatus::Unavailable => "Apple Intelligence isn’t available right now.",
    };
    (
        format!("{fallback} {why}"),
        matches!(status, ModelStatus::Off | ModelStatus::Preparing),
    )
}

/// A space being tidied: the loose tabs and the groups they may join, as they were when it started.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub window_id: String,
    pub space_id: String,
    tab_ids: Vec<String>,
    groups: Vec<(String, String)>,
    /// What the model is asked; none for a private window's tabs, which never go to it, or a lone tab.
    pub prompt: Option<String>,
}

pub fn latest_edit<'a>(b: &'a Browser, window: &str) -> Option<&'a str> {
    Some(&b.sidebar_undo.get(window)?.last()?.id)
}

pub fn undo(b: &mut Browser, window: &str, id: &str) -> bool {
    latest_edit(b, window) == Some(id) && b.undo_sidebar_edit(window).is_some()
}

/// What a run came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// Groups made or added to, and the tabs that moved into them; `by_model` when the model's plan was applied.
    Tidied {
        groups: usize,
        moved: usize,
        by_model: bool,
    },
    /// The tabs had too little in common to group.
    Nothing,
    /// The window is gone, or it shows another space: nothing was applied.
    Gone,
}

/// The spaces Tidy is sorting, and the tabs its last run in each left loose (not saved).
#[derive(Default)]
pub struct TidyTabs {
    running: HashSet<String>,
    tidied: HashMap<String, HashSet<String>>,
}

impl TidyTabs {
    /// Whether the space is being sorted: its divider waves.
    pub fn is_running(&self, space_id: &str) -> bool {
        self.running.contains(space_id)
    }

    /// Whether the divider shows Tidy (useTidyOffer).
    pub fn offered(&self, b: &Browser, window_id: &str, space_id: &str) -> bool {
        if b.settings.value("tidyTabs").and_then(Value::as_bool) != Some(true) {
            return false;
        }
        b.has_tidy_offer(
            window_id,
            Some(space_id),
            MIN_TIDY_TABS,
            self.tidied.get(space_id),
        )
    }

    /// Starts tidying the window's space; none when the window is gone or the space is being tidied already. A
    /// meeting's group (`meeting`) closes with its meeting and one a pinned tab opened belongs to it: no tab joins them.
    pub fn begin(
        &mut self,
        b: &Browser,
        window_id: &str,
        meeting: impl Fn(&str) -> bool,
    ) -> Option<Run> {
        let w = b.windows.get(window_id)?;
        if !self.running.insert(w.space_id.clone()) {
            return None;
        }
        let mut tab_ids = b.tidy_candidates(window_id, Some(&w.space_id));
        tab_ids.truncate(MAX_TIDY_TABS);
        let groups: Vec<(String, String)> = b
            .groups
            .values()
            .filter(|g| {
                g.space_id == w.space_id
                    && !g.name.is_empty()
                    && !g.pinned
                    && g.pinned_opener_id.is_none()
                    && !meeting(&g.id)
            })
            .map(|g| (g.id.clone(), b.group_label(g)))
            .collect();
        let asked = tab_ids.len() >= 2 && !w.incognito;
        let prompt = asked.then(|| {
            let tabs: Vec<(String, String)> = tab_ids
                .iter()
                .filter_map(|id| b.tabs.get(id))
                .map(|t| {
                    let title = t.custom_title.clone().filter(|t| !t.is_empty());
                    (
                        title.unwrap_or_else(|| t.title.clone()),
                        bay_state::store::host_of(&t.url),
                    )
                })
                .collect();
            let names: Vec<String> = groups.iter().map(|(_, name)| name.clone()).collect();
            self::prompt(&tabs, &names)
        });
        Some(Run {
            window_id: window_id.to_owned(),
            space_id: w.space_id.clone(),
            tab_ids,
            groups,
            prompt,
        })
    }

    /// Release the run before showing a preview. Only the reviewed IDs may move on acceptance.
    pub fn preview(&mut self, b: &Browser, run: &Run, answer: Option<&Value>) -> Option<Preview> {
        self.running.remove(&run.space_id);
        if b.windows.get(&run.window_id)?.space_id != run.space_id {
            return None;
        }
        let now = b.tidy_candidates(&run.window_id, Some(&run.space_id));
        let ids: Vec<_> = now.iter().take(MAX_TIDY_TABS).cloned().collect();
        let (mut plan, by_model) = run.proposed_plan(b, &ids, answer);
        if !by_model {
            plan.new_groups
                .retain(|(name, _)| name.as_deref() != Some("Other"));
        }
        Some(Preview {
            plan,
            by_model,
            urls: ids
                .into_iter()
                .map(|id| (id.clone(), b.tabs[&id].url.clone()))
                .collect(),
            candidates: now,
        })
    }

    pub fn accept(
        &mut self,
        b: &mut Browser,
        run: &Run,
        mut preview: Preview,
        meeting: impl Fn(&str) -> bool,
    ) -> Outcome {
        if b.windows.get(&run.window_id).map(|w| &w.space_id) != Some(&run.space_id) {
            return Outcome::Gone;
        }
        let now = b.tidy_candidates(&run.window_id, Some(&run.space_id));
        let eligible: HashSet<_> = now
            .iter()
            .filter(|id| {
                preview
                    .urls
                    .get(*id)
                    .is_some_and(|url| b.tabs[*id].url == *url)
            })
            .collect();
        preview.plan.new_groups.retain_mut(|(_, ids)| {
            ids.retain(|id| eligible.contains(id));
            ids.len() >= 2
        });
        preview.plan.joins.retain_mut(|(group, ids)| {
            ids.retain(|id| eligible.contains(id));
            !ids.is_empty()
                && b.groups.get(group).is_some_and(|g| {
                    g.space_id == run.space_id
                        && !g.pinned
                        && g.pinned_opener_id.is_none()
                        && !meeting(group)
                })
        });
        if preview.plan.new_groups.is_empty() && preview.plan.joins.is_empty() {
            return Outcome::Nothing;
        }
        self.apply(b, run, now, preview.plan, preview.by_model)
    }

    /// The model answered, or couldn't (none): its groups are made if the tabs are still those it was asked about, else
    /// the tabs are grouped by site.
    pub fn finish(&mut self, b: &mut Browser, run: &Run, answer: Option<&Value>) -> Outcome {
        self.running.remove(&run.space_id);
        let shows = b.windows.get(&run.window_id).map(|w| &w.space_id);
        if shows != Some(&run.space_id) {
            return Outcome::Gone;
        }
        let mut now = b.tidy_candidates(&run.window_id, Some(&run.space_id));
        now.truncate(MAX_TIDY_TABS);
        let (plan, by_model) = run.proposed_plan(b, &now, answer);
        self.apply(b, run, now, plan, by_model)
    }

    fn apply(
        &mut self,
        b: &mut Browser,
        run: &Run,
        now: Vec<String>,
        plan: TabTidyPlan,
        by_model: bool,
    ) -> Outcome {
        let groups = b.record_sidebar_edit(Some(&run.window_id), |b| {
            b.tidy_tabs(&run.window_id, Some(plan))
        });
        let loose = b.tidy_candidates(&run.window_id, Some(&run.space_id));
        self.tidied
            .insert(run.space_id.clone(), loose.into_iter().collect());
        if groups == 0 {
            return Outcome::Nothing;
        }
        let moved = now
            .iter()
            .filter(|id| b.groups.values().any(|g| g.tab_ids.contains(id)))
            .count();
        Outcome::Tidied {
            groups,
            moved,
            by_model,
        }
    }
}

pub struct Preview {
    pub plan: TabTidyPlan,
    pub candidates: Vec<String>,
    urls: HashMap<String, String>,
    by_model: bool,
}

impl Run {
    fn proposed_plan(
        &self,
        b: &Browser,
        ids: &[String],
        answer: Option<&Value>,
    ) -> (TabTidyPlan, bool) {
        let model = answer
            .filter(|_| ids == self.tab_ids)
            .and_then(proposals)
            .map(|p| self.plan(&p))
            .filter(|p| !p.new_groups.is_empty() || !p.joins.is_empty());
        match model {
            Some(plan) => (plan, true),
            None => (b.site_tidy_plan(ids), false),
        }
    }

    fn plan(&self, proposals: &[Proposal]) -> TabTidyPlan {
        let names: Vec<String> = self.groups.iter().map(|(_, name)| name.clone()).collect();
        let made = plan(proposals, self.tab_ids.len(), &names);
        let ids = |tabs: &[usize]| tabs.iter().map(|i| self.tab_ids[*i].clone()).collect();
        TabTidyPlan {
            new_groups: made
                .new_groups
                .iter()
                .map(|(name, tabs)| (Some(name.clone()), ids(tabs)))
                .collect(),
            joins: made
                .joins
                .iter()
                .map(|(group, tabs)| (self.groups[*group].0.clone(), ids(tabs)))
                .collect(),
        }
    }
}

/// What the window says of a run: a title and a line; none when there's nothing to say.
pub fn outcome_text(outcome: &Outcome) -> Option<(&'static str, String)> {
    match outcome {
        Outcome::Tidied { groups, moved, .. } => Some((
            "Tabs tidied",
            format!(
                "{} sorted into {}.",
                plural(*moved, "tab"),
                plural(*groups, "group")
            ),
        )),
        Outcome::Nothing => Some((
            "Nothing to tidy",
            "These tabs have too little in common to group.".to_owned(),
        )),
        Outcome::Gone => None,
    }
}

// MARK: The divider's wave (TidySquiggleView)

/// Numbers measured on Arc 1.171 (SquiggleDivider): the wave's length and height in points, its periods a second, and
/// the seconds it takes to rise and to flatten.
pub const WAVE_PERIOD: f64 = 12.75;
pub const WAVE_AMPLITUDE: f64 = 3.;
pub const WAVE_CYCLES_PER_SECOND: f64 = 5.;
pub const WAVE_RAMP_SECONDS: f64 = 0.4;

/// PinnedDivider's useTrailing: visibility follows Reduce Motion, while the retained native wave follows the run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DividerWave {
    wave: Wave,
    visible: bool,
    hide_at: Option<f64>,
}

impl DividerWave {
    pub fn update(&mut self, running: bool, reduced: bool, now: f64) -> Option<Wave> {
        if running && !reduced {
            self.visible = true;
            self.hide_at = None;
        } else if self.visible && self.hide_at.is_none() {
            self.hide_at = Some(now + WAVE_RAMP_SECONDS);
        }
        if self.hide_at.is_some_and(|at| now >= at) {
            self.visible = false;
        }
        if !self.visible {
            self.wave = Wave::default();
            return None;
        }
        self.wave.set_running(running, now);
        Some(self.wave)
    }

    pub fn shown(&self, now: f64) -> bool {
        self.visible && self.hide_at.is_none_or(|at| now < at)
    }
}

/// The divider's line while Tidy works: it becomes a sine wave travelling left, and flattens once the answer is in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wave {
    running: bool,
    /// When it last turned on or off, and how high it was then (0 to 1).
    since: f64,
    from: f64,
    started: f64,
}

impl Wave {
    /// Turns the wave on or off at `now` (seconds).
    pub fn set_running(&mut self, running: bool, now: f64) {
        if running == self.running {
            return;
        }
        let height = self.height(now);
        if running && height == 0. {
            self.started = now;
        }
        *self = Self {
            running,
            since: now,
            from: height,
            started: self.started,
        };
    }

    /// How high it is now, 0 (flat) to 1.
    pub fn height(&self, now: f64) -> f64 {
        let t = ((now - self.since) / WAVE_RAMP_SECONDS).clamp(0., 1.);
        let to = if self.running { 1. } else { 0. };
        self.from + (to - self.from) * t
    }

    /// Whether it's drawn instead of the line: while it runs, and on its way back to flat.
    pub fn shown(&self, now: f64) -> bool {
        self.running || self.height(now) > 0.
    }

    /// The line's points over `width` points, as (x, offset from the middle).
    pub fn points(&self, width: f64, now: f64) -> Vec<(f64, f64)> {
        let height = self.height(now) * WAVE_AMPLITUDE;
        let shift = ((now - self.started) * WAVE_CYCLES_PER_SECOND).fract() * WAVE_PERIOD;
        let steps = (width * 2.).floor().max(0.) as usize;
        (0..=steps)
            .map(|i| {
                let x = i as f64 * 0.5;
                let phase = std::f64::consts::TAU * (x + shift) / WAVE_PERIOD;
                (x, height * phase.sin())
            })
            .collect()
    }
}
