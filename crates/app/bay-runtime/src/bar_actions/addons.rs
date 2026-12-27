//! Searchable toolbar contributions. IDs are stable across title changes and separate from browser commands.
use super::BarAction;
use crate::extensions::{ActionContext, ActionState, Extension};
use crate::plugin_host::source_id;
use bay_plugins::manifest::{Manifest, ToolbarButton, ToolbarTarget};

/// A row belongs to the page and set of contributions that supplied it. Check again after
/// dismissing the palette, since dispatch runs on the next turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revision {
    pub target: Option<ActionContext>,
    pub extensions: u64,
    pub plugins: u64,
    pub focused: bool,
}

pub const EXTENSION: &str = "extension:";
pub const BUTTON: &str = "plugin-button:";

pub fn is_addon(id: &str) -> bool {
    id.starts_with(EXTENSION) || id.starts_with(BUTTON) || id.starts_with("plugin:")
}

impl Revision {
    /// A selection must still belong to the same page and service. An unrelated
    /// service updating a badge between Return and dispatch should not eat the click.
    pub fn allows(&self, id: &str, current: &Self) -> bool {
        self.focused
            && current.focused
            && self.target.is_some()
            && self.target == current.target
            && if id.starts_with(EXTENSION) {
                self.extensions == current.extensions
            } else {
                self.plugins == current.plugins
            }
    }
}

fn label(owner: &str, title: &str) -> String {
    if owner.eq_ignore_ascii_case(title) {
        owner.to_owned()
    } else {
        format!("{owner} · {title}")
    }
}

/// The caller supplies only the window's visible extensions and the active page's own state.
/// Held toolbar artwork and the manifest alone cannot establish that a page action is enabled.
pub fn extension(ext: &Extension, state: &ActionState) -> Option<BarAction> {
    if !ext.enabled || ext.has_action == Some(false) || !state.enabled {
        return None;
    }
    let mut keywords = vec![ext.name.clone(), "extension".into()];
    keywords.extend(ext.action_title.iter().cloned());
    let title = if state.title.is_empty() {
        ext.action_title
            .as_ref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&ext.name)
    } else {
        &state.title
    };
    keywords.push(title.clone());
    Some(BarAction {
        id: format!("{EXTENSION}{}", ext.id),
        title: label(&ext.name, title),
        icon: "puzzlepiece.extension".into(),
        hint: None,
        keywords,
    })
}

/// Legacy plugins are global to public windows. Portable processes are bound to
/// the public window and profile that started them, just like address providers.
pub fn plugin_in_scope(
    manifest: &Manifest,
    scope: &(String, String),
    bound: Option<&(String, String)>,
) -> bool {
    match manifest.manifest_version {
        1 => true,
        2 => bound == Some(scope),
        _ => false,
    }
}

/// One row per button, including view toggles. Keep command names and keywords searchable
/// without offering a second execution path for the same button.
pub fn plugin(
    manifest: &Manifest,
    has_page: bool,
    title: impl Fn(&ToolbarButton) -> String,
) -> Vec<BarAction> {
    let contributions = &manifest.contributes;
    let mut rows = Vec::new();
    for button in &contributions.toolbar {
        let mut keywords = vec![manifest.name.clone(), button.title.clone()];
        if let ToolbarTarget::Command(id) = &button.target {
            let Some(command) = contributions
                .commands
                .iter()
                .find(|c| c.id == *id && (!c.page || has_page))
            else {
                continue;
            };
            keywords.push(command.title.clone());
            keywords.extend(command.keywords.iter().cloned());
        }
        let title = title(button);
        keywords.push(title.clone());
        rows.push(BarAction {
            id: format!("{BUTTON}{}:{}", manifest.id, button.id),
            title: label(&manifest.name, &title),
            hint: None,
            icon: button.icon.clone(),
            keywords,
        });
    }
    for command in &contributions.commands {
        if (command.page && !has_page)
            || contributions
                .toolbar
                .iter()
                .any(|b| matches!(&b.target, ToolbarTarget::Command(id) if id == &command.id))
        {
            continue;
        }
        let mut keywords = command.keywords.clone();
        keywords.push(manifest.name.clone());
        keywords.push(command.title.clone());
        rows.push(BarAction {
            id: source_id(&manifest.id, &command.id),
            title: label(&manifest.name, &command.title),
            icon: command.icon.clone(),
            hint: None,
            keywords,
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bar_actions::shown_actions,
        extensions::{Lists, window_extensions},
    };
    use bay_state::{
        Browser,
        store::{CreateWindow, resolve_typed},
    };

    #[test]
    fn deferred_actions_reject_changed_documents_and_revoked_contributions() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.com".into()),
            ..Default::default()
        });
        let capture = |stamp| Revision {
            target: ActionContext::capture(&b, &window, |_| Some((1, stamp))),
            extensions: 1,
            plugins: 1,
            focused: true,
        };
        let old = capture(1);
        assert!(old.allows("extension:ext", &old));
        assert!(!old.allows("extension:ext", &capture(2)));
        assert!(!old.allows(
            "extension:ext",
            &Revision {
                extensions: 2,
                ..old.clone()
            }
        ));
        assert!(!old.allows(
            "plugin:notes:sync",
            &Revision {
                plugins: 2,
                ..old.clone()
            }
        ));
        assert!(!old.allows(
            "plugin-button:notes:save",
            &Revision {
                focused: false,
                ..old.clone()
            }
        ));
    }

    #[test]
    fn portable_plugins_require_their_bound_public_scope() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow::default());
        let mut manifest = bay_plugins::manifest::check(
            r#"{"manifestVersion":1,"id":"notes","name":"Notebook","version":"1.0.0"}"#,
        )
        .unwrap();
        let scope = crate::plugin_browser::window_scope(&b, &window).unwrap();
        assert!(plugin_in_scope(&manifest, &scope, None));
        manifest.manifest_version = 2;
        assert!(plugin_in_scope(&manifest, &scope, Some(&scope)));
        assert!(!plugin_in_scope(&manifest, &scope, None));
        assert!(!plugin_in_scope(
            &manifest,
            &scope,
            Some(&(window, "other".into()))
        ));
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert!(crate::plugin_browser::window_scope(&b, &private).is_err());
    }

    #[test]
    fn both_profile_and_current_page_must_allow_an_extension() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow::default());
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let mut lists = Lists::from([(
            String::new(),
            vec![Extension {
                id: "ext".into(),
                name: "Notes".into(),
                enabled: true,
                has_action: Some(true),
                ..Default::default()
            }],
        )]);
        let rows = |lists: &Lists, window: &str, enabled| {
            window_extensions(lists, &b, window)
                .into_iter()
                .filter_map(|ext| {
                    extension(
                        ext,
                        &ActionState {
                            enabled,
                            title: "Save page".into(),
                            ..Default::default()
                        },
                    )
                })
                .collect::<Vec<_>>()
        };
        let visible = rows(&lists, &w, true);
        assert_eq!(
            shown_actions("notes", &visible).0.unwrap().id,
            "extension:ext"
        );
        assert_eq!(
            shown_actions("save page", &visible).0.unwrap().id,
            "extension:ext"
        );
        assert!(rows(&lists, &w, false).is_empty());
        assert!(rows(&lists, &private, true).is_empty());
        lists.get_mut("").unwrap()[0].incognito = true;
        assert_eq!(rows(&lists, &private, true), visible);
        lists.get_mut("").unwrap()[0].enabled = false;
        assert!(rows(&lists, &private, true).is_empty());
        lists.get_mut("").unwrap()[0].enabled = true;
        lists.get_mut("").unwrap()[0].has_action = Some(false);
        assert!(rows(&lists, &w, true).is_empty());
        let other = lists.remove("").unwrap();
        lists.insert("other".into(), other);
        assert!(rows(&lists, &w, true).is_empty());
    }

    #[test]
    fn plugin_buttons_preserve_aliases_page_requirements_and_distinct_views() {
        let manifest = bay_plugins::manifest::check(r#"{
            "manifestVersion":1,"id":"notes","name":"Notebook","version":"1.0.0",
            "contributes":{
                "commands":[{"id":"clip","title":"Clip page","needs":"page","keywords":["collect"]},{"id":"sync","title":"Sync"}],
                "sidebarViews":[{"id":"list","title":"List"}],
                "toolbar":[{"id":"save","command":"clip","title":"Save"},{"id":"show","view":"list","title":"Inbox"}]
            }
        }"#).unwrap();
        let rows = plugin(&manifest, true, |b| format!("{} now", b.title));
        assert_eq!(rows.len(), 3);
        for name in ["Save", "Save now", "Clip page", "collect"] {
            assert_eq!(
                shown_actions(name, &rows).0.unwrap().id,
                "plugin-button:notes:save"
            );
        }
        let rows = plugin(&manifest, false, |b| b.title.clone());
        assert_eq!(rows.len(), 2);
        assert_eq!(
            shown_actions("Inbox", &rows).0.unwrap().id,
            "plugin-button:notes:show"
        );
        assert_eq!(
            shown_actions("Sync", &rows).0.unwrap().id,
            "plugin:notes:sync"
        );
    }
}
