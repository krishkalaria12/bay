//! A folder's refresh and when it's due (activity/activityService.ts, activityEngine.ts): each source asked on its own,
//! so one that fails cannot erase another's items, what the answers do to the folder, and what its status reads.

use std::collections::{BTreeMap, HashSet};

use crate::sources::source_info;
use crate::store::LiveState;
use crate::types::{
    CompletionState, FolderKind, FolderState, LiveError, LiveErrorKind, LiveFolder, LiveItem,
    Section, StatusError,
};

/// How often a kind of folder refreshes (REFRESH_INTERVAL_MS).
pub fn refresh_interval_ms(kind: FolderKind) -> i64 {
    match kind {
        FolderKind::PullRequests => 3 * 60_000,
        FolderKind::Documents => 10 * 60_000,
        FolderKind::Feed => crate::feed::INTERVAL_MS,
    }
}

/// How old a folder may be when a window comes forward (STALE_ON_FOCUS_MS).
pub const STALE_ON_FOCUS_MS: i64 = 60_000;
/// How long an item that left shows its end (COMPLETION_MS).
pub const COMPLETION_MS: u64 = 2600;
/// The sweep's period: the app asks for the folders that are stale, not for all of them.
pub const SWEEP_MS: u64 = 30_000;
/// How long after the launch the first refresh waits: the app is still starting.
pub const FIRST_REFRESH_MS: u64 = 2_500;
/// After the person leaves an item's tab, its folder refreshes this much later, at most once per NUDGE_EVERY_MS.
pub const NUDGE_DELAY_MS: u64 = 3_000;
pub const NUDGE_EVERY_MS: i64 = 20_000;

fn section_order(s: Option<Section>) -> u8 {
    match s.unwrap_or(Section::Authored) {
        Section::Authored => 0,
        Section::Review => 1,
        Section::Team => 2,
    }
}

/// Items by section, then the most recently updated first (order).
pub fn order(mut items: Vec<LiveItem>) -> Vec<LiveItem> {
    items.sort_by(|a, b| {
        section_order(a.section)
            .cmp(&section_order(b.section))
            .then(b.updated_at.cmp(&a.updated_at))
    });
    items
}

/// Whether a folder's last refresh is `max_age` old or more, or it has none (due).
pub fn due(state: &LiveState, folder_id: &str, max_age: i64, now: i64) -> bool {
    if let Some(folder) = state
        .folders
        .get(folder_id)
        .filter(|f| f.kind == FolderKind::Feed)
    {
        return folder.feed_due(now, false);
    }
    state.folders.contains_key(folder_id)
        && state
            .status
            .get(folder_id)
            .and_then(|s| s.last_fetch)
            .is_none_or(|last| now - last >= max_age)
}

/// The folders the sweep asks for: those past their kind's interval.
pub fn due_folders(state: &LiveState, now: i64) -> Vec<String> {
    state
        .folder_order
        .iter()
        .filter(|id| {
            state
                .folders
                .get(*id)
                .is_some_and(|f| due(state, id, refresh_interval_ms(f.kind), now))
        })
        .cloned()
        .collect()
}

/// What a folder had when its refresh began: its items, those leaving, and whether it had fetched.
#[derive(Clone, Debug, Default)]
pub struct Before {
    pub items: Vec<LiveItem>,
    pub animating: HashSet<String>,
    pub had_fetch: bool,
}

impl Before {
    /// The folder as it is now, its status set to show it's refreshing.
    pub fn begin(state: &mut LiveState, folder_id: &str) -> Self {
        let had_fetch = state
            .status
            .get(folder_id)
            .and_then(|s| s.last_fetch)
            .is_some();
        state.set_state(
            folder_id,
            if had_fetch {
                FolderState::Updating
            } else {
                FolderState::Initializing
            },
        );
        Self {
            items: state.items_of(folder_id).to_vec(),
            animating: state
                .completing
                .get(folder_id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect(),
            had_fetch,
        }
    }
}

/// The sources' answers together: what the folder shows next, and the sources that failed. A source that failed
/// keeps the items it had.
#[derive(Clone, Debug, Default)]
pub struct Fetched {
    pub next: Vec<LiveItem>,
    pub failed: Vec<(String, LiveError)>,
}

pub fn collect(
    before: &Before,
    results: Vec<(String, Result<Vec<LiveItem>, LiveError>)>,
) -> Fetched {
    let mut out = Fetched::default();
    for (source, result) in results {
        match result {
            Ok(items) => out.next.extend(items),
            Err(error) => {
                out.next.extend(
                    before
                        .items
                        .iter()
                        .filter(|it| it.source == source && !before.animating.contains(&it.id))
                        .cloned(),
                );
                out.failed.push((source, error));
            }
        }
    }
    out
}

/// The items that left the folder from sources that answered: their sources say what became of them. One the folder no
/// longer asks for (its source or its section is off) says nothing by leaving.
pub fn missing(
    folder: &LiveFolder,
    before: &Before,
    fetched: &Fetched,
) -> BTreeMap<String, Vec<LiveItem>> {
    let ids: HashSet<&str> = fetched.next.iter().map(|it| it.id.as_str()).collect();
    let mut out: BTreeMap<String, Vec<LiveItem>> = BTreeMap::new();
    for it in &before.items {
        if !ids.contains(it.id.as_str())
            && !before.animating.contains(&it.id)
            && !fetched.failed.iter().any(|(s, _)| *s == it.source)
            && folder.sources.contains(&it.source)
            && folder.filters.shows(it.section)
        {
            out.entry(it.source.clone()).or_default().push(it.clone());
        }
    }
    out
}

fn describe(source: &str, error: &LiveError) -> StatusError {
    StatusError {
        kind: error.kind,
        message: error.message.clone(),
        source: source.to_owned(),
    }
}

/// What a refresh that landed leaves to do: the items leaving (to finish after COMPLETION_MS), and the sources that
/// answered (None: none did on a first try, and what answered last is as it was).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    pub leaving: Vec<String>,
    pub answered: Option<HashSet<String>>,
}

/// The refresh lands in the folder (the end of runFolder). `last_sources`: the sources that answered last time, so an
/// item from one answering for the first time isn't shown as new. None when nothing was written (the folder went
/// while it ran).
pub fn settle(
    state: &mut LiveState,
    folder_id: &str,
    before: &Before,
    fetched: Fetched,
    gone: &BTreeMap<String, CompletionState>,
    last_sources: Option<&HashSet<String>>,
    now: i64,
) -> Option<Settled> {
    let folder = state.folders.get(folder_id)?.clone();
    let first_failure = fetched.failed.first().cloned();
    if let Some((source, error)) = &first_failure
        && fetched.failed.len() == folder.sources.len()
        && before.items.is_empty()
        && !before.had_fetch
    {
        state.set_error(folder_id, describe(source, error));
        return Some(Settled {
            leaving: Vec::new(),
            answered: None,
        });
    }
    let quiet: HashSet<String> = last_sources.map_or_else(HashSet::new, |last| {
        fetched
            .next
            .iter()
            .filter(|it| !last.contains(&it.source))
            .map(|it| it.id.clone())
            .collect()
    });
    let answered: HashSet<String> = folder
        .sources
        .iter()
        .filter(|id| !fetched.failed.iter().any(|(s, _)| s == *id))
        .cloned()
        .collect();
    state.apply_fetch(folder_id, order(fetched.next), gone, now, &quiet);
    if let Some((source, error)) = &first_failure {
        state.set_error(folder_id, describe(source, error));
    }
    Some(Settled {
        leaving: gone.keys().cloned().collect(),
        answered: Some(answered),
    })
}

/// What a folder's status says (statusText).
pub fn status_text(state: &LiveState, folder_id: &str, now: i64) -> String {
    if let Some(folder) = state
        .folders
        .get(folder_id)
        .filter(|f| f.kind == FolderKind::Feed)
    {
        if folder.feed_paused() {
            return "Refresh paused".into();
        }
        if !state.status.contains_key(folder_id) {
            return "Waiting for refresh".into();
        }
    }
    let Some(st) = state.status.get(folder_id) else {
        return "Loading…".into();
    };
    match st.state {
        FolderState::Initializing => return "Loading…".into(),
        FolderState::Updating => return "Updating…".into(),
        _ => {}
    }
    if let Some(error) = &st.error {
        return error_text(error.kind, &error.source);
    }
    let Some(last) = st.last_fetch else {
        return "Not updated yet".into();
    };
    let min = (now - last).div_euclid(60_000);
    if min < 1 {
        "Updated just now".into()
    } else if min < 60 {
        format!("Updated {min} min ago")
    } else {
        format!("Updated {} hr ago", min / 60)
    }
}

/// What a failure tells the person to do (errorText).
pub fn error_text(kind: LiveErrorKind, source: &str) -> String {
    if source == "feed" {
        return "Couldn’t update feed. Check the address or try again later.".into();
    }
    let name = source_info(source).name;
    match kind {
        LiveErrorKind::NotConfigured => format!("Connect {name} in Settings"),
        LiveErrorKind::SignedOut => format!("Sign back in to {name}"),
        LiveErrorKind::Sso => format!("{name} needs single sign-on for this organization"),
        LiveErrorKind::RateLimited => {
            format!("{name} rate limit exceeded. Try again in a few minutes.")
        }
        LiveErrorKind::Network => format!("Couldn’t connect to {name}"),
        LiveErrorKind::Other => format!("We’re having trouble connecting to {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(source: &str, id: &str) -> LiveItem {
        LiveItem {
            id: format!("{source}:{id}"),
            source: source.into(),
            url: String::new(),
            title: id.into(),
            subtitle: String::new(),
            icon: None,
            updated_at: 1,
            section: Some(Section::Authored),
            pr: None,
            doc: None,
        }
    }

    fn folder(state: &mut LiveState) -> String {
        state.create_folder(
            "lf".into(),
            "s",
            FolderKind::PullRequests,
            Some(vec!["github".into(), "bitbucket".into()]),
            0,
        )
    }

    fn run(
        state: &mut LiveState,
        id: &str,
        github: Result<Vec<LiveItem>, LiveError>,
        now: i64,
    ) -> Option<Settled> {
        let before = Before::begin(state, id);
        let fetched = collect(
            &before,
            vec![
                ("github".into(), github),
                ("bitbucket".into(), Ok(vec![item("bitbucket", "two")])),
            ],
        );
        settle(state, id, &before, fetched, &BTreeMap::new(), None, now)
    }

    #[test]
    fn one_provider_that_fails_cannot_erase_anothers_items() {
        let mut s = LiveState::default();
        let id = folder(&mut s);
        run(&mut s, &id, Err(LiveError::other("GitHub is down")), 1);
        assert_eq!(s.status[&id].state, FolderState::Error);
        assert_eq!(s.items[&id].len(), 1);
        run(&mut s, &id, Ok(vec![item("github", "one")]), 2);
        assert_eq!(s.status[&id].state, FolderState::Idle);
        assert_eq!(s.status[&id].error, None);
        assert_eq!(s.items[&id].len(), 2);
        let answered = run(&mut s, &id, Err(LiveError::other("down again")), 3)
            .unwrap()
            .answered
            .unwrap();
        assert_eq!(s.items[&id].len(), 2, "a failing source keeps what it had");
        assert_eq!(answered, ["bitbucket".to_owned()].into());
    }

    #[test]
    fn a_folder_deleted_while_it_refreshed_writes_nothing() {
        let mut s = LiveState::default();
        let id = folder(&mut s);
        let before = Before::begin(&mut s, &id);
        s.remove_folder(&id);
        let fetched = collect(
            &before,
            vec![("github".into(), Ok(vec![item("github", "late")]))],
        );
        assert!(settle(&mut s, &id, &before, fetched, &BTreeMap::new(), None, 1).is_none());
        assert!(!s.items.contains_key(&id) && !s.status.contains_key(&id));
    }

    #[test]
    fn provider_failures_keep_the_kind_that_tells_how_to_reconnect() {
        let mut s = LiveState::default();
        let id = s.create_folder("lf".into(), "s", FolderKind::PullRequests, None, 0);
        let before = Before::begin(&mut s, &id);
        assert_eq!(s.status[&id].state, FolderState::Initializing);
        let fetched = collect(
            &before,
            vec![(
                "github".into(),
                Err(LiveError::new(
                    LiveErrorKind::SignedOut,
                    "Sign in to GitHub again",
                )),
            )],
        );
        settle(&mut s, &id, &before, fetched, &BTreeMap::new(), None, 1);
        let error = s.status[&id].error.clone().unwrap();
        assert_eq!(
            (error.kind, error.message.as_str(), error.source.as_str()),
            (
                LiveErrorKind::SignedOut,
                "Sign in to GitHub again",
                "github"
            )
        );
        assert_eq!(
            s.status[&id].last_fetch, None,
            "every source failed on the first try: nothing landed"
        );
        assert_eq!(status_text(&s, &id, 1), "Sign back in to GitHub");
    }

    #[test]
    fn items_missing_from_an_answer_are_asked_about_and_leave() {
        let mut s = LiveState::default();
        let id = folder(&mut s);
        run(
            &mut s,
            &id,
            Ok(vec![item("github", "one"), item("github", "two")]),
            1,
        );
        let before = Before::begin(&mut s, &id);
        assert_eq!(s.status[&id].state, FolderState::Updating);
        let fetched = collect(
            &before,
            vec![
                ("github".into(), Ok(vec![item("github", "one")])),
                ("bitbucket".into(), Err(LiveError::other("x"))),
            ],
        );
        let missing = missing(&s.folders[&id], &before, &fetched);
        assert_eq!(
            missing.keys().collect::<Vec<_>>(),
            ["github"],
            "a failed source's items aren't missing"
        );
        for off in ["section", "source"] {
            let mut folder = s.folders[&id].clone();
            match off {
                "section" => folder.filters.authored = false,
                _ => folder.sources.retain(|source| source != "github"),
            }
            assert!(
                super::missing(&folder, &before, &fetched).is_empty(),
                "the {off} is off: its items weren't merged or closed"
            );
        }
        let gone: BTreeMap<String, CompletionState> =
            [("github:two".to_owned(), CompletionState::Merged)].into();
        let settled = settle(&mut s, &id, &before, fetched, &gone, None, 2).unwrap();
        assert_eq!(settled.leaving, ["github:two"]);
        assert_eq!(s.completing[&id], ["github:two"]);
    }

    #[test]
    fn items_order_by_section_then_recency() {
        let mut a = item("github", "a");
        a.section = Some(Section::Team);
        let mut b = item("github", "b");
        b.updated_at = 5;
        let c = item("github", "c");
        let ids: Vec<String> = order(vec![a, c, b]).into_iter().map(|i| i.id).collect();
        assert_eq!(ids, ["github:b", "github:c", "github:a"]);
    }
}
