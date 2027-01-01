//! Desktop cosmetic filtering. Only the list-dependent part of a frame's style lives across calls.
use std::collections::HashSet;
use std::ffi::{CStr, CString};

use adblock::Engine;
use adblock::cosmetic_filter_cache::CosmeticQuery;

use super::Blocker;
use crate::metrics;

#[derive(Default)]
pub(crate) struct FrameStyle<'a> {
    pub shared: Option<&'a CStr>,
    pub css: String,
    pub generic: bool,
    pub procedural: Vec<serde_json::Value>,
}

pub(super) struct GenericSheet {
    selectors: Vec<String>,
    css: CString,
}

impl GenericSheet {
    fn new(engine: &Engine) -> Self {
        let mut selectors: Vec<_> = engine.generic_selectors().map(str::to_owned).collect();
        selectors.sort_unstable();
        let mut css = String::new();
        for selector in &selectors {
            append_rule(&mut css, selector);
        }
        Self {
            selectors,
            css: CString::new(css).expect("NUL excluded from CSS"),
        }
    }

    fn contains(&self, selector: &str) -> bool {
        self.selectors
            .binary_search_by(|s| s.as_str().cmp(selector))
            .is_ok()
    }
}

// One rule per selector so one the browser can't parse drops only itself.
fn append_rule(css: &mut String, selector: &str) {
    if !selector.is_empty() && !selector.contains(['{', '}', '\0']) {
        css.push_str(selector);
        css.push_str("{display:none!important}\n");
    }
}

pub(super) fn procedural_rules(actions: HashSet<String>) -> Vec<serde_json::Value> {
    let mut rules: Vec<_> = actions.into_iter().collect();
    rules.sort_unstable();
    rules
        .into_iter()
        .filter_map(|rule| serde_json::from_str(&rule).ok())
        .collect()
}

impl Blocker {
    pub(crate) fn frame_style(&self, url: &str) -> FrameStyle<'_> {
        let ticket = metrics::period();
        let engine = self.engine();
        let Some(site) = engine.cosmetic_rules(url, CosmeticQuery::Site) else {
            return FrameStyle {
                generic: true,
                ..Default::default()
            };
        };
        let mut frame = FrameStyle {
            generic: !site.generichide,
            procedural: procedural_rules(site.procedural_actions),
            ..Default::default()
        };
        let mut hide: Vec<_> = site.hide_selectors.into_iter().collect();
        if frame.generic {
            let sheet = self
                .generic_sheet
                .get_or_init(|| GenericSheet::new(&engine));
            // A site may name the same selector as a generic rule, or exempt just that rule.
            hide.retain(|selector| !sheet.contains(selector));
            if site
                .exceptions
                .iter()
                .any(|selector| sheet.contains(selector))
            {
                for selector in &sheet.selectors {
                    if !site.exceptions.contains(selector) {
                        append_rule(&mut frame.css, selector);
                    }
                }
            } else if !sheet.css.as_bytes().is_empty() {
                frame.shared = Some(&sheet.css);
            }
        }
        hide.sort_unstable();
        for selector in hide {
            append_rule(&mut frame.css, &selector);
        }
        metrics::frame(ticket, frame.shared.is_some());
        frame
    }

    /// Android combines group engines in order. Keep each engine's exceptions
    /// local, then deduplicate across groups before chunking the resulting CSS.
    pub(crate) fn cosmetic_css<'a>(
        blockers: impl Iterator<Item = &'a Blocker>,
        url: &str,
        classes: &[String],
        ids: &[String],
        first: bool,
    ) -> String {
        let mut seen = HashSet::new();
        let mut css = String::new();
        let mut add = |selector: String| {
            if seen.contains(&selector) {
                return;
            }
            if !seen.len().is_multiple_of(200) {
                css.push(',');
            }
            css.push_str(&selector);
            seen.insert(selector);
            if seen.len().is_multiple_of(200) {
                css.push_str("{display:none!important}\n");
            }
        };
        for blocker in blockers {
            let engine = blocker.engine();
            let query = if first {
                CosmeticQuery::Hide
            } else {
                CosmeticQuery::Exceptions
            };
            let mut site = engine.cosmetic_rules(url, query).unwrap_or_default();
            let mut hide: Vec<_> = site.hide_selectors.into_iter().collect();
            hide.sort_unstable();
            hide.into_iter().for_each(&mut add);
            if !site.generichide && (!classes.is_empty() || !ids.is_empty()) {
                site.exceptions
                    .extend(blocker.modifiers.cosmetic_exceptions().iter().cloned());
                engine
                    .hidden_class_id_selectors(classes, ids, &site.exceptions)
                    .into_iter()
                    .for_each(&mut add);
            }
        }
        if !seen.len().is_multiple_of(200) {
            css.push_str("{display:none!important}\n");
        }
        css
    }

    pub(crate) fn generic_style(&self, url: &str, classes: &[String], ids: &[String]) -> String {
        let engine = self.engine();
        let mut site = engine
            .cosmetic_rules(url, CosmeticQuery::Exceptions)
            .unwrap_or_default();
        if site.generichide {
            return String::new();
        }
        site.exceptions
            .extend(self.modifiers.cosmetic_exceptions().iter().cloned());
        let mut css = String::new();
        for selector in engine.hidden_class_id_selectors(classes, ids, &site.exceptions) {
            append_rule(&mut css, &selector);
        }
        css
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write;
    use std::sync::Arc;

    #[test]
    fn isolated_rules_skip_braces_and_empty_selectors() {
        let mut css = String::new();
        for selector in [".ad", "a{color:red}", "", "#banner", "a}"] {
            append_rule(&mut css, selector);
        }
        assert_eq!(
            css,
            ".ad{display:none!important}\n#banner{display:none!important}\n"
        );
    }

    #[test]
    fn batches_skip_the_sheet_and_frames_borrow_it_unless_exempt() {
        let mut rules = String::from(
            "##.ad\n##.keep\n#@#.keep\nnews.example#@#.ad\nnews.example##.local\nexcept.example#@#aside.ad5\n",
        );
        for i in 0..3000 {
            writeln!(rules, "##aside.ad{i}").unwrap();
        }
        let blocker = Blocker::new(&rules);
        let url = "https://news.example/";
        let site = blocker
            .engine()
            .cosmetic_rules(url, CosmeticQuery::Site)
            .unwrap();
        assert_eq!(site.hide_selectors.len(), 1);
        let batch = blocker
            .engine()
            .cosmetic_rules(url, CosmeticQuery::Exceptions)
            .unwrap();
        assert!(batch.hide_selectors.is_empty());
        assert_eq!(batch.exceptions, site.exceptions);

        let mut names: Vec<_> = (0..3998).map(|i| format!("item{i}")).collect();
        names.extend(["keep".into(), "ad".into()]);
        assert_eq!(
            blocker.generic_style("https://plain.example/", &names, &[]),
            ".ad{display:none!important}\n"
        );
        assert!(
            blocker
                .generic_style("https://news.example/", &names, &[])
                .is_empty()
        );
        assert!(blocker.generic_sheet.get().is_none());

        let first = blocker.frame_style("https://plain.example/");
        let shared = first.shared.unwrap();
        assert_eq!(shared.to_str().unwrap().lines().count(), 3000);
        for i in 0..100 {
            let frame = blocker.frame_style(&format!("https://{i}.news.example/"));
            assert_eq!(frame.shared.unwrap().as_ptr(), shared.as_ptr());
            assert_eq!(frame.css, ".local{display:none!important}\n");
        }
        let except = blocker.frame_style("https://except.example/");
        assert!(except.shared.is_none());
        assert_eq!(except.css.lines().count(), 2999);
        assert!(!except.css.contains("aside.ad5{"));
    }

    fn rules(css: &str) -> HashSet<&str> {
        css.lines().collect()
    }

    fn old_style(selectors: &[String]) -> String {
        selectors
            .iter()
            .filter(|s| !s.is_empty() && !s.contains(['{', '}']))
            .map(|s| format!("{s}{{display:none!important}}\n"))
            .collect()
    }

    #[test]
    fn desktop_matches_full_answers_for_generated_sites_and_exceptions() {
        let mut seed = 17u64;
        let mut pick = |n: u64| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) % n
        };
        let names: Vec<_> = (0..16).map(|i| format!("ad{i}")).collect();
        for _ in 0..8 {
            let mut list = String::from(
                "##.ad1\n#@#.ad1\ns2.example##div:has-text(Offer):remove()\n@@||s0.example^$generichide\n@@||s1.example^$elemhide\n",
            );
            for _ in 0..160 {
                let name = &names[pick(16) as usize];
                let selector = match pick(4) {
                    0 => format!(".{name}"),
                    1 => format!("#{name}"),
                    2 => format!(".{name} > span"),
                    _ => format!("aside.{name}"),
                };
                let prefix = match pick(4) {
                    0 => format!("s{}.example#@#", pick(6)),
                    1 => format!("s{}.example##", pick(6)),
                    2 => format!("~s{}.example##", pick(6)),
                    _ => "##".to_owned(),
                };
                writeln!(list, "{prefix}{selector}").unwrap();
            }
            let fresh = Blocker::new(&list);
            let cached = Blocker::deserialize(Arc::new(fresh.serialize())).unwrap();
            for i in 0..16 {
                let url = format!("https://sub{}.s{}.example/{}", pick(100), i % 8, pick(999));
                let page = fresh.page_resources(&url);
                if i % 8 == 0 {
                    assert!(page.generichide);
                }
                let batch = if page.generichide {
                    String::new()
                } else {
                    old_style(&fresh.hidden_selectors(&names, &names, &page.exceptions))
                };
                for blocker in [&fresh, &cached] {
                    let frame = blocker.frame_style(&url);
                    assert_eq!(frame.generic, !page.generichide);
                    assert_eq!(frame.procedural, page.procedural);
                    let shared = frame.shared.map_or("", |s| s.to_str().unwrap());
                    let css = format!("{shared}{}", frame.css);
                    assert_eq!(rules(&css), rules(&old_style(&page.hide)), "{url}");
                    assert_eq!(css.lines().count(), page.hide.len(), "{url}");
                    assert_eq!(
                        rules(&blocker.generic_style(&url, &names, &names)),
                        rules(&batch),
                        "{url}"
                    );
                }
            }
        }
    }
}
