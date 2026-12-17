//! Local address-field modes. A web query may offer a matching command, but only an explicit
//! prefix gives Go to a command. An unavailable or unmatched prefixed command never falls back to the web.

use super::suggest::Suggestion;
use crate::i18n::message;
use crate::store::handle::BrowserStore;

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AddressScope {
    Web,
    Commands,
    Scopes,
    Tabs,
    History,
    Spaces,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum AddressAction {
    Downloads,
    Reader,
    Translate,
    Bookmarks,
    History,
    Settings,
    Find,
    SiteSettings,
    CopyLink,
    Share,
    ClearHistory,
    SearchTabs,
    SearchHistory,
    SearchSpaces,
    Commands,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct AddressCommand {
    pub action: AddressAction,
    pub title: String,
    pub keyword: String,
}

#[derive(Clone, Debug, uniffi::Record)]
pub struct AddressSearch {
    pub scope: AddressScope,
    pub query: String,
    pub commands: Vec<AddressCommand>,
    /// Suppress suggestions from the engine, including while a command keyword is still being typed.
    pub local_only: bool,
}

fn parse(text: &str) -> (AddressScope, &str) {
    if let Some(words) = text.strip_prefix('>') {
        return (AddressScope::Commands, words.trim());
    }
    if let Some(words) = text.strip_prefix('@') {
        let (name, query) = words.split_once(char::is_whitespace).unwrap_or((words, ""));
        let scope = match name.to_ascii_lowercase().as_str() {
            "tabs" => AddressScope::Tabs,
            "history" => AddressScope::History,
            "spaces" => AddressScope::Spaces,
            _ if !words.contains(char::is_whitespace)
                && ["tabs", "history", "spaces"]
                    .iter()
                    .any(|s| s.starts_with(&name.to_ascii_lowercase())) =>
            {
                return (AddressScope::Scopes, text);
            }
            _ => return (AddressScope::Web, text),
        };
        return (scope, query.trim());
    }
    (AddressScope::Web, text)
}

#[uniffi::export]
impl BrowserStore {
    /// The host supplies the page context because its field can switch between normal and private before navigation.
    pub fn address_search(
        &self,
        text: &str,
        locale: &str,
        page: bool,
        reading: bool,
        privately: bool,
    ) -> AddressSearch {
        use AddressAction::*;
        let (scope, query) = parse(text.trim());
        let mut search = AddressSearch {
            scope,
            query: query.to_owned(),
            commands: Vec::new(),
            local_only: privately || scope != AddressScope::Web,
        };
        if matches!(
            scope,
            AddressScope::Tabs | AddressScope::History | AddressScope::Spaces
        ) || (scope == AddressScope::Web && query.is_empty())
        {
            return search;
        }

        let needle = query.to_lowercase();
        let registry = [
            (Downloads, "downloads", "pageMenu.downloads", true),
            (
                Reader,
                "reader",
                if reading {
                    "pageMenu.readerSettings"
                } else {
                    "pageMenu.showReader"
                },
                page,
            ),
            (Translate, "translate", "pageMenu.translatePage", page),
            (Bookmarks, "bookmarks", "pageMenu.bookmarks", true),
            (History, "history", "pageMenu.history", !privately),
            (Settings, "settings", "pageMenu.settings", true),
            (Find, "find", "pageMenu.find", page),
            (SiteSettings, "site settings", "pageMenu.siteSettings", page),
            (CopyLink, "copy link", "pageMenu.copyLink", page),
            (Share, "share", "pageMenu.share", page),
            (SearchTabs, "@tabs", "search.searchTabs", true),
            (SearchHistory, "@history", "history.search", !privately),
            (SearchSpaces, "@spaces", "search.searchSpaces", true),
            (
                Commands,
                "commands",
                "search.commands",
                scope != AddressScope::Commands,
            ),
            (ClearHistory, "clear history", "history.clear", !privately),
        ];
        for (action, keyword, key, available) in registry {
            let title = message(locale, key);
            let label = title.to_lowercase();
            let name = keyword.trim_start_matches('@');
            if !keyword.starts_with(&needle)
                && !name.starts_with(&needle)
                && !label.starts_with(&needle)
            {
                continue;
            }
            search.local_only = true;
            if !available
                || (scope == AddressScope::Web && needle.chars().count() < 2 && label != needle)
            {
                continue;
            }
            if action == ClearHistory
                && self
                    .history(self.active_space_id(), String::new(), 0, 1)
                    .is_empty()
            {
                continue;
            }
            search.commands.push(AddressCommand {
                action,
                title: title.to_owned(),
                keyword: keyword.to_owned(),
            });
        }
        // Prefer a menu action over a similarly named scope, and avoid crowding out normal results.
        if scope == AddressScope::Web {
            search.commands.truncate(2);
        }
        search
    }

    /// Only the current space's history. Open tabs may be in another space, but never in another privacy mode.
    pub fn local_suggestions(
        &self,
        scope: AddressScope,
        query: &str,
        privately: bool,
    ) -> Vec<Suggestion> {
        const LIMIT: usize = 30;
        let words = query.trim().to_lowercase();
        match scope {
            AddressScope::Tabs => self
                .tabs()
                .into_iter()
                .filter(|tab| tab.private == privately && !tab.url.is_empty())
                .filter(|tab| {
                    words.is_empty()
                        || tab.url.to_lowercase().contains(&words)
                        || tab.title.to_lowercase().contains(&words)
                })
                .take(LIMIT)
                .map(|tab| Suggestion::Page {
                    url: tab.url,
                    title: tab.title,
                    favicon: tab.favicon,
                    tab_id: Some(tab.id),
                    cleaned_id: None,
                    bookmarked: false,
                    visited: false,
                    location: None,
                })
                .collect(),
            AddressScope::History if !privately => self
                .history(self.active_space_id(), words, 0, LIMIT as u32)
                .into_iter()
                .map(|entry| Suggestion::Page {
                    url: entry.url,
                    title: entry.title,
                    favicon: entry.favicon,
                    tab_id: None,
                    cleaned_id: None,
                    bookmarked: false,
                    visited: true,
                    location: None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Action;
    use crate::store::model::{PERSONAL_SPACE_ID, create_tab};

    fn with_store(name: &str, test: impl FnOnce(&BrowserStore)) {
        let dir = std::env::temp_dir().join(format!("bay-address-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = BrowserStore::open(dir.to_string_lossy().into(), "start".into(), 1);
        test(&store);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn command_matches_do_not_replace_web_search_or_send_command_text_to_the_engine() {
        with_store("commands", |store| {
            let search = |text| store.address_search(text, "en", false, false, false);
            let ordinary = search("downloads nearby");
            assert!(ordinary.commands.is_empty());
            assert_eq!(ordinary.scope, AddressScope::Web);
            assert!(!ordinary.local_only);
            assert_eq!(search("downloads").scope, AddressScope::Web);
            assert!(search("d").local_only);
            assert!(search("down").local_only);
            let explicit = search("  > DoWnloads");
            assert!(explicit.local_only);
            assert_eq!(explicit.scope, AddressScope::Commands);
            assert_eq!(explicit.commands[0].action, AddressAction::Downloads);
            let unknown = search("> something else");
            assert!(unknown.commands.is_empty() && unknown.local_only);
            assert_eq!(unknown.scope, AddressScope::Commands);
            let translated = message("es", "pageMenu.downloads");
            assert_eq!(
                store
                    .address_search(translated, "es", false, false, false)
                    .commands[0]
                    .action,
                AddressAction::Downloads
            );
            assert!(search("reader").commands.is_empty());
            assert!(search("translate").commands.is_empty());
            assert_eq!(
                store
                    .address_search("reader", "en", true, true, false)
                    .commands[0]
                    .title,
                message("en", "pageMenu.readerSettings")
            );
            assert!(search("clear history").commands.is_empty());
        });
    }

    #[test]
    fn scopes_keep_history_and_private_tabs_separate() {
        with_store("scopes", |store| {
            for (text, scope, words) in [
                ("@ta", AddressScope::Scopes, "@ta"),
                ("@tabs", AddressScope::Tabs, ""),
                ("@Tabs   Test page", AddressScope::Tabs, "Test page"),
                ("@history Local", AddressScope::History, "Local"),
                ("@spaces Work", AddressScope::Spaces, "Work"),
            ] {
                let search = store.address_search(text, "en", false, false, false);
                assert_eq!(search.scope, scope);
                assert_eq!(search.query, words);
                assert!(search.local_only);
            }
            assert_eq!(
                store
                    .address_search("@someone", "en", false, false, false)
                    .scope,
                AddressScope::Web
            );
            store.dispatch(Action::Visit {
                space_id: PERSONAL_SPACE_ID.into(),
                url: "https://ordinary.example/".into(),
                title: "My visit".into(),
                favicon: None,
                now: 3,
            });
            let command =
                |privately| store.address_search("clear history", "en", false, false, privately);
            assert_eq!(
                command(false).commands[0].action,
                AddressAction::ClearHistory
            );
            assert!(command(true).commands.is_empty());
            assert_eq!(
                store
                    .local_suggestions(AddressScope::History, "Visit", false)
                    .len(),
                1
            );
            assert!(
                store
                    .local_suggestions(AddressScope::History, "", true)
                    .is_empty()
            );
            store.dispatch(Action::NewTab {
                tab: create_tab(
                    "private",
                    4,
                    "https://hidden.example/",
                    true,
                    PERSONAL_SPACE_ID,
                ),
                background: true,
            });
            assert!(
                store
                    .local_suggestions(AddressScope::Tabs, "", false)
                    .is_empty()
            );
            assert_eq!(
                store
                    .local_suggestions(AddressScope::Tabs, "hidden", true)
                    .len(),
                1
            );
            assert!(
                !store
                    .suggestions("hidden".into(), vec![], None, 5., false)
                    .items
                    .iter()
                    .any(|item| matches!(
                        item,
                        Suggestion::Page {
                            tab_id: Some(_),
                            ..
                        }
                    ))
            );
            assert!(
                store
                    .suggestions(String::new(), vec![], None, 5., true)
                    .items
                    .is_empty()
            );
        });
    }

    #[test]
    fn switching_to_a_tab_in_another_space_keeps_the_existing_tab_and_changes_space() {
        with_store("switch", |store| {
            store.dispatch(Action::CreateSpace {
                space: store.new_space("work".into(), "Work".into()),
                blank_tab: create_tab("report", 2, "https://report.example/", false, "work"),
            });
            store.dispatch(Action::SelectSpace {
                id: PERSONAL_SPACE_ID.into(),
                blank_tab: None,
            });
            let rows = store.local_suggestions(AddressScope::Tabs, "report", false);
            let Suggestion::Page {
                tab_id: Some(id), ..
            } = &rows[0]
            else {
                panic!("missing tab match")
            };
            assert!(store.dispatch(Action::ActivateTab {
                id: id.clone(),
                now: 3
            }));
            assert_eq!(store.active_tab_id(), "report");
            assert_eq!(store.active_space_id(), "work");
            assert_eq!(store.tabs().len(), 2);
        });
    }
}
