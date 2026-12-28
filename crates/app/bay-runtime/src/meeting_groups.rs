//! A call's tabs in a group named for its meeting (activity/meetingGroups.ts): a call's tab joins its meeting's group
//! or starts one, the links it opens join it too, Join opens the call (and the invitation's links), and a group left
//! alone half an hour after its meeting ends is closed.

use std::collections::HashMap;

use bay_state::store::{Browser, NewTab, is_incognito_space};

use crate::live_doc::{MeetingGroup, MeetingGroups};
use crate::meetings::{CalendarEvent, event_for_call, is_calendar_url, meeting_of, related_links};

/// A call group's name when no event matches (MEETING_FALLBACK_TITLE).
pub const FALLBACK_TITLE: &str = "Meeting";
/// How long an ended meeting's group stays unused before it closes (MEETING_CLEANUP_IDLE_MS).
pub const CLEANUP_IDLE_MS: f64 = 30. * 60_000.;
/// How often the ended groups are looked at.
pub const SWEEP_EVERY_MS: f64 = 30_000.;

/// The window a call opens in (frontWindow): the focused main window, else the frontmost; never a private window or a
/// Little Bay.
pub fn front_window(b: &Browser) -> Option<String> {
    b.ui.focused_window_id
        .clone()
        .filter(|w| is_main(b, w))
        .or_else(|| b.window_order.iter().find(|w| is_main(b, w)).cloned())
}

/// A main window: neither private nor a Little Bay.
pub fn is_main(b: &Browser, window_id: &str) -> bool {
    b.windows
        .get(window_id)
        .is_some_and(|w| !w.incognito && !w.is_small())
}

/// Only regular, existing tab groups belong in the live document.
pub fn regular_groups(b: &Browser, groups: &MeetingGroups) -> MeetingGroups {
    groups
        .iter()
        .filter(|(_, meeting)| {
            b.groups
                .get(&meeting.group_id)
                .is_some_and(|group| !is_incognito_space(&group.space_id))
        })
        .map(|(id, meeting)| (id.clone(), meeting.clone()))
        .collect()
}

/// Where a call's tab belongs: a group (`add`: it isn't in it yet), none, or a new one to make.
enum Target {
    Group { id: String, add: bool },
    New(MeetingGroup),
}

fn target(
    b: &Browser,
    groups: &MeetingGroups,
    tab_id: &str,
    event: Option<&CalendarEvent>,
    events: &[CalendarEvent],
    now: f64,
) -> Target {
    let none = Target::Group {
        id: String::new(),
        add: false,
    };
    let Some(tab) = b.tabs.get(tab_id) else {
        return none;
    };
    let Some(call) = meeting_of(&tab.url) else {
        return none;
    };
    // A pinned page never joins a group.
    if tab.pinned_page() || is_incognito_space(&tab.space_id) {
        return none;
    }
    if let Some(current) = b.group_of(tab_id) {
        let id = if groups.contains_key(&current.id) {
            current.id.clone()
        } else {
            String::new()
        };
        return Target::Group { id, add: false };
    }
    let matched = event.or_else(|| event_for_call(events, &tab.url, now));
    let same = groups.values().find(|m| {
        let (Some(g), call_tab) = (b.groups.get(&m.group_id), b.tabs.get(&m.call_tab_id)) else {
            return false;
        };
        g.space_id == tab.space_id
            && m.ended_at.is_none()
            && ((m.occurrence.is_some()
                && m.occurrence.as_deref() == matched.map(|e| e.occurrence.as_str()))
                || call_tab
                    .and_then(|t| meeting_of(&t.url))
                    .is_some_and(|c| c.key == call.key))
    });
    if let Some(same) = same {
        return Target::Group {
            id: same.group_id.clone(),
            add: true,
        };
    }
    Target::New(MeetingGroup {
        group_id: String::new(),
        call_tab_id: tab_id.to_owned(),
        occurrence: matched.map(|e| e.occurrence.clone()),
        title: matched
            .map(|e| e.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| FALLBACK_TITLE.to_owned()),
        start: matched.map(|e| e.start),
        end: matched.map(|e| e.end),
        ended_at: None,
    })
}

/// Puts a call's tab in its meeting's group, making one when there's none (groupCallInStore); the group's id, or ""
/// when the tab doesn't go in one.
pub fn group_call(
    b: &mut Browser,
    groups: &mut MeetingGroups,
    tab_id: &str,
    event: Option<&CalendarEvent>,
    events: &[CalendarEvent],
    now: f64,
) -> String {
    match target(b, groups, tab_id, event, events, now) {
        Target::Group { id, add } => {
            if add {
                b.add_tabs_to_group(&id, &[tab_id.to_owned()]);
            }
            id
        }
        Target::New(meeting) => {
            let Some(id) = b.create_group(&[tab_id.to_owned()], Some(&meeting.title), None, None)
            else {
                return String::new();
            };
            groups.insert(
                id.clone(),
                MeetingGroup {
                    group_id: id.clone(),
                    ..meeting
                },
            );
            id
        }
    }
}

/// Joins a meeting in a main window (joinMeetingInStore): the call's tab, grouped when the setting says so, with the
/// invitation's other links behind it when `open_all`; the call's tab is shown.
pub fn join_meeting(
    b: &mut Browser,
    groups: &mut MeetingGroups,
    window_id: &str,
    event: &CalendarEvent,
    join_url: &str,
    open_all: bool,
) -> Option<String> {
    if b.windows.get(window_id).is_none_or(|w| w.incognito) {
        return None;
    }
    b.opening_together(|b| open_meeting(b, groups, window_id, event, join_url, open_all))
}

fn open_meeting(
    b: &mut Browser,
    groups: &mut MeetingGroups,
    window_id: &str,
    event: &CalendarEvent,
    join_url: &str,
    open_all: bool,
) -> Option<String> {
    let call = b.new_tab(
        window_id,
        NewTab {
            url: Some(join_url.to_owned()),
            ..Default::default()
        },
    )?;
    let now = b.now();
    let auto = b
        .settings
        .value("autoGroupMeetingTabs")
        .and_then(|v| v.as_bool())
        != Some(false);
    let grouped = if auto {
        group_call(b, groups, &call, Some(event), &[], now)
    } else {
        String::new()
    };
    if open_all {
        for url in related_links(event) {
            let Some(id) = b.new_tab(
                window_id,
                NewTab {
                    url: Some(url),
                    background: true,
                    opener_id: Some(call.clone()),
                    ..Default::default()
                },
            ) else {
                continue;
            };
            if !grouped.is_empty() && b.group_of(&id).is_none() {
                b.add_tabs_to_group(&grouped, &[id]);
            }
        }
    }
    b.activate(&call, Some(window_id));
    Some(call)
}

/// Each tab's address and whether it's a favorite, as the last look saw them.
pub type Seen = HashMap<String, (String, bool)>;

/// What a look at the store's changes did.
#[derive(Debug, Default, PartialEq)]
pub struct Followed {
    /// The call groups changed.
    pub groups: bool,
    /// A calendar was just made a favorite, in this window, and alerts were never offered (offerAlerts).
    pub offer_alerts: Option<String>,
}

/// Whether a tab came, went, or changed its address or pin since `seen` (all of them before the first look): what
/// `follow` acts on.
pub fn tabs_moved(b: &Browser, seen: Option<&Seen>) -> bool {
    seen.is_none_or(|seen| {
        seen.len() != b.tabs.len()
            || b.tabs.values().any(|t| {
                seen.get(&t.id)
                    .is_none_or(|(url, pinned)| *url != t.url || *pinned != t.pinned)
            })
    })
}

/// Follows the tabs that changed since `seen` (startMeetingGroups' watcher): a tab that went to a call joins its
/// group, a tab a call group's tab opened joins that group, and a calendar made a favorite offers the alerts. The
/// first look (no `seen` yet) only takes note.
pub fn follow(
    b: &mut Browser,
    groups: &mut MeetingGroups,
    seen: &mut Option<Seen>,
    events: &[CalendarEvent],
    prompted: bool,
) -> Followed {
    let Some(before) = seen.as_mut() else {
        *seen = Some(
            b.tabs
                .values()
                .map(|t| (t.id.clone(), (t.url.clone(), t.pinned)))
                .collect(),
        );
        return Followed::default();
    };
    let now = b.now();
    type ChangedTab = (String, String, bool, Option<(String, bool)>);
    // Collect only the tabs that were added or whose url/pinned changed, updating `before` in place.
    let mut changed: Vec<ChangedTab> = Vec::new();
    for t in b.tabs.values() {
        match before.get_mut(&t.id) {
            Some((old_url, old_pinned)) if *old_url == t.url && *old_pinned == t.pinned => {}
            Some((old_url, old_pinned)) => {
                let prev = (std::mem::replace(old_url, t.url.clone()), *old_pinned);
                *old_pinned = t.pinned;
                changed.push((t.id.clone(), t.url.clone(), t.pinned, Some(prev)));
            }
            None => {
                before.insert(t.id.clone(), (t.url.clone(), t.pinned));
                changed.push((t.id.clone(), t.url.clone(), t.pinned, None));
            }
        }
    }
    if before.len() != b.tabs.len() {
        before.retain(|id, _| b.tabs.contains_key(id));
    }
    if changed.is_empty() {
        return Followed::default();
    }
    let auto = b
        .settings
        .value("autoGroupMeetingTabs")
        .and_then(|v| v.as_bool())
        != Some(false);
    let mut out = Followed::default();
    let before_groups = groups.clone();
    for (id, url, pinned, was) in &changed {
        if b.tabs
            .get(id)
            .is_none_or(|tab| is_incognito_space(&tab.space_id))
        {
            continue;
        }
        if auto
            && !*pinned
            && meeting_of(url).is_some()
            && was.as_ref().is_none_or(|(u, _)| meeting_of(u).is_none())
        {
            group_call(b, groups, id, None, events, now);
        }
        if was.is_none() && b.group_of(id).is_none() {
            let opener = b
                .tabs
                .get(id)
                .and_then(|t| t.opener_id.as_deref())
                .and_then(|o| b.group_of(o))
                .map(|g| g.id.clone());
            if let Some(group) =
                opener.filter(|g| groups.get(g).is_some_and(|m| m.ended_at.is_none()))
            {
                b.add_tabs_to_group(&group, std::slice::from_ref(id));
            }
        }
        if *pinned
            && is_calendar_url(url)
            && was.as_ref().is_none_or(|(_, p)| !p)
            && !prompted
            && out.offer_alerts.is_none()
        {
            out.offer_alerts = b.tabs.get(id).map(|t| t.window_id.clone());
        }
    }
    out.groups = *groups != before_groups;
    out
}

/// What a sweep did: the call groups changed, the store changed.
#[derive(Debug, Default, PartialEq)]
pub struct Swept {
    pub groups: bool,
    pub store: bool,
}

/// The sweep of the call groups (tick): a group gone is forgotten, a meeting past its end (or, with no end, a call
/// left) has ended, and an ended meeting's group nobody has used for half an hour, none of its tabs shown or playing,
/// closes.
pub fn sweep(b: &mut Browser, groups: &mut MeetingGroups, now: f64) -> Swept {
    let mut out = Swept::default();
    let ids: Vec<String> = groups.keys().cloned().collect();
    for id in ids {
        let Some(m) = groups.get(&id).cloned() else {
            continue;
        };
        let Some(g) = b.groups.get(&m.group_id).cloned() else {
            groups.shift_remove(&id);
            out.groups = true;
            continue;
        };
        let Some(ended_at) = m.ended_at else {
            let left = b
                .tabs
                .get(&m.call_tab_id)
                .is_none_or(|t| meeting_of(&t.url).is_none());
            if m.end.map_or(left, |end| now >= end) {
                if let Some(m) = groups.get_mut(&id) {
                    m.ended_at = Some(now);
                }
                out.groups = true;
            }
            continue;
        };
        let shown: Vec<String> = b
            .windows
            .values()
            .filter(|w| w.space_id == g.space_id)
            .filter_map(|w| b.active_tab_id(&w.id, None))
            .collect();
        let busy = g
            .tab_ids
            .iter()
            .any(|t| shown.contains(t) || b.live.get(t).is_some_and(|l| l.playing_audio));
        let last_use = g
            .tab_ids
            .iter()
            .filter_map(|t| b.tabs.get(t))
            .map(|t| t.last_active_at.0)
            .fold(ended_at, f64::max);
        if !busy && now - last_use >= CLEANUP_IDLE_MS {
            groups.shift_remove(&id);
            b.close_group(&m.group_id);
            out.groups = true;
            out.store = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{Clock, CreateWindow};

    fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(std::cell::Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow::default());
        (b, w)
    }

    fn open(b: &mut Browser, w: &str, url: &str, opener: Option<&str>) -> String {
        b.new_tab(
            w,
            NewTab {
                url: Some(url.into()),
                opener_id: opener.map(str::to_owned),
                ..Default::default()
            },
        )
        .unwrap()
    }

    const CALL: &str = "https://meet.google.com/abc-defg-hij";

    #[test]
    fn meeting_falls_back_to_a_regular_window_when_a_private_window_is_focused() {
        let (mut b, main) = browser();
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        b.ui.focused_window_id = Some(private);
        assert_eq!(front_window(&b), Some(main));
    }

    #[test]
    fn private_calls_never_create_or_persist_meeting_metadata() {
        let (mut b, _) = browser();
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], false);
        let tab = open(&mut b, &private, CALL, None);
        let event = CalendarEvent {
            occurrence: "private@1".into(),
            title: "Private meeting".into(),
            ..Default::default()
        };
        let now = b.now();
        assert!(group_call(&mut b, &mut groups, &tab, Some(&event), &[], now).is_empty());
        assert!(!follow(&mut b, &mut groups, &mut seen, &[event], false).groups);
        assert!(b.group_of(&tab).is_none());
        assert!(groups.is_empty());

        // Old private records cannot cross the persistence boundary either.
        let id = b
            .create_group(
                std::slice::from_ref(&tab),
                Some("Private meeting"),
                None,
                None,
            )
            .unwrap();
        groups.insert(
            id.clone(),
            MeetingGroup {
                group_id: id,
                call_tab_id: tab,
                ..Default::default()
            },
        );
        let persisted = regular_groups(&b, &groups);
        let doc = crate::live_doc::with_meeting_groups(None, &persisted);
        assert!(crate::live_doc::meeting_groups(Some(&doc)).is_empty());
        assert!(!doc.contains("Private meeting"));
    }

    // 3e870eca4: rewrite a legacy document containing every ordering of
    // three regular, private or orphaned records, including repeated kinds.
    #[test]
    fn rewriting_meeting_groups_removes_only_private_and_missing_records() {
        use crate::live_doc::{meeting_groups, with_meeting_groups};

        for case in 0..27 {
            let (mut b, main) = browser();
            let private = b.create_window(CreateWindow {
                incognito: true,
                ..Default::default()
            });
            let mut legacy = MeetingGroups::new();
            let mut expected = MeetingGroups::new();
            for slot in 0..3 {
                let kind = case / 3_i32.pow(slot) % 3;
                let mut record = MeetingGroup {
                    title: format!("meeting-{slot}"),
                    occurrence: Some(format!("event-{slot}@1")),
                    ..Default::default()
                };
                if kind == 2 {
                    record.group_id = format!("missing-{slot}");
                    record.call_tab_id = format!("closed-{slot}");
                } else {
                    let window = if kind == 0 { &main } else { &private };
                    record.call_tab_id = open(&mut b, window, CALL, None);
                    record.group_id = b
                        .create_group(
                            std::slice::from_ref(&record.call_tab_id),
                            Some(&record.title),
                            None,
                            None,
                        )
                        .unwrap();
                }
                if kind == 0 {
                    expected.insert(record.group_id.clone(), record.clone());
                }
                legacy.insert(record.group_id.clone(), record);
            }
            let old = with_meeting_groups(None, &legacy);
            let filtered = regular_groups(&b, &meeting_groups(Some(&old)));
            let rewritten = with_meeting_groups(Some(&old), &filtered);
            assert_eq!(meeting_groups(Some(&rewritten)), expected, "case {case}");
            for (id, record) in &legacy {
                if !expected.contains_key(id) {
                    assert!(!rewritten.contains(&record.title), "case {case}");
                    assert!(
                        !rewritten.contains(record.occurrence.as_ref().unwrap()),
                        "case {case}"
                    );
                }
            }
        }
    }

    #[test]
    fn groups_a_call_and_reuses_its_group() {
        let (mut b, w) = browser();
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        let first = open(&mut b, &w, CALL, None);
        assert!(follow(&mut b, &mut groups, &mut seen, &[], true).groups);
        let group = b.group_of(&first).unwrap().clone();
        assert_eq!(groups[&group.id].call_tab_id, first);
        assert_eq!(group.name, FALLBACK_TITLE);
        let second = open(&mut b, &w, CALL, None);
        let related = open(&mut b, &w, "https://example.com/notes", Some(&first));
        follow(&mut b, &mut groups, &mut seen, &[], true);
        assert_eq!(b.group_of(&second).unwrap().id, group.id);
        assert_eq!(b.group_of(&related).unwrap().id, group.id);
        assert_eq!(b.groups.len(), 1);
    }

    #[test]
    fn only_a_tab_moving_wakes_the_follow() {
        let (mut b, w) = browser();
        let tab = open(&mut b, &w, "https://example.com/", None);
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        assert!(tabs_moved(&b, seen.as_ref()));
        follow(&mut b, &mut groups, &mut seen, &[], true);
        assert!(!tabs_moved(&b, seen.as_ref()));
        b.activate(&tab, Some(&w));
        assert!(
            !tabs_moved(&b, seen.as_ref()),
            "showing a tab moves nothing"
        );
        b.tabs.get_mut(&tab).unwrap().url = CALL.into();
        assert!(tabs_moved(&b, seen.as_ref()));
        follow(&mut b, &mut groups, &mut seen, &[], true);
        b.tabs.get_mut(&tab).unwrap().pinned = true;
        assert!(tabs_moved(&b, seen.as_ref()));
        follow(&mut b, &mut groups, &mut seen, &[], true);
        open(&mut b, &w, "https://example.org/", None);
        assert!(tabs_moved(&b, seen.as_ref()));
    }

    #[test]
    fn the_first_look_only_takes_note() {
        let (mut b, w) = browser();
        let tab = open(&mut b, &w, CALL, None);
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        assert!(b.group_of(&tab).is_none());
        b.update_settings([("autoGroupMeetingTabs".to_owned(), serde_json::json!(false))]);
        open(&mut b, &w, CALL, None);
        assert!(!follow(&mut b, &mut groups, &mut seen, &[], true).groups);
    }

    #[test]
    fn names_the_group_for_its_event() {
        let (mut b, w) = browser();
        let now = b.now();
        let event = CalendarEvent {
            occurrence: "design@1".into(),
            title: "Design review".into(),
            start: now - 60_000.,
            end: now + 30. * 60_000.,
            location: CALL.into(),
            ..Default::default()
        };
        let mut groups = MeetingGroups::new();
        let call = join_meeting(&mut b, &mut groups, &w, &event, CALL, false).unwrap();
        let group = b.group_of(&call).unwrap();
        assert_eq!(group.name, "Design review");
        assert_eq!(groups[&group.id].occurrence.as_deref(), Some("design@1"));
        assert_eq!(b.active_tab_id(&w, None).as_deref(), Some(call.as_str()));
    }

    #[test]
    fn open_all_opens_the_invitations_links_in_the_group() {
        let (mut b, w) = browser();
        let event = CalendarEvent {
            occurrence: "e@1".into(),
            title: "Review".into(),
            notes: format!("Spec: https://docs.example.com/spec\nJoin: {CALL}"),
            ..Default::default()
        };
        let mut groups = MeetingGroups::new();
        let call = join_meeting(&mut b, &mut groups, &w, &event, CALL, true).unwrap();
        let group = b.group_of(&call).unwrap();
        assert_eq!(group.tab_ids.len(), 2);
        assert!(
            group
                .tab_ids
                .iter()
                .any(|t| b.tabs[t].url == "https://docs.example.com/spec")
        );
    }

    #[test]
    fn hidden_spaces_do_not_keep_an_ended_call_busy() {
        let (mut b, w) = browser();
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        let call = open(&mut b, &w, CALL, None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        let group = b.group_of(&call).unwrap().id.clone();
        groups.get_mut(&group).unwrap().ended_at = Some(b.now());
        let later = b.now() + CLEANUP_IDLE_MS + 1.;
        assert!(!sweep(&mut b, &mut groups, later).store);
        let other = b.create_space("Other", None, None, None, None);
        b.switch_space(&w, &other);
        assert!(sweep(&mut b, &mut groups, later).store);
    }

    #[test]
    fn closes_an_ended_meetings_group_left_alone() {
        let (mut b, w) = browser();
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        let call = open(&mut b, &w, CALL, None);
        follow(&mut b, &mut groups, &mut seen, &[], true);
        open(&mut b, &w, "https://example.com/", None);
        let group = b.group_of(&call).unwrap().id.clone();
        let now = b.now();
        // No end: the meeting ends when its call is left.
        assert!(!sweep(&mut b, &mut groups, now).groups);
        b.tabs.get_mut(&call).unwrap().url = "https://example.com/after".into();
        assert!(sweep(&mut b, &mut groups, now).groups);
        assert_eq!(groups[&group].ended_at, Some(now));
        // Ended, but its tab was used lately: it stays.
        assert!(!sweep(&mut b, &mut groups, now + 60_000.).store);
        let old = now - CLEANUP_IDLE_MS - 60_000.;
        b.tabs.get_mut(&call).unwrap().last_active_at.0 = old;
        groups.get_mut(&group).unwrap().ended_at = Some(old);
        assert!(sweep(&mut b, &mut groups, now).store);
        assert!(!b.groups.contains_key(&group));
        assert!(!b.tabs.contains_key(&call));
        assert!(groups.is_empty());
    }

    #[test]
    fn a_pinned_calendar_offers_the_alerts_once() {
        let (mut b, w) = browser();
        let (mut groups, mut seen) = (MeetingGroups::new(), None);
        follow(&mut b, &mut groups, &mut seen, &[], false);
        let cal = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://calendar.google.com/".into()),
                    pinned: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        let offered = follow(&mut b, &mut groups, &mut seen, &[], false);
        assert_eq!(
            offered.offer_alerts.as_deref(),
            Some(b.tabs[&cal].window_id.as_str())
        );
        b.tabs.get_mut(&cal).unwrap().url = "https://calendar.google.com/r/week".into();
        assert_eq!(
            follow(&mut b, &mut groups, &mut seen, &[], false).offer_alerts,
            None
        );
    }
}
