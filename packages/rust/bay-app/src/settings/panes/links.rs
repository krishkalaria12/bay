//! Settings › Links (components/settings/panes/Links.tsx): link rules (LinkRules.tsx) with their editor, Little Bay
//! (LittleBaySettings.tsx), and clicking links.

use bay_runtime::links_pane as links;
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use gpui::{
    AnyElement, App, Context, Entity, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::kit::{self, Choice, rich_row};
use super::pane_state::{RecordTarget, RuleSheet};
use crate::app::{Shell, update_store};
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, row, section_header, set_setting, setting_toggle, toggle};

fn spaces(shell: &Entity<Shell>, cx: &App) -> Vec<(String, String)> {
    let b = &shell.read(cx).store;
    b.space_order
        .iter()
        .filter_map(|id| b.spaces.get(id))
        .filter(|s| !bay_state::store::is_incognito_space(&s.id))
        .map(|s| (s.id.clone(), s.name.clone()))
        .collect()
}

fn raw_rules(shell: &Entity<Shell>, cx: &App) -> Vec<Value> {
    shell
        .read(cx)
        .store
        .settings
        .value("externalLinkRules")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Opens the rule editor on a rule, or empty to add one (showRuleEditor).
fn open_rule_sheet(
    view: &mut SettingsWindow,
    editing: Option<String>,
    window: &mut gpui::Window,
    cx: &mut Context<SettingsWindow>,
) {
    let rule = editing.as_ref().and_then(|id| {
        raw_rules(&view.shell, cx)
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
        None => "contains".to_owned(),
    };
    let destination = match rule.as_ref().and_then(|r| r.get("destination")) {
        Some(d) => links::selected_of(d),
        None => {
            let default_space = view
                .shell
                .read(cx)
                .store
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
    let shell = view.shell.clone();
    let rules = raw_rules(&shell, cx);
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
    let b = &shell.read(cx).store;
    let result = links::saved(
        &rules,
        sheet.editing.as_deref(),
        || b.new_id("link-rule"),
        &input,
        |space| b.spaces.contains_key(space),
    );
    match result {
        Ok(next) => {
            set_setting(&shell, "externalLinkRules", Value::Array(next), cx);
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
        let kept: Vec<Value> = raw_rules(&view.shell, cx)
            .into_iter()
            .filter(|r| r.get("id").and_then(Value::as_str) != Some(&id))
            .collect();
        set_setting(&view.shell, "externalLinkRules", Value::Array(kept), cx);
    }
    view.pane_state.rule_sheet = None;
    cx.notify();
}

/// The rule editor (RuleSheet), while it's open.
pub(super) fn rule_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = view.pane_state.rule_sheet.as_ref()?;
    let spaces = spaces(&view.shell, cx);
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
            kinds,
            &sheet.match_type,
            240.,
            false,
            theme,
            move |v, cx| {
                let v = v.to_owned();
                set(Box::new(move |s| s.match_type = v.clone()))(cx)
            },
        )
        .w_full()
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
        Choice::Option("newWindow".into(), "New window".into()),
    ]);
    let target_pop_up = kit::pop_up_control(
        "rule-destination",
        targets,
        &sheet.destination,
        240.,
        false,
        theme,
        move |v, cx| {
            let v = v.to_owned();
            set(Box::new(move |s| s.destination = v.clone()))(cx)
        },
    )
    .w_full()
    .into_any_element();
    let (label, placeholder, help) = match sheet.match_type.as_str() {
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
    let form = bay_theme::form::form_colors(theme.dark);
    let body = vec![
        kit::sheet_title(if editing {
            "Edit Link Rule"
        } else {
            "Add Link Rule"
        }),
        kit::labelled(theme, "When URL", kind_pop_up, None),
        kit::labelled(
            theme,
            label,
            crate::settings::controls::field_box(theme, &sheet.pattern, None),
            Some(help),
        ),
        kit::labelled(
            theme,
            "From app, optional",
            crate::settings::controls::field_box(theme, &sheet.source_app, None),
            Some(
                "Use the app's bundle ID, such as com.tinyspeck.slackmacgap for Slack or com.apple.mail for Mail. Applies when the sending app is known.",
            ),
        ),
        kit::labelled(theme, "Open in", target_pop_up, None),
    ];
    let mut body = body;
    if let Some(error) = &sheet.error {
        body.push(
            kit::note(error, 12., form.destructive)
                .mt(px(10.))
                .line_height(px(16.))
                .into_any_element(),
        );
    }
    body.push(
        div()
            .mt(px(18.))
            .flex()
            .gap(px(8.))
            .when(editing, |d| {
                let this = cx.entity().downgrade();
                d.child(kit::destructive_button(
                    "rule-delete",
                    "Delete",
                    theme,
                    move |_, cx| {
                        let _ = this.update(cx, delete_rule);
                    },
                ))
            })
            .child(div().flex_1())
            .child(
                crate::settings::controls::push_button("rule-cancel", "Cancel", false, theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.pane_state.rule_sheet = None;
                        cx.notify();
                    })),
            )
            .child(
                crate::settings::controls::push_button(
                    "rule-save",
                    if editing { "Save" } else { "Add" },
                    true,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| save_rule(this, cx))),
            )
            .into_any_element(),
    );
    Some(kit::sheet(
        "rule-sheet",
        460.,
        theme,
        body,
        |view, _| view.pane_state.rule_sheet = None,
        cx,
    ))
}

/// Link rules (LinkRules): where links from other apps go with no rule, and the rules in order.
fn link_rules(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let spaces = spaces(&shell, cx);
    let (default, rules) = {
        let s = &shell.read(cx).store.settings;
        (
            links::default_destination(
                s.value("externalLinkDefault"),
                s.value("openLinksInLittleBay").and_then(Value::as_bool) == Some(true),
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
        options.push(Choice::Option("newWindow".into(), "New window".into()));
    }
    let default_pop_up = {
        let shell = shell.clone();
        kit::pop_up(
            "link-default",
            options,
            &selected,
            180.,
            false,
            theme,
            move |v, cx| set_setting(&shell, "externalLinkDefault", links::destination_of(v), cx),
        )
    };
    let mut rows = vec![row(
        theme,
        "Default",
        Some("Where links from other apps open when no rule matches."),
        Some(default_pop_up),
    )];
    if rules.is_empty() {
        rows.push(row(
            theme,
            "No link rules",
            Some("Send matching links to a space, Little Bay or a new window."),
            None,
        ));
    }
    let count = rules.len();
    for (index, rule) in rules.iter().enumerate() {
        let (title, text) = links::rule_row(index, rule, |id| {
            spaces.iter().find(|(s, _)| s == id).map(|(_, n)| n.clone())
        });
        let mover = |dir: i32, icon: &str, tip: &str, off: bool| {
            let (shell, id) = (shell.clone(), rule.id.clone());
            kit::icon_button(format!("rule-{dir}-{}", rule.id), icon, tip, off, theme)
                .when(!off, |d| {
                    d.on_click(move |_, _, cx| {
                        update_store(&shell, cx, |b| {
                            let rules = b
                                .settings
                                .value("externalLinkRules")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let next = links::moved(&rules, &id, dir);
                            b.update_settings([(
                                "externalLinkRules".to_owned(),
                                Value::Array(next),
                            )]);
                        })
                    })
                })
                .into_any_element()
        };
        let id = rule.id.clone();
        rows.push(rich_row(
            theme,
            SharedString::from(title),
            Some(kit::description(theme, text, None)),
            vec![
                mover(-1, "arrow.up", "Move rule up", index == 0),
                mover(1, "arrow.down", "Move rule down", index + 1 == count),
                crate::settings::controls::push_button(
                    SharedString::from(format!("rule-edit-{id}")),
                    "Edit…",
                    false,
                    theme,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    open_rule_sheet(this, Some(id.clone()), window, cx)
                }))
                .into_any_element(),
            ],
        ));
    }
    let add = crate::settings::controls::button(
        "rule-add",
        "Add…",
        crate::settings::controls::ButtonKind::Default,
        Some("plus"),
        true,
        theme,
    )
    .on_click(cx.listener(|this, _, window, cx| open_rule_sheet(this, None, window, cx)))
    .into_any_element();
    vec![
        kit::header_with_action(
            theme,
            "Link rules",
            Some(
                "For links from other apps and Peek's Open as Tab. The first matching rule decides where a link opens.",
            ),
            vec![add],
        ),
        group(theme, rows),
    ]
}

/// Little Bay (LittleBaySettings): its shortcut from any app, the menu bar button, and when it's put away.
fn little_bay(
    view: &SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let (shortcut, hours) = {
        let s = &shell.read(cx).store.settings;
        (
            links::little_bay_combo(s.value("littleBayShortcut")),
            s.value("littleBayPutAwayAfterHours")
                .and_then(Value::as_f64),
        )
    };
    let items = crate::menu_bar::shortcut_list(&shell.read(cx).store);
    let overrides = super::shortcuts::overrides(&shell, cx);
    let taken = crate::little_bay::shortcut_taken();
    let text = links::little_bay_description(shortcut.as_ref(), taken, &items, &overrides);
    let mut controls = Vec::new();
    if let Some(combo) = &shortcut {
        let recording = view.pane_state.recording(&RecordTarget::LittleBay);
        let record = {
            let shell = shell.clone();
            move |view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
                let shell = shell.clone();
                super::shortcuts::start_recording(
                    view,
                    RecordTarget::LittleBay,
                    cx,
                    move |_, combo, cx| {
                        let code = if combo.key.chars().count() == 1 {
                            crate::platform::desktop::key_code(&combo.key)
                        } else {
                            bay_runtime::shortcuts::mac_key_code(&combo.key)
                        };
                        if let Some(value) = links::little_bay_shortcut_with_code(&combo, code) {
                            set_setting(&shell, "littleBayShortcut", value, cx);
                        }
                    },
                );
            }
        };
        let clear = {
            let shell = shell.clone();
            move |_: &mut SettingsWindow, cx: &mut Context<SettingsWindow>| {
                set_setting(&shell, "littleBayShortcut", Value::Null, cx)
            }
        };
        controls.push(super::shortcuts::shortcut_field(
            view,
            "littleBay",
            "Open Little Bay from any app",
            combo,
            true,
            recording,
            theme,
            cx,
            record,
            clear,
        ));
    }
    let on = shortcut.is_some();
    controls.push(
        toggle("setting-littleBayShortcut", on, false, theme)
            .aria_label("Open Little Bay from any app")
            .on_click({
                let shell = shell.clone();
                move |_, _, cx| {
                    let next = if on {
                        Value::Null
                    } else {
                        links::default_little_bay_shortcut()
                    };
                    set_setting(&shell, "littleBayShortcut", next, cx);
                }
            })
            .into_any_element(),
    );
    let (value, choices) = links::put_away_choices(hours);
    let put_away = {
        let shell = shell.clone();
        kit::pop_up(
            "little-bay-put-away",
            choices
                .into_iter()
                .map(|(v, t)| Choice::Option(v, t))
                .collect(),
            &value,
            150.,
            false,
            theme,
            move |v, cx| {
                let next = v.parse::<f64>().map_or(Value::Null, |h| json!(h));
                set_setting(&shell, "littleBayPutAwayAfterHours", next, cx);
            },
        )
    };
    vec![
        section_header(theme, "Little Bay", None),
        group(
            theme,
            vec![
                rich_row(
                    theme,
                    "Open Little Bay from any app",
                    Some(kit::description(theme, text, None)),
                    controls,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "littleBayMenuBarItem",
                    "Show Little Bay in the menu bar",
                    Some("A button in the menu bar that opens Little Bay."),
                    cx,
                ),
                row(
                    theme,
                    "Put away Little Bay windows",
                    Some(
                        "A Little Bay you've left alone closes. Its page is in the Library's archive, under Little Bay.",
                    ),
                    Some(put_away),
                ),
            ],
        ),
    ]
}

/// Settings › Links (LinksPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let shell = view.shell.clone();
    let mut out = link_rules(view, theme, cx);
    if crate::platform::capabilities::CURRENT.little_bay_global {
        out.extend(little_bay(view, theme, cx));
    }
    out.extend([
        section_header(theme, "Clicking links", None),
        group(
            theme,
            vec![
                setting_toggle(
                    &shell,
                    theme,
                    "peekLinksFromPinnedTabs",
                    "Open a Peek window when clicking links to other sites",
                    Some(crate::tokens::hint(
                        "From pinned tabs and favorites, as Arc does. ⌘W or Esc closes it; ⌘O opens it as a tab.",
                        "From pinned tabs and favorites, as Arc does. Ctrl+W or Esc closes it; Ctrl+O opens it as a tab.",
                    )),
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "cmdClickCreatesTabGroup",
                    crate::tokens::hint(
                        "⌘-clicking links creates tab groups",
                        "Ctrl-clicking links creates tab groups",
                    ),
                    None,
                    cx,
                ),
                setting_toggle(
                    &shell,
                    theme,
                    "optShiftClickOpensInGroup",
                    crate::tokens::hint(
                        "⌥⇧-click opens tab in group",
                        "Alt+Shift-click opens tab in group",
                    ),
                    Some(crate::tokens::hint(
                        "⌥⇧-click a tab to open it in a group with the current tab. (⌥⇧-clicking a link opens it in a split.)",
                        "Alt+Shift-click a tab to open it in a group with the current tab. (Alt+Shift-clicking a link opens it in a split.)",
                    )),
                    cx,
                ),
            ],
        ),
    ]);
    out
}
