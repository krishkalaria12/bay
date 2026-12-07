#[allow(dead_code)]
#[path = "../src/platform/capabilities.rs"]
mod capabilities;

#[path = "../src/platform/services/routes.rs"]
mod routes;

#[path = "../src/import/backend.rs"]
mod import_backend;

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
fn routed_calls_match_the_chromium_contract_and_argument_count() {
    use routes::{Reply, Route};
    use serde_json::json;
    let contract = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../engine/chromium/src/chrome/browser/bay/webui/native_contracts.g.h"
    ));
    let check = |call: &routes::HostCall| {
        let prefix = format!("{{\"{}\", \"{}\",", call.module, call.method);
        let line = contract
            .lines()
            .find(|line| line.trim_start().starts_with(&prefix))
            .unwrap_or_else(|| panic!("no Chromium contract for {}.{}", call.module, call.method));
        let fields: Vec<_> = line.split(',').collect();
        let min: usize = fields[3].trim().parse().unwrap();
        let max: usize = fields[4].trim().trim_end_matches('}').parse().unwrap();
        let count = call.args.as_array().unwrap().len();
        assert!(
            (min..=max).contains(&count),
            "{}.{} takes {min}..={max} args, got {count}",
            call.module,
            call.method
        );
    };
    for verb in [
        "accessibility.start",
        "notifications.permission",
        "notifications.request",
        "notifications.post",
        "notifications.remove",
        "notifications.openSettings",
        "engine.tabStrips",
        "engine.tabStripCommand",
        "profiles.deleteData",
        "updater.state",
        "updater.start",
        "localFiles.inspect",
        "localFiles.list",
        "localFiles.open",
        "localFiles.reconnect",
        "localFiles.drag",
        "localFiles.devDrop",
        "sharing.saveText",
        "sharing.openText",
        "sync.readPasswords",
    ] {
        let Route::Host { call, reply } = routes::route(verb, &json!({})) else {
            panic!("no route for {verb}")
        };
        check(&call);
        if let Reply::Then(next) = reply {
            check(&next);
        }
    }
    for action in [
        "check",
        "installPending",
        "automaticChecks",
        "automaticDownloads",
        "channel",
    ] {
        let Route::Host {
            call,
            reply: Reply::Then(next),
        } = routes::route("updater.action", &json!({"action":action}))
        else {
            panic!("no route for {action}")
        };
        check(&call);
        check(&next);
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
