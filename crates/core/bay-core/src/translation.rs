//! Language choices are independent of the provider. A remembered pair is only a
//! candidate until the host confirms that exact target is installed for this source.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
#[serde(default, rename_all = "camelCase")]
pub struct TranslationRules {
    pub pairs: HashMap<String, String>,
    pub excluded_sites: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct TranslationPlan {
    pub excluded: bool,
    pub detect: bool,
    pub target: Option<String>,
    pub apply: bool,
}

/// Use the same language keys for detection, settings and provider capabilities.
#[uniffi::export]
pub fn translation_language(tag: &str) -> String {
    let mut parts = tag.trim().split(['-', '_']);
    let lang = parts.next().unwrap_or_default().to_ascii_lowercase();
    if lang == "zh" {
        let traditional = parts.next().is_some_and(|s| {
            matches!(s.to_ascii_lowercase().as_str(), "hant" | "tw" | "hk" | "mo")
        });
        return if traditional { "zh-Hant" } else { "zh-Hans" }.to_owned();
    }
    if !(2..=3).contains(&lang.len())
        || !lang.bytes().all(|b| b.is_ascii_alphabetic())
        || matches!(lang.as_str(), "und" | "mul" | "zxx")
    {
        return String::new();
    }
    lang
}

pub fn site_of(url: &str) -> String {
    let Ok(parsed) = url::Url::parse(url) else {
        return String::new();
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return String::new();
    }
    let host = parsed.host_str().unwrap_or_default().trim_end_matches('.');
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

impl TranslationRules {
    pub fn set_pair(&mut self, source: &str, target: &str, enabled: bool) -> bool {
        let source = translation_language(source);
        let target = translation_language(target);
        if source.is_empty() || target.is_empty() || source == target {
            return false;
        }
        if enabled {
            if self.pairs.get(&source) == Some(&target) {
                return false;
            }
            self.pairs.insert(source, target);
        } else if self.pairs.get(&source) == Some(&target) {
            self.pairs.remove(&source);
        } else {
            return false;
        }
        true
    }

    pub fn set_excluded(&mut self, url: &str, excluded: bool) -> bool {
        let site = site_of(url);
        if site.is_empty() || self.excluded_sites.contains(&site) == excluded {
            return false;
        }
        if excluded {
            self.excluded_sites.push(site);
        } else {
            self.excluded_sites.retain(|s| s != &site);
        }
        true
    }

    pub fn plan(&self, url: &str, source: &str, installed_target: Option<&str>) -> TranslationPlan {
        let site = site_of(url);
        if site.is_empty() {
            return TranslationPlan::default();
        }
        if self.excluded_sites.contains(&site) {
            return TranslationPlan {
                excluded: true,
                ..Default::default()
            };
        }
        let source = translation_language(source);
        let target = self
            .pairs
            .get(&source)
            .filter(|t| !source.is_empty() && **t != source && translation_language(t) == **t)
            .cloned();
        TranslationPlan {
            excluded: false,
            detect: !self.pairs.is_empty(),
            apply: target.is_some() && installed_target == target.as_deref(),
            target,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_rules_require_the_installed_pair_and_respect_exclusions_first() {
        let mut rules = TranslationRules::default();
        let url = "https://www.example.org/news";
        assert!(!rules.plan(url, "", None).detect);
        assert!(!rules.set_pair("en-US", "en-GB", true));
        assert!(!rules.set_pair("und", "de", true));
        assert!(rules.set_pair("es-MX", "en-US", true));
        assert!(rules.plan(url, "", None).detect);
        assert_eq!(rules.plan(url, "ES", None).target.as_deref(), Some("en"));
        assert!(!rules.plan(url, "es", None).apply);
        assert!(!rules.plan(url, "es", Some("fr")).apply);
        assert!(!rules.plan("file:///secret", "es", Some("en")).apply);
        assert!(rules.plan(url, "es", Some("en")).apply);
        assert!(rules.set_excluded("http://example.org/", true));
        let excluded = rules.plan(url, "es", Some("en"));
        assert!(
            excluded.excluded && !excluded.detect && !excluded.apply && excluded.target.is_none()
        );
        assert!(rules.set_excluded(url, false));
        assert!(rules.set_pair("es", "fr", true));
        assert!(!rules.set_pair("es", "en", false));
        assert!(!rules.plan(url, "es", Some("en")).apply);
        assert!(rules.set_pair("es", "fr", false));
        assert!(!rules.plan(url, "", None).detect);
    }

    #[test]
    fn translation_rules_keep_chinese_scripts_separate() {
        let mut rules = TranslationRules::default();
        rules.set_pair("zh-TW", "ja", true);
        assert!(rules.plan("https://a.test", "zh-Hant", Some("ja")).apply);
        assert!(!rules.plan("https://a.test", "zh-CN", Some("ja")).apply);
    }
}
