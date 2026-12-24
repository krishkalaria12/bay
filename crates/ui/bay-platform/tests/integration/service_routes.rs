use crate::{capabilities, routes};

#[test]
fn pinned_drags_preserve_relative_paths_and_unpinned_drags_have_no_grant() {
    use routes::Route;
    use serde_json::json;
    const {
        assert!(capabilities::Capabilities::CHROMIUM_DESKTOP.accessibility_state);
    }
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
