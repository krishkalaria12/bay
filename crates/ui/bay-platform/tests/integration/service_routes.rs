use bay_engine_api::verbs::{Event, Support, Verb};
use serde_json::json;

use crate::capabilities::Capabilities;
use crate::routes::{self, Route};

/// Whether the host answers or sends what's declared so, if only to refuse it.
fn goes_to_host(support: Support) -> bool {
    matches!(support, Support::Native | Support::HostLacks(_))
}

#[test]
fn routes_are_what_is_declared_for_windows_and_linux() {
    for &verb in Verb::ALL {
        // An updater action is routed by what it asks for; no other verb's route depends on its arguments.
        let route = routes::route(verb, &json!({"action": "check"}));
        let on = verb.declared().on;
        for support in [on.windows, on.linux] {
            let agrees = match route {
                Route::Import => support == Support::InProcess,
                Route::Host { .. } | Route::WatchFolders(_) => goes_to_host(support),
                Route::Unsupported => matches!(support, Support::Without(_) | Support::No(_)),
            };
            assert!(agrees, "{verb:?} is {support:?}, but goes to {route:?}");
        }
    }
    for &event in Event::ALL {
        let module = routes::event_module(event);
        let on = event.declared().on;
        for support in [on.windows, on.linux] {
            assert_eq!(
                goes_to_host(support),
                module.is_some(),
                "{event:?} is {support:?}, but comes from {module:?}"
            );
        }
    }
}

#[test]
fn what_a_desktop_is_without_is_off_there() {
    let off = format!("{:?}", Capabilities::CHROMIUM_DESKTOP);
    let verbs = Verb::ALL.iter().map(|verb| verb.declared());
    let events = Event::ALL.iter().map(|event| event.declared());
    for entry in verbs.chain(events) {
        for support in [entry.on.windows, entry.on.linux] {
            if let Support::Without(capability) = support {
                assert!(
                    off.contains(&format!(" {capability}: false")),
                    "{} names {capability}",
                    entry.name
                );
            }
        }
    }
}

#[test]
fn pinned_drags_preserve_relative_paths_and_unpinned_drags_have_no_grant() {
    for (pinned, relative, expected) in [
        (true, "nested/child.txt", json!("nested/child.txt")),
        (true, "", json!("")),
        (false, "ignored", serde_json::Value::Null),
    ] {
        let Route::Host { call, .. } = routes::route(
            Verb::LocalFilesDrag,
            &json!({"root":"grant-or-path", "relative":relative, "pinned":pinned}),
        ) else {
            panic!("drag must use a native host route")
        };
        assert_eq!(call.module, "BayLocalFiles");
        assert_eq!(call.method, "startDrag");
        assert_eq!(call.args, json!(["grant-or-path", expected]));
    }
}
