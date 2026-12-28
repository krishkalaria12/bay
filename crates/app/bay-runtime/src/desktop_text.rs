//! Desktop chrome follows the system language for the lifetime of the process.
use bay_core::i18n::{match_locale, message};
use std::sync::LazyLock;

static LANGUAGE: LazyLock<String> = LazyLock::new(|| match_locale(sys_locale::get_locale()));

pub fn language() -> &'static str {
    &LANGUAGE
}

pub fn label(key: &'static str) -> &'static str {
    message(language(), key)
}

pub fn shortcut(key: &'static str, keys: &str) -> String {
    format!("{} ({keys})", label(key))
}

pub fn tabs(locale: &str, count: usize) -> String {
    message(locale, if count == 1 { "tabs.one" } else { "tabs.count" })
        .replace("{count}", &count.to_string())
}

pub fn close_tabs(key: &'static str, count: usize) -> String {
    label(key).replace("{tabs}", &tabs(language(), count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_counts_use_catalog_order_and_english_fallback() {
        assert_eq!(tabs("fr", 1), "1 onglet");
        assert_eq!(tabs("fr", 21), "21 onglets");
        assert_eq!(tabs("ja", 8), "8個のタブ");
        assert_eq!(tabs("xx", 0), "0 tabs");
        assert_eq!(
            message("xx", "desktop.read"),
            "Bay couldn’t read your saved tabs"
        );
    }

    #[test]
    fn long_names_and_shortcuts_keep_the_entire_label() {
        assert_eq!(
            message("fr", "desktop.privacy"),
            "Confidentialité et mots de passe"
        );
        assert_eq!(
            shortcut("desktop.privacy", "Ctrl+R"),
            format!("{} (Ctrl+R)", label("desktop.privacy"))
        );
    }
}
