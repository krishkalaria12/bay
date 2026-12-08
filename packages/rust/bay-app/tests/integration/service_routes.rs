use crate::{capabilities, routes};

#[test]
fn pinned_drags_preserve_relative_paths_and_unpinned_drags_have_no_grant() {
    use routes::Route;
    use serde_json::json;
    for (pinned, relative, expected) in [
        (true, "nested/child.txt", json!("nested/child.txt")),
        (true, "", json!("")),
        (false, "ignored", serde_json::Value::Null),
    ] {
        let Route::Host { call, .. } = routes::route(
            "localFiles.drag",
            &json!({"root":"grant-or-path", "relative":relative, "pinned":pinned}),
        ) else {
            panic!("drag must use a native host route")
        };
        assert_eq!(call.module, "BayLocalFiles");
        assert_eq!(call.method, "startDrag");
        assert_eq!(call.args, json!(["grant-or-path", expected]));
    }
}

#[test]
fn accessibility_preferences_are_routed_and_enabled_on_chromium_desktop() {
    use routes::{HostCall, HostEvent, Reply, Route};
    use serde_json::json;

    const {
        assert!(capabilities::Capabilities::CHROMIUM_DESKTOP.accessibility_state);
    }
    assert_eq!(
        routes::route("accessibility.start", &json!({})),
        Route::Host {
            call: HostCall {
                module: "BayShell",
                method: "accessibilityPreferences",
                args: json!([]),
            },
            reply: Reply::Answer,
        }
    );
    assert_eq!(routes::event_modules("accessibility"), ["BayShell"]);
    let event = json!({
        "type": "accessibility",
        "reduceMotion": true,
        "increaseContrast": true,
    });
    assert_eq!(
        routes::host_event("BayShell", "onAppEvent", event.clone()),
        Some(HostEvent::Deliver("accessibility.changed", event))
    );
    assert_eq!(
        routes::host_event(
            "BayShell",
            "onAppEvent",
            json!({"type": "appearance", "dark": false}),
        ),
        None
    );
}
