//! Settings › Tabs & Windows › Links and Little Bay: link rules with their editor, Little Bay, and clicking links.

use super::kit::{self, rich_row};
use super::pane_state::{RecordTarget, RuleSheet};
use crate::SettingsWindow;
use crate::controls::{
    Choice, Title, empty_row, field_box, group, row, section_header, set_setting, setting_toggle,
};
use bay_runtime::links_pane as links;
use bay_runtime::settings_nav::Setting;
use bay_runtime::shortcuts::{combo_id, format_shortcut, pins};
use bay_theme::design::{Roles, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::Switch;
use gpui::{AnyElement, App, Context, SharedString, div, prelude::*, px};
use serde_json::{Value, json};

/// Opens the rule editor on a rule, or empty to add one (showRuleEditor).
fn open_rule_sheet(
    view: &mut SettingsWindow,
    editing: Option<String>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let rule = editing.as_ref().and_then(|id| {
        links::rules(view.host.store(cx))
            .into_iter()
            .find(|r| r.get("id").and_then(Value::as_str) == Some(id))
    });
    if editing.is_some() && rule.is_none() {
        return;
    }
    let text = |key: &str| {
        rule.as_ref()
            .and_then(|r| r.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let match_type = match &rule {
        Some(r) => r
            .get("matchType")
            .and_then(Value::as_str)
            .unwrap_or("wildcard")
            .to_owned(),
        None => "domain".to_owned(),
    };
    let destination = match rule.as_ref().and_then(|r| r.get("destination")) {
        Some(d) => links::selected_of(d),
        None => {
            let default_space = view
                .host
                .store(cx)
                .settings
                .str("defaultSpaceId")
                .unwrap_or_default()
                .to_owned();
            format!("space:{default_space}")
        }
    };
    let pattern = kit::text_field("example.com/work?view=board", &text("pattern"), cx);
    let source_app = kit::text_field("Any app", &text("sourceApp"), cx);
    window.focus(&gpui::Focusable::focus_handle(pattern.read(cx), cx), cx);
    view.pane_state.rule_sheet = Some(RuleSheet {
        editing,
        pattern,
        source_app,
        match_type,
        destination,
        error: None,
    });
    cx.notify();
}

pub(super) fn save_rule(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(sheet) = &view.pane_state.rule_sheet else {
        return;
    };
    let host = view.host.clone();
    let rules = links::rules(host.store(cx));
    let original = sheet.editing.as_ref().and_then(|id| {
        rules
            .iter()
            .find(|r| r.get("id").and_then(Value::as_str) == Some(id))
            .and_then(|r| r.get("destination").cloned())
    });
    // A rule kept on the same destination keeps all of it (a synced space's profile too).
    let destination = original
        .filter(|d| links::selected_of(d) == sheet.destination)
        .unwrap_or_else(|| links::destination_of(&sheet.destination));
    let pattern = sheet.pattern.read(cx).text().to_owned();
    let source_app = sheet.source_app.read(cx).text().to_owned();
    let input = links::RuleInput {
        pattern: &pattern,
        match_type: &sheet.match_type,
        source_app: &source_app,
        destination,
    };
    let b = host.store(cx);
    let result = links::saved(
        &rules,
        sheet.editing.as_deref(),
        || b.new_id("link-rule"),
        &input,
        |space| b.spaces.contains_key(space),
    );
    match result {
        Ok(next) => {
            host.edit(cx, |b| links::save_rules(b, next));
            view.pane_state.rule_sheet = None;
        }
        Err(error) => {
            if let Some(sheet) = view.pane_state.rule_sheet.as_mut() {
                sheet.error = Some(error);
            }
        }
    }
    cx.notify();
}

fn delete_rule(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    if let Some(id) = view
        .pane_state
        .rule_sheet
        .as_ref()
        .and_then(|s| s.editing.clone())
    {
        view.host.edit(cx, |b| links::delete_rule(b, &id));
    }
    view.pane_state.rule_sheet = None;
    cx.notify();
}

/// The rule editor (RuleSheet), while it's open.
pub(super) fn rule_sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = view.pane_state.rule_sheet.as_ref()?;
    let spaces = links::rule_spaces(view.host.store(cx));
    let editing = sheet.editing.is_some();
    let this = cx.entity().downgrade();
    let set = move |apply: Box<dyn Fn(&mut RuleSheet)>| {
        let this = this.clone();
        move |cx: &mut App| {
            let _ = this.update(cx, |view, cx| {
                if let Some(sheet) = view.pane_state.rule_sheet.as_mut() {
                    apply(sheet);
                    sheet.error = None;
                }
                cx.notify();
            });
        }
    };
    let mut kinds = vec![
        Choice::Option("domain".into(), "Matches domain".into()),
        Choice::Option("contains".into(), "Contains".into()),
        Choice::Option("equals".into(), "Is equal to".into()),
    ];
    if sheet.match_type == "wildcard" {
        kinds.push(Choice::Option(
            "wildcard".into(),
            "Wildcard (existing rule)".into(),
        ));
    }
    let kind_pop_up = {
        let set = set.clone();
        kit::pop_up_control(
            "rule-match",
            "Match",
            kinds,
            &sheet.match_type,
            roles,
            move |v, cx| {
                let v = v.to_owned();
                set(Box::new(move |s| s.match_type = v.clone()))(cx)
            },
        )
        .into_any_element()
    };
    let missing = sheet
        .destination
        .strip_prefix("space:")
        .is_some_and(|id| !spaces.iter().any(|(s, _)| s == id));
    let mut targets: Vec<Choice> = spaces
        .iter()
        .map(|(id, name)| Choice::Option(format!("space:{id}"), format!("Space: {name}")))
        .collect();
    if missing {
        targets.push(Choice::Option(
            sheet.destination.clone(),
            "Missing space. Choose another.".into(),
        ));
    }
    targets.extend([
        Choice::Separator,
        Choice::Option("mostRecentSpace".into(), "Most Recent Space".into()),
        Choice::Option("littleBay".into(), "Little Bay".into()),
        Choice::Option("newWindow".into(), "New Window".into()),
    ]);
    let target_pop_up = kit::pop_up_control(
        "rule-destination",
        "Open in",
        targets,
        &sheet.destination,
        roles,
        move |v, cx| {
            let v = v.to_owned();
            set(Box::new(move |s| s.destination = v.clone()))(cx)
        },
    )
    .into_any_element();
    let (label, placeholder, help) = match sheet.match_type.as_str() {
        "domain" => (
            "Domain",
            "example.com",
            "Include subdomains. A rule for docs.example.com takes priority over example.com.",
        ),
        "contains" => (
            "URL or text",
            "example.com/work?view=board",
            "Match any part of a URL, including query strings and fragments. Text is matched literally.",
        ),
        "equals" => (
            "URL or text",
            "https://example.com/work?view=board#today",
            "Match a full URL exactly, including its query string and fragment.",
        ),
        _ => (
            "Site or URL pattern",
            "github.com/acme/*",
            "Use * as a wildcard, such as *.example.com or example.com/work/*. A host alone matches all its paths.",
        ),
    };
    sheet.pattern.update(cx, |f: &mut TextInput, cx| {
        f.set_placeholder(placeholder, cx);
    });
    let body = vec![
        kit::sheet_title(if editing {
            "Edit link rule"
        } else {
            "Add link rule"
        }),
        kit::labelled(roles, "When URL", kind_pop_up, None),
        kit::labelled(
            roles,
            label,
            field_box(roles, &sheet.pattern, None),
            Some(help),
        ),
        kit::labelled(
            roles,
            "From app, optional",
            field_box(roles, &sheet.source_app, None),
            Some(
                "The app’s bundle ID, like com.apple.mail for Mail. It applies when Bay knows which app sent the link.",
            ),
        ),
        kit::labelled(
            roles,
            "Open in",
            target_pop_up,
            Some("With a space, the rule also covers links on pages that open a new tab."),
        ),
    ];
    let mut body = body;
    if let Some(error) = &sheet.error {
        body.push(
            kit::note(error, roles.problem)
                .mt(px(space::ITEM))
                .into_any_element(),
        );
    }
    let mut left = Vec::new();
    if editing {
        left.push(kit::sheet_action(
            "rule-delete",
            "Delete",
            kit::Kind::Destructive,
            true,
            roles,
            cx.listener(|this, _, _, cx| delete_rule(this, cx)),
        ));
    }
    let cancel = kit::sheet_action(
        "rule-cancel",
        "Cancel",
        kit::Kind::Normal,
        true,
        roles,
        cx.listener(|this, _, _, cx| {
            this.pane_state.rule_sheet = None;
            cx.notify();
        }),
    );
    let save = kit::sheet_action(
        "rule-save",
        if editing { "Save" } else { "Add" },
        kit::Kind::Main,
        true,
        roles,
        cx.listener(|this, _, _, cx| save_rule(this, cx)),
    );
    body.push(kit::buttons(left, vec![cancel, save]));
    Some(kit::sheet(
        "rule-sheet",
        460.,
        roles,
        body,
        |view, _| view.pane_state.rule_sheet = None,
        cx,
    ))
}

/// Link rules (LinkRules): where links from other apps go with no rule, and the rules in order.
fn link_rules(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let spaces = links::rule_spaces(host.store(cx));
    let (default, rules) = {
        let s = &host.store(cx).settings;
        (
            links::default_destination(
                s.value("externalLinkDefault"),
                s.flag("openLinksInLittleBay") == Some(true)
                    && s.flag("oneWindowPerSpace") != Some(true),
            ),
            links::shown_rules(s.value("externalLinkRules")),
        )
    };
    let selected = links::selected_of(&default);
    let mut options: Vec<Choice> = spaces
        .iter()
        .map(|(id, name)| Choice::Option(format!("space:{id}"), name.clone()))
        .collect();
    options.extend([
        Choice::Separator,
        Choice::Option("mostRecentSpace".into(), "Most Recent Space".into()),
        Choice::Option("littleBay".into(), "Little Bay".into()),
    ]);
    if selected == "newWindow" {
        options.push(Choice::Option("newWindow".into(), "New Window".into()));
    }
    let default_pop_up = {
        let host = host.clone();
        kit::pop_up_control(
            "link-default",
            Setting::OpenLinksInLittleBay.title(),
            options,
            &selected,
            roles,
            move |v, cx| set_setting(&host, "externalLinkDefault", links::destination_of(v), cx),
        )
        .into_any_element()
    };
    let mut rows = vec![row(
        roles,
        Setting::OpenLinksInLittleBay,
        Some("Where links from other apps open when no rule matches."),
        Some(default_pop_up),
    )];
    if rules.is_empty() {
        rows.push(empty_row(
            roles,
            "No link rules yet",
            Some("Send matching links to a space, Little Bay or a new window."),
        ));
    }
    let count = rules.len();
    for (index, rule) in rules.iter().enumerate() {
        let (title, text) = links::rule_row(index, rule, |id| {
            spaces.iter().find(|(s, _)| s == id).map(|(_, n)| n.clone())
        });
        let mover = |dir: i32, icon: &str, tip: &str, off: bool| {
            let (host, id) = (host.clone(), rule.id.clone());
            kit::icon_button(format!("rule-{dir}-{}", rule.id), icon, tip, off, roles)
                .on_click(move |_, _, cx| host.edit(cx, |b| links::move_rule(b, &id, dir)))
                .into_any_element()
        };
        let id = rule.id.clone();
        rows.push(rich_row(
            roles,
            SharedString::from(title),
            Some(kit::description(roles, text, None)),
            vec![
                mover(-1, "arrow.up", "Move rule up", index == 0),
                mover(1, "arrow.down", "Move rule down", index + 1 == count),
                kit::icon_button(
                    format!("rule-edit-{id}"),
                    "square.and.pencil",
                    "Edit rule",
                    false,
                    roles,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    open_rule_sheet(this, Some(id.clone()), window, cx)
                }))
                .into_any_element(),
            ],
        ));
    }
    let add = kit::button("rule-add", "Add…", kit::Kind::Normal, true, roles)
        .icon("plus")
        .on_click(cx.listener(|this, _, window, cx| open_rule_sheet(this, None, window, cx)))
        .into_any_element();
    vec![
        kit::header_with_action(
            roles,
            Setting::ExternalLinkRules,
            Some("The most specific domain wins, then the rules in order."),
            vec![add],
        ),
        group(roles, rows),
    ]
}

fn set_little_bay_shortcut(
    view: &mut SettingsWindow,
    value: Value,
    cx: &mut Context<SettingsWindow>,
) {
    view.pane_state.shortcut_error = None;
    let host = &view.host;
    let b = host.store(cx);
    if let Some(combo) = links::little_bay_combo(Some(&value))
        && pins::bindings(b, b.ui.focused_window_id.as_deref())
            .iter()
            .any(|(_, other)| combo_id(other) == combo_id(&combo))
    {
        host.pin_shortcut_rejected(b, false);
        let keys = format_shortcut(&combo);
        view.pane_state.shortcut_error = Some((
            "littleBay".into(),
            format!("{keys} is assigned to a pin. Choose another shortcut."),
        ));
        cx.notify();
        return;
    }
    set_setting(host, "littleBayShortcut", value, cx);
}

/// Little Bay (LittleBaySettings): its shortcut from any app, the menu bar button, and when it's put away.
fn little_bay(
    view: &SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let (shortcut, hours) = {
        let s = &host.store(cx).settings;
        (
            links::little_bay_combo(s.value("littleBayShortcut")),
            s.value("littleBayPutAwayAfterHours")
                .and_then(Value::as_f64),
        )
    };
    let items = super::shortcuts::actions(&host, cx);
    let overrides = super::shortcuts::overrides(&host, cx);
    let taken = host.little_bay_shortcut_taken();
    let text = match &view.pane_state.shortcut_error {
        Some((id, problem)) if id == "littleBay" => problem.clone(),
        _ => links::little_bay_description(shortcut.as_ref(), taken, &items, &overrides),
    };
    let mut controls = Vec::new();
    if let Some(combo) = &shortcut {
        let recording = view.pane_state.recording(&RecordTarget::LittleBay);
        let record = |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            super::shortcuts::start_recording(
                view,
                RecordTarget::LittleBay,
                cx,
                |view, combo, cx| {
                    let code = if combo.key.chars().count() == 1 {
                        bay_platform::desktop::key_code(&combo.key)
                    } else {
                        bay_runtime::shortcuts::mac_key_code(&combo.key)
                    };
                    if let Some(value) = links::little_bay_shortcut_with_code(&combo, code) {
                        set_little_bay_shortcut(view, value, cx);
                    }
                },
            );
        };
        let clear = |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
            set_little_bay_shortcut(view, Value::Null, cx);
        };
        controls.push(super::shortcuts::shortcut_field(
            view,
            "littleBay",
            Setting::LittleBayShortcut.title(),
            combo,
            true,
            recording,
            roles,
            cx,
            record,
            clear,
        ));
    }
    let on = shortcut.is_some();
    controls.push(
        Switch::new(
            "setting-littleBayShortcut",
            Setting::LittleBayShortcut.title(),
            on,
            roles,
        )
        .on_click(cx.listener(move |view, _, _, cx| {
            let next = if on {
                Value::Null
            } else {
                links::default_little_bay_shortcut()
            };
            set_little_bay_shortcut(view, next, cx);
        }))
        .into_any_element(),
    );
    let (value, choices) = links::put_away_choices(hours);
    let put_away = {
        let host = host.clone();
        kit::pop_up_control(
            "little-bay-put-away",
            Setting::LittleBayPutAwayAfterHours.title(),
            choices
                .into_iter()
                .map(|(v, t)| Choice::Option(v, t))
                .collect(),
            &value,
            roles,
            move |v, cx| {
                let next = v.parse::<f64>().map_or(Value::Null, |h| json!(h));
                set_setting(&host, "littleBayPutAwayAfterHours", next, cx);
            },
        )
        .into_any_element()
    };
    vec![
        section_header(roles, "Little Bay", None),
        group(
            roles,
            vec![
                row(
                    roles,
                    Setting::LittleBayShortcut,
                    Some(&text),
                    Some(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::SMALL))
                            .children(controls)
                            .into_any_element(),
                    ),
                ),
                setting_toggle(
                    &host,
                    roles,
                    "littleBayMenuBarItem",
                    Setting::LittleBayMenuBarItem,
                    Some("A button in the menu bar that opens Little Bay."),
                    cx,
                ),
                row(
                    roles,
                    Setting::LittleBayPutAwayAfterHours,
                    Some("Closes one you’ve left alone. Its page stays in the Library’s archive."),
                    Some(put_away),
                ),
            ],
        ),
    ]
}

/// The page.
pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let host = view.host.clone();
    let mut out = link_rules(view, roles, cx);
    if bay_platform::capabilities::CURRENT.little_bay_global {
        out.extend(little_bay(view, roles, cx));
    }
    out.extend([
        section_header(roles, "Clicking links", None),
        group(
            roles,
            vec![
                setting_toggle(&host, roles, "peekLinksFromPinnedTabs", Setting::PeekLinksFromPinnedTabs, Some(bay_widgets::tokens::hint(
                        "From pinned tabs and favorites. Shift-click peeks from any tab, and ⌘O keeps the page as a tab.",
                        "From pinned tabs and favorites. Shift-click peeks from any tab, and Ctrl+O keeps the page as a tab.",
                    )), cx),
                setting_toggle(
                    &host,
                    roles,
                    "cmdClickCreatesTabGroup",
                    Title::named(
                        Setting::CmdClickCreatesTabGroup,
                        bay_widgets::tokens::hint(
                            Setting::CmdClickCreatesTabGroup.title(),
                            "Ctrl-clicking links creates tab groups",
                        ),
                    ),
                    None,
                    cx,
                ),
                setting_toggle(
                    &host,
                    roles,
                    "optShiftClickOpensInGroup",
                    Title::named(
                        Setting::OptShiftClickOpensInGroup,
                        bay_widgets::tokens::hint(
                            Setting::OptShiftClickOpensInGroup.title(),
                            "Alt+Shift-click opens tab in group",
                        ),
                    ),
                    Some(bay_widgets::tokens::hint(
                        "Groups it with the current tab. On a link, ⌥⇧-click opens a split.",
                        "Groups it with the current tab. On a link, Alt+Shift-click opens a split.",
                    )),
                    cx,
                ),
            ],
        ),
    ]);
    out
}
