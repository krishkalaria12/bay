//! Desktop plugin access to the focused public window and the profile it is showing.
//! The caller checks grants and user activation. Resolve ownership again for every call:
//! multiple windows can list the same tab, but only one owns its page.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use bay_plugins::protocol::web_address;
use bay_state::model::Tab;
use bay_state::store::{MAX_SPLIT_PANES, NewTab, SpacePatch, is_incognito_space, profile_id_of};
use bay_state::{Browser, JsNumber};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const STALE: &str = "Browser target is unavailable or outside the current window and profile";
const INVALID: &str = "Invalid browser action";
const MAX_SNAPSHOT: usize = 120 * 1024;

pub fn scope(b: &Browser) -> Result<(String, String), String> {
    window_scope(b, b.ui.focused_window_id.as_deref().ok_or(STALE)?)
}

/// Resolve an existing attachment even while another window has focus.
pub fn window_scope(b: &Browser, id: &str) -> Result<(String, String), String> {
    let window = b
        .windows
        .get(id)
        .filter(|w| {
            !w.incognito
                && w.private_context.is_none()
                && !w.is_small()
                && !is_incognito_space(&w.space_id)
        })
        .ok_or(STALE)?;
    let profile = profile_id_of(b.spaces.get(&window.space_id).ok_or(STALE)?);
    if is_incognito_space(profile) {
        return Err(STALE.into());
    }
    Ok((window.id.clone(), profile.to_owned()))
}

fn in_profile(b: &Browser, profile: &str, space: &str) -> bool {
    !is_incognito_space(space)
        && b.spaces
            .get(space)
            .is_some_and(|s| profile_id_of(s) == profile)
}

fn visible(b: &Browser, window: &str, profile: &str, tab: &Tab) -> bool {
    tab.window_id == window
        && in_profile(b, profile, &tab.space_id)
        && tab.peek_of.is_none()
        && tab.live_item.is_none()
        && (tab.url.is_empty() || web_address(&tab.url))
}

pub(crate) fn scoped_tab<'a>(
    b: &'a Browser,
    window: &str,
    profile: &str,
    id: &str,
) -> Option<&'a Tab> {
    b.tabs
        .get(id)
        .filter(|t| visible(b, window, profile, t) && b.list_ids(&t.space_id).contains(&t.id))
}

/// Page controls also need a web origin and a live page before attaching.
pub fn tab_in_scope(b: &Browser, id: &str) -> bool {
    scope(b).is_ok_and(|(window, profile)| scoped_tab(b, &window, &profile, id).is_some())
}

// Snapshot replies and change detection must expose exactly the same fields,
// order and scope. Borrow the strings so notifications need no JSON payload.
#[derive(Serialize, Hash)]
struct Snapshot<'a> {
    window: WindowInfo<'a>,
    profile: ProfileInfo,
    spaces: Vec<SpaceInfo<'a>>,
    tabs: Vec<TabInfo<'a>>,
    groups: Vec<GroupInfo<'a>>,
    splits: Vec<SplitInfo<'a>>,
}

#[derive(Serialize, Hash)]
#[serde(rename_all = "camelCase")]
struct WindowInfo<'a> {
    id: String,
    space_id: &'a str,
    active_tab_id: Option<&'a str>,
}

#[derive(Serialize, Hash)]
struct ProfileInfo {
    id: String,
}

#[derive(Serialize, Hash)]
struct SpaceInfo<'a> {
    id: &'a str,
    name: &'a str,
}

#[derive(Serialize, Hash)]
#[serde(rename_all = "camelCase")]
struct TabInfo<'a> {
    id: &'a str,
    space_id: &'a str,
    url: &'a str,
    title: &'a str,
    pinned: bool,
}

#[derive(Serialize, Hash)]
#[serde(rename_all = "camelCase")]
struct GroupInfo<'a> {
    id: &'a str,
    space_id: &'a str,
    name: &'a str,
    tab_ids: &'a [String],
    pinned: bool,
}

#[derive(Serialize, Hash)]
#[serde(rename_all = "camelCase")]
struct SplitInfo<'a> {
    id: &'a str,
    tab_ids: &'a [String],
    orientation: &'a str,
    sizes: Sizes<'a>,
}

#[derive(Serialize)]
struct Sizes<'a>(&'a [JsNumber]);

impl Hash for Sizes<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.len().hash(state);
        for size in self.0 {
            // Like JsNumber on the wire, merge signed zeros and treat non-finite values as null.
            serde_json::Number::from_f64(size.0).hash(state);
        }
    }
}

fn view(b: &Browser) -> Result<Snapshot<'_>, String> {
    let (window, profile) = scope(b)?;
    let mut spaces = Vec::new();
    let mut tabs = Vec::new();
    let mut ids = HashSet::new();
    for space in b.space_order.iter().filter(|s| in_profile(b, &profile, s)) {
        spaces.push(SpaceInfo {
            id: space,
            name: &b.spaces[space].name,
        });
        for id in b.list_ids(space) {
            let Some(t) = b
                .tabs
                .get(id)
                .filter(|t| t.space_id == *space && visible(b, &window, &profile, t))
            else {
                continue;
            };
            ids.insert(id.as_str());
            let title = t
                .custom_title
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&t.title);
            tabs.push(TabInfo {
                id,
                space_id: space,
                url: &t.url,
                title,
                pinned: t.pinned,
            });
        }
    }
    let complete = |members: &[String]| {
        !members.is_empty() && members.iter().all(|id| ids.contains(id.as_str()))
    };
    let groups = b
        .groups
        .values()
        .filter(|g| in_profile(b, &profile, &g.space_id) && complete(&g.tab_ids))
        .map(|g| GroupInfo {
            id: &g.id,
            space_id: &g.space_id,
            name: &g.name,
            tab_ids: &g.tab_ids,
            pinned: g.pinned,
        })
        .collect();
    let splits = b
        .splits
        .values()
        .filter(|s| complete(&s.tab_ids))
        .map(|s| SplitInfo {
            id: &s.id,
            tab_ids: &s.tab_ids,
            orientation: &s.orientation,
            sizes: Sizes(&s.sizes),
        })
        .collect();
    let active = b
        .active_tab_id_ref(&window, None)
        .filter(|id| ids.contains(id));
    Ok(Snapshot {
        window: WindowInfo {
            space_id: &b.windows[&window].space_id,
            id: window,
            active_tab_id: active,
        },
        profile: ProfileInfo { id: profile },
        spaces,
        tabs,
        groups,
        splits,
    })
}

/// A local invalidation key, including when a snapshot would exceed the wire limit.
pub fn change_fingerprint(b: &Browser) -> Result<u64, String> {
    let mut hasher = DefaultHasher::new();
    view(b)?.hash(&mut hasher);
    Ok(hasher.finish())
}

pub fn snapshot(b: &Browser) -> Result<Value, String> {
    let result = serde_json::to_value(view(b)?).map_err(|e| e.to_string())?;
    if serde_json::to_vec(&result)
        .map_err(|e| e.to_string())?
        .len()
        > MAX_SNAPSHOT
    {
        return Err("Browser snapshot exceeds the plugin message limit".into());
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Action {
    Open {
        url: String,
        #[serde(default)]
        background: bool,
    },
    Navigate {
        tab_id: String,
        url: String,
    },
    Activate {
        tab_id: String,
    },
    Close {
        tab_id: String,
    },
    Pin {
        tab_id: String,
        pinned: bool,
    },
    Move {
        tab_id: String,
        index: usize,
    },
    MoveToSpace {
        tab_id: String,
        space_id: String,
    },
    Group {
        tab_ids: Vec<String>,
        name: Option<String>,
    },
    Ungroup {
        group_id: String,
    },
    Split {
        tab_ids: Vec<String>,
        orientation: String,
        sizes: Option<Vec<f64>>,
    },
    Unsplit {
        split_id: String,
    },
    SwitchSpace {
        space_id: String,
    },
    CreateSpace {
        name: String,
    },
    CreateProfile {
        name: String,
    },
    RenameSpace {
        space_id: String,
        name: String,
    },
}

pub enum Mutation {
    Applied(String),
    /// The desktop shell performs the close through its normal sidebar action.
    Close(String),
}

fn checked_name(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("Expected a name of 1 to 100 characters".into());
    }
    Ok(trimmed)
}

fn checked_url(url: &str) -> Result<(), String> {
    if web_address(url) {
        Ok(())
    } else {
        Err("Expected an HTTP or HTTPS address without credentials".into())
    }
}

/// Validate the complete operation before touching state. In particular, the underlying
/// store accepts partial groups and splits, which would mask stale or forbidden targets.
pub fn mutate(b: &mut Browser, mut args: Value) -> Result<Mutation, String> {
    let (window, profile) = scope(b)?;
    let object = args.as_object_mut().ok_or(INVALID)?;
    if object.remove("windowId").as_ref().and_then(Value::as_str) != Some(&window)
        || object.remove("profileId").as_ref().and_then(Value::as_str) != Some(&profile)
    {
        return Err(STALE.into());
    }
    let action: Action = serde_json::from_value(args).map_err(|_| INVALID)?;
    let space = |id: &str| in_profile(b, &profile, id).then_some(()).ok_or(STALE);
    let allowed = |id: &str| scoped_tab(b, &window, &profile, id);
    let all = |ids: &[String]| !ids.is_empty() && ids.iter().all(|id| allowed(id).is_some());
    let tab = |id: &str| {
        let t = allowed(id).ok_or(STALE)?;
        if b.group_of(id).is_some_and(|g| !all(&g.tab_ids))
            || b.split_of(id).is_some_and(|s| !all(&s.tab_ids))
        {
            return Err(STALE);
        }
        Ok(t)
    };
    let members = |ids: &[String], max: usize| {
        if !(2..=max).contains(&ids.len()) || ids.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(INVALID);
        }
        let first = tab(&ids[0])?;
        for id in ids {
            if tab(id)?.space_id != first.space_id {
                return Err(STALE);
            }
        }
        Ok(())
    };
    let id = match action {
        Action::Open { url, background } => {
            checked_url(&url)?;
            b.new_tab(
                &window,
                NewTab {
                    url: Some(url),
                    background,
                    ..Default::default()
                },
            )
            .ok_or(STALE)?
        }
        Action::Navigate { tab_id, url } => {
            tab(&tab_id)?;
            checked_url(&url)?;
            b.navigate(&tab_id, &url, false);
            tab_id
        }
        Action::Activate { tab_id } => {
            tab(&tab_id)?;
            b.activate(&tab_id, Some(&window));
            tab_id
        }
        Action::Close { tab_id } => {
            tab(&tab_id)?;
            // Closing the window unloads tabs from other profiles as well.
            if b.closes_window(&tab_id) {
                return Err("Closing this tab would close the window".into());
            }
            return Ok(Mutation::Close(tab_id));
        }
        Action::Pin { tab_id, pinned } => {
            if tab(&tab_id)?.pinned != pinned {
                b.record_sidebar_edit(Some(&window), |b| {
                    b.pin_tabs(std::slice::from_ref(&tab_id), pinned)
                });
            }
            tab_id
        }
        Action::Move { tab_id, index } => {
            // The store's index includes other windows. Translate the plugin's visible index.
            let t = tab(&tab_id)?;
            let target = b
                .list_ids(&t.space_id)
                .iter()
                .filter_map(|id| b.tabs.get(id))
                .filter(|other| other.pinned == t.pinned && other.space_id == t.space_id)
                .enumerate()
                .filter(|(_, other)| visible(b, &window, &profile, other))
                .nth(index)
                .map(|(position, _)| position)
                .ok_or(INVALID)?;
            b.record_sidebar_edit(Some(&window), |b| b.move_tab(&tab_id, target));
            tab_id
        }
        Action::MoveToSpace { tab_id, space_id } => {
            tab(&tab_id)?;
            space(&space_id)?;
            b.record_sidebar_edit(Some(&window), |b| {
                b.move_tab_to_space(&tab_id, &space_id, Some(&window))
            });
            tab_id
        }
        Action::Group { tab_ids, name } => {
            members(&tab_ids, 100)?;
            if tab_ids.iter().any(|id| b.tabs[id].pinned_page()) {
                return Err(INVALID.into());
            }
            let name = name.as_deref().map(checked_name).transpose()?;
            b.record_sidebar_edit(Some(&window), |b| b.group_tabs(&tab_ids, false, name, true))
                .ok_or(INVALID)?
        }
        Action::Ungroup { group_id } => {
            let g = b
                .groups
                .get(&group_id)
                .filter(|g| all(&g.tab_ids))
                .ok_or(STALE)?;
            space(&g.space_id)?;
            b.record_sidebar_edit(Some(&window), |b| b.ungroup(&group_id));
            group_id
        }
        Action::Split {
            tab_ids,
            orientation,
            sizes,
        } => {
            members(&tab_ids, MAX_SPLIT_PANES)?;
            if !matches!(orientation.as_str(), "horizontal" | "vertical")
                || sizes.as_ref().is_some_and(|values| {
                    values.len() != tab_ids.len()
                        || values.iter().any(|v| !v.is_finite() || *v < 0.05)
                        || (values.iter().sum::<f64>() - 1.0).abs() > 0.000001
                })
            {
                return Err(INVALID.into());
            }
            b.record_sidebar_edit(Some(&window), |b| {
                let id = b.create_split(&tab_ids, &orientation)?;
                b.update_split(&id, sizes, None);
                Some(id)
            })
            .ok_or(INVALID)?
        }
        Action::Unsplit { split_id } => {
            b.splits
                .get(&split_id)
                .filter(|s| all(&s.tab_ids))
                .ok_or(STALE)?;
            b.record_sidebar_edit(Some(&window), |b| b.separate_split(&split_id));
            split_id
        }
        Action::SwitchSpace { space_id } => {
            space(&space_id)?;
            if let Some(id) = b.tab_to_show(&window, &space_id) {
                tab(&id)?;
            }
            b.switch_space(&window, &space_id);
            space_id
        }
        // A new independent space creates a fresh profile. Keep focus and the
        // plugin binding on the original profile. No sign-ins are copied.
        Action::CreateProfile { name } => {
            b.create_space(checked_name(&name)?, None, None, None, None)
        }
        Action::CreateSpace { name } => {
            let current = b.windows[&window].space_id.clone();
            b.create_space(checked_name(&name)?, None, None, None, Some(&current))
        }
        Action::RenameSpace { space_id, name } => {
            space(&space_id)?;
            b.update_space(
                &space_id,
                SpacePatch {
                    name: Some(checked_name(&name)?.into()),
                    ..Default::default()
                },
            );
            space_id
        }
    };
    Ok(Mutation::Applied(id))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, resolve_typed};
    use serde_json::json;

    pub(crate) fn setup() -> (Browser, String, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.com/start".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&window, None).unwrap();
        (b, window, tab)
    }

    fn request(b: &Browser, mut action: Value) -> Value {
        let (window, profile) = scope(b).unwrap();
        action["windowId"] = window.into();
        action["profileId"] = profile.into();
        action
    }

    fn apply(b: &mut Browser, action: Value) -> String {
        let args = request(b, action);
        match mutate(b, args).unwrap() {
            Mutation::Applied(id) => id,
            Mutation::Close(_) => panic!("expected a state edit"),
        }
    }

    #[test]
    fn private_and_small_windows_never_fall_back_to_another_window() {
        let (mut b, window, tab) = setup();
        let args = request(&b, json!({"action":"close","tabId":tab}));
        for incognito in [true, false] {
            b.create_window(CreateWindow {
                incognito,
                small: !incognito,
                ..Default::default()
            });
            assert!(scope(&b).is_err());
            assert!(snapshot(&b).is_err());
            assert!(change_fingerprint(&b).is_err());
            assert!(mutate(&mut b, args.clone()).is_err());
            assert!(!tab_in_scope(&b, &tab));
            b.set_focused_window(&window);
        }
        assert!(tab_in_scope(&b, &tab));
    }

    #[test]
    fn another_window_is_filtered_even_on_a_shared_tab_list() {
        let (mut b, window, tab) = setup();
        let old = request(&b, json!({"action":"pin","tabId":tab,"pinned":true}));
        let other = b.create_window(CreateWindow {
            url: Some("https://secret.example".into()),
            ..Default::default()
        });
        let hidden = b.active_tab_id(&other, None).unwrap();
        assert!(mutate(&mut b, old).is_err());
        b.set_focused_window(&window);
        let group = b
            .create_group(&[tab.clone(), hidden.clone()], Some("hidden"), None, None)
            .unwrap();
        let view = snapshot(&b).unwrap();
        assert_eq!(view["tabs"].as_array().unwrap().len(), 1);
        assert_eq!(view["groups"], json!([]));
        assert!(!view.to_string().contains("secret.example"));
        let before = change_fingerprint(&b).unwrap();
        b.tabs[&hidden].title = "Updated elsewhere".into();
        b.groups[&group].name = "Still incomplete".into();
        assert_eq!(change_fingerprint(&b).unwrap(), before);
        for args in [
            json!({"action":"activate","tabId":hidden}),
            json!({"action":"ungroup","groupId":group}),
            json!({"action":"pin","tabId":tab,"pinned":true}),
        ] {
            let args = request(&b, args);
            assert!(mutate(&mut b, args).is_err());
        }
        assert!(b.groups.contains_key(&group));
        assert!(!b.tabs[&tab].pinned);
    }

    #[test]
    fn other_profiles_and_deleted_targets_are_rejected() {
        let (mut b, window, tab) = setup();
        let space = b.create_space("Other", None, None, None, None);
        let home = b.windows[&window].space_id.clone();
        let old = request(&b, json!({"action":"open","url":"https://example.com/"}));
        let move_tab = request(
            &b,
            json!({"action":"moveToSpace","tabId":tab,"spaceId":space}),
        );
        assert!(mutate(&mut b, move_tab).is_err());
        b.switch_space(&window, &space);
        assert!(mutate(&mut b, old).is_err());
        assert!(!tab_in_scope(&b, &tab));
        let view = snapshot(&b).unwrap();
        assert_eq!(view["spaces"], json!([{"id":space,"name":"Other"}]));
        assert!(!view.to_string().contains("example.com/start"));
        b.switch_space(&window, &home);
        let stale = request(&b, json!({"action":"activate","tabId":tab}));
        b.remove_tab(&tab);
        assert!(mutate(&mut b, stale).is_err());
    }

    #[test]
    fn bad_urls_and_unknown_fields_are_rejected_before_dispatch() {
        let (mut b, _, tab) = setup();
        for url in [
            "javascript:alert(1)",
            "https://a@b.example",
            "bay://settings",
            "file:///a",
            "data:text/html,hi",
            "https://evil.example\\@safe.example",
        ] {
            for action in [
                json!({"action":"open","url":url}),
                json!({"action":"navigate","tabId":tab,"url":url}),
            ] {
                let args = request(&b, action);
                assert!(mutate(&mut b, args).is_err());
            }
        }
        let extra = request(
            &b,
            json!({"action":"open","url":"https://example.com/","incognito":true}),
        );
        assert!(mutate(&mut b, extra).is_err());
        assert_eq!(b.tabs.len(), 1);
        b.tabs.get_mut(&tab).unwrap().url = "bay://history".into();
        assert!(snapshot(&b).unwrap()["window"]["activeTabId"].is_null());
        assert!(!tab_in_scope(&b, &tab));
    }

    #[test]
    fn organizer_restores_a_split_and_validates_the_whole_layout_first() {
        let (mut b, _, first) = setup();
        let second = apply(
            &mut b,
            json!({"action":"open","url":"https://example.org","background":true}),
        );
        let tabs = [first.clone(), second.clone()];
        let group = apply(
            &mut b,
            json!({"action":"group","name":"Compare","tabIds":tabs}),
        );
        for action in [
            json!({"action":"split","tabIds":tabs,"orientation":"vertical","sizes":[0.5,0.6]}),
            json!({"action":"split","tabIds":[first,first],"orientation":"vertical"}),
            json!({"action":"group","tabIds":[first,second,"gone"]}),
        ] {
            let args = request(&b, action);
            assert!(mutate(&mut b, args).is_err());
            assert!(b.splits.is_empty());
            assert_eq!(b.groups[&group].tab_ids, tabs);
        }
        let split = apply(
            &mut b,
            json!({"action":"split","tabIds":tabs,"orientation":"vertical","sizes":[0.4,0.6]}),
        );
        let before = snapshot(&b).unwrap();
        apply(&mut b, json!({"action":"unsplit","splitId":split}));
        let layout = &before["splits"][0];
        apply(
            &mut b,
            json!({"action":"split","tabIds":layout["tabIds"],"orientation":layout["orientation"],"sizes":layout["sizes"]}),
        );
        let restored = snapshot(&b).unwrap();
        for key in ["tabIds", "orientation", "sizes"] {
            assert_eq!(restored["splits"][0][key], layout[key]);
        }
        apply(&mut b, json!({"action":"ungroup","groupId":group}));
        assert!(b.groups.is_empty());
    }

    #[test]
    fn workspace_changes_stay_inside_the_existing_profile() {
        let (mut b, window, tab) = setup();
        let original = b.windows[&window].space_id.clone();
        let profile = scope(&b).unwrap();
        let space = apply(&mut b, json!({"action":"createSpace","name":"Work"}));
        apply(
            &mut b,
            json!({"action":"renameSpace","spaceId":space,"name":"Inbox"}),
        );
        apply(
            &mut b,
            json!({"action":"moveToSpace","tabId":tab,"spaceId":space}),
        );
        assert_eq!(b.tabs[&tab].space_id, space);
        assert_eq!(b.spaces[&space].name, "Inbox");
        assert_eq!(scope(&b).unwrap(), profile);
        apply(&mut b, json!({"action":"switchSpace","spaceId":original}));
        assert_eq!(b.windows[&window].space_id, original);
        apply(&mut b, json!({"action":"activate","tabId":tab}));
        assert_eq!(b.active_tab_id_ref(&window, None), Some(tab.as_str()));
        apply(&mut b, json!({"action":"pin","tabId":tab,"pinned":true}));
        assert!(b.tabs[&tab].pinned);
        apply(
            &mut b,
            json!({"action":"navigate","tabId":tab,"url":"https://example.org/"}),
        );
        assert_eq!(
            b.tabs[&tab].navigation.as_ref().unwrap().url,
            "https://example.org/"
        );
        let close = request(&b, json!({"action":"close","tabId":tab}));
        assert!(matches!(mutate(&mut b,close),Ok(Mutation::Close(id)) if id==tab));
        assert!(b.tabs.contains_key(&tab));
    }

    #[test]
    fn window_closure_is_outside_tab_mutation_authority() {
        let (mut b, _, tab) = setup();
        let close = request(&b, json!({"action":"close","tabId":tab}));
        assert!(mutate(&mut b, close).is_err());
        assert!(b.tabs.contains_key(&tab));
    }

    #[test]
    fn move_indexes_only_the_visible_section() {
        let (mut b, _, first) = setup();
        let second = apply(
            &mut b,
            json!({"action":"open","url":"https://example.org/"}),
        );
        apply(&mut b, json!({"action":"move","tabId":second,"index":0}));
        let view = snapshot(&b).unwrap();
        assert_eq!(view["tabs"][0]["id"], second);
        assert_eq!(view["tabs"][1]["id"], first);
        let bad = request(&b, json!({"action":"move","tabId":first,"index":2}));
        assert!(mutate(&mut b, bad).is_err());
    }

    #[test]
    fn oversized_snapshots_fail_explicitly() {
        let (mut b, _, tab) = setup();
        b.tabs[&tab].title.clear();
        let overhead = serde_json::to_vec(&snapshot(&b).unwrap()).unwrap().len();
        b.tabs[&tab].title = "x".repeat(MAX_SNAPSHOT - overhead);
        let at_limit = change_fingerprint(&b).unwrap();
        assert_eq!(
            serde_json::to_vec(&snapshot(&b).unwrap()).unwrap().len(),
            MAX_SNAPSHOT
        );
        b.tabs[&tab].title.push('x');
        assert!(snapshot(&b).unwrap_err().contains("message limit"));
        let over = change_fingerprint(&b).unwrap();
        assert_ne!(over, at_limit);
        b.tabs[&tab].title.push('x');
        assert_ne!(change_fingerprint(&b).unwrap(), over);
        b.tabs[&tab].title.pop();
        assert_eq!(change_fingerprint(&b).unwrap(), over);
    }

    #[test]
    fn change_detection_tracks_the_ordered_public_snapshot_and_only_its_fields() {
        let (mut b, window, first) = setup();
        let second = apply(
            &mut b,
            json!({"action":"open","url":"https://example.org","background":true}),
        );
        let space = b.windows[&window].space_id.clone();
        let tabs = [first.clone(), second.clone()];
        let group = apply(
            &mut b,
            json!({"action":"group","tabIds":tabs,"name":"Compare"}),
        );
        let split = apply(
            &mut b,
            json!({"action":"split","tabIds":tabs,"orientation":"vertical","sizes":[0.4,0.6]}),
        );
        let mut last = (snapshot(&b).unwrap(), change_fingerprint(&b).unwrap());
        let mut check = |b: &Browser, changed: bool| {
            let now = (snapshot(b).unwrap(), change_fingerprint(b).unwrap());
            assert_eq!(now.0 != last.0, changed);
            assert_eq!(now.1 != last.1, changed);
            last = now;
        };
        b.tabs[&first].custom_title = Some("Custom".into());
        check(&b, true);
        b.tabs[&first].title = "Hidden behind custom title".into();
        b.groups[&group].collapsed = !b.groups[&group].collapsed;
        check(&b, false);
        b.tabs[&first].custom_title = Some(String::new());
        check(&b, true);
        b.tab_lists[&space].reverse();
        check(&b, true);
        b.spaces[&space].name.push('!');
        check(&b, true);
        b.groups[&group].tab_ids.reverse();
        check(&b, true);
        b.splits[&split].sizes.reverse();
        check(&b, true);
        b.splits[&split].sizes[0] = JsNumber(-0.0);
        check(&b, true);
        b.splits[&split].sizes[0] = JsNumber(0.0);
        check(&b, false);
        b.tabs[&second].url = "bay://settings".into();
        check(&b, true);
        b.tabs[&second].title = "Internal".into();
        b.splits[&split].orientation = "horizontal".into();
        b.groups[&group].name = "Incomplete".into();
        check(&b, false);
        b.tabs[&second].url = "https://example.org/".into();
        b.tabs[&second].peek_of = Some(first);
        check(&b, false);
        b.tabs[&second].peek_of = None;
        b.tabs[&second].live_item = Some(bay_state::model::LiveItem {
            folder_id: "folder".into(),
            item_id: "item".into(),
            extra: Default::default(),
        });
        check(&b, false);
    }

    #[test]
    fn creating_a_profile_never_extends_the_callers_scope() {
        let (mut b, _, _) = setup();
        let before = scope(&b).unwrap();
        let hash = change_fingerprint(&b).unwrap();
        let id = apply(&mut b, json!({"action":"createProfile","name":"Separate"}));
        assert_eq!(scope(&b).unwrap(), before);
        assert_eq!(change_fingerprint(&b).unwrap(), hash);
        assert_eq!(profile_id_of(&b.spaces[&id]), id);
        assert!(!snapshot(&b).unwrap().to_string().contains("Separate"));
        let switch = request(&b, json!({"action":"switchSpace","spaceId":id}));
        assert!(mutate(&mut b, switch).is_err());
    }
}
