//! Context menus built as the Mac app builds them. AppKit wants its menus on the main thread: this test binary runs
//! there (`harness = false`).

fn main() {
    #[cfg(target_os = "macos")]
    menus_are_built_as_described();
    println!("menus: ok");
}

#[cfg(target_os = "macos")]
fn menus_are_built_as_described() {
    use bay_widgets::{MenuItem, describe_menu};
    use serde_json::json;
    let items = vec![
        MenuItem::action("new-tab", "New Tab")
            .shortcut("t", &["command"])
            .symbol("plus"),
        MenuItem::action("pin", "Pin Tab").checked(true),
        MenuItem::separator(),
        MenuItem::submenu(
            "Move to Space",
            vec![
                MenuItem::action("space:work", "Work").swatch("#4691C3"),
                MenuItem::action("space:home", "Home").enabled(false),
            ],
        ),
    ];
    let menu = describe_menu(&items);
    let command = 1 << 20;
    assert_eq!(
        menu[0],
        json!({ "title": "New Tab", "key": "t", "modifiers": command, "enabled": true, "checked": false, "image": true, "id": "new-tab" })
    );
    assert_eq!(menu[1]["checked"], json!(true));
    assert_eq!(menu[2], json!({ "separator": true }));
    assert_eq!(menu[3]["title"], json!("Move to Space"));
    assert_eq!(menu[3].get("id"), None, "a submenu chooses nothing itself");
    assert_eq!(menu[3]["children"][0]["image"], json!(true), "a swatch");
    assert_eq!(menu[3]["children"][1]["enabled"], json!(false));
}
