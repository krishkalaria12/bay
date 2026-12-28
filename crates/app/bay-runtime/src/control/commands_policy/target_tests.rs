use super::*;
use bay_state::store::{CreateWindow, OpenPane, resolve_typed};

fn browser() -> (Browser, String) {
    let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
    let w = b.create_window(CreateWindow {
        url: Some("https://example.org".into()),
        ..Default::default()
    });
    (b, w)
}

#[test]
fn window_and_tab_are_resolved_together_before_activation() {
    let (mut b, first) = browser();
    b.update_settings([("oneWindowPerSpace".into(), json!(true))]);
    let space = b.create_space("Other", None, None, None, None);
    let second = b.create_window(CreateWindow {
        space_id: Some(space),
        url: Some("https://example.net".into()),
        ..Default::default()
    });
    let tab = b.active_tab_id(&second, None).unwrap();
    let original = b.active_tab_id(&first, None);
    b.take_effects();
    assert!(CommandTarget::resolve(&b, &json!({"windowId":first,"tabId":tab})).is_err());
    assert_eq!(b.active_tab_id(&first, None), original);
    assert!(b.take_effects().is_empty());
    let target = CommandTarget::resolve(&b, &json!({"tabId":tab})).unwrap();
    assert_eq!(target.window(), second);
    target.activate(&mut b).unwrap();
    b.tabs.shift_remove(&tab);
    assert!(target.activate(&mut b).is_err());
}

#[test]
fn private_little_bay_and_peek_targets_cannot_redirect_commands() {
    let (mut b, w) = browser();
    for small in [false, true] {
        let other = b.create_window(CreateWindow {
            small,
            incognito: !small,
            url: Some("https://example.org".into()),
            ..Default::default()
        });
        assert!(CommandTarget::resolve(&b, &json!({"windowId":other})).is_err());
        let tab = b.active_tab_id(&other, None).unwrap();
        assert!(CommandTarget::resolve(&b, &json!({"tabId":tab,"windowId":w})).is_err());
    }
    let tab = b.active_tab_id(&w, None).unwrap();
    b.tabs.get_mut(&tab).unwrap().peek_of = Some("opener".into());
    assert!(CommandTarget::resolve(&b, &json!({"tabId":tab})).is_err());
}

#[test]
fn a_shared_favorite_can_follow_the_requested_window() {
    let (mut b, w) = browser();
    b.update_settings([("oneWindowPerSpace".into(), json!(true))]);
    let tab = b.active_tab_id(&w, None).unwrap();
    b.pin_tabs(std::slice::from_ref(&tab), true);
    let space = b.create_space(
        "Shared",
        None,
        None,
        None,
        Some(&b.windows[&w].space_id.clone()),
    );
    let other = b.create_window(CreateWindow {
        space_id: Some(space),
        ..Default::default()
    });
    let target = CommandTarget::resolve(&b, &json!({"windowId":other,"tabId":tab})).unwrap();
    target.activate(&mut b).unwrap();
    assert_eq!(b.active_tab_id(&other, None), Some(tab));
}

#[test]
fn split_commands_preserve_direction_and_report_the_pane_limit() {
    let spec = check_command("openSplitPane").unwrap();
    assert!(spec.accepts_arg);
    for (arg, side) in [
        ("left", SplitSide::Left),
        ("right", SplitSide::Right),
        ("top", SplitSide::Top),
        ("bottom", SplitSide::Bottom),
    ] {
        assert!(
            matches!(spec.decode(&json!({"arg":arg})),Ok(Command::OpenSplitPane(actual)) if actual == side)
        );
    }
    assert!(matches!(
        spec.decode(&json!({})),
        Ok(Command::OpenSplitPane(SplitSide::Right))
    ));
    for arg in [json!(null), json!(""), json!("up"), json!(1)] {
        assert!(spec.decode(&json!({"arg":arg})).is_err());
    }
    let (mut b, w) = browser();
    for _ in 1..MAX_SPLIT_PANES {
        b.open_split_pane(&w, OpenPane::default()).unwrap();
    }
    let err = b
        .open_split_pane(&w, OpenPane::default())
        .map_err(pane_error)
        .unwrap_err();
    assert_eq!(err.code, "refused");
}
