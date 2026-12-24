//! Bay's content blocker, shared by the engines: desktop's native core and both mobile engines.
//!
//! The same filter lists drive every engine. Android matches every request against an [`adblock::Engine`] and
//! asks it for cosmetic rules; iOS converts the lists into WebKit content-blocking rules once and lets WebKit apply
//! them. Desktop matches every request of its Chromium engine against a [`Blocker`] built from the same lists, and
//! caches the compiled engine ([`Blocker::serialize`]). Tracking-parameter stripping lives here too, so the engines
//! clean navigations the same way.

mod adapt;
mod blocker;
mod body;
pub mod cookie_metrics;
/// The C ABI the engines call; public so a crate that links this one (the mobile core, plan D16) exports it too.
pub mod ffi;
pub mod guard;
mod html;
pub mod metrics;
mod modifiers;
mod preprocess;
mod removeparam;
mod tracking;

pub use blocker::{
    Blocker, Check, FilterList, ListCounts, PageResources, RequestMatch, TRUSTED_SCRIPTLETS,
    content_blocking_rule_chunks, content_blocking_rules, load_cached,
};
pub use modifiers::{ResponseMatch, set_prune_diagnostics, take_max_prune_candidates};
pub use preprocess::{Platform, preprocess, preprocess_for};
pub use tracking::TrackingParams;

#[cfg(test)]
mod regression_properties {
    use std::sync::Arc;

    use super::Blocker;

    const SEED: u64 = 0xad_b10c_2026;

    #[test]
    fn seeded_hostname_rules_anchor_hosts_and_keep_filename_patterns() {
        let mut input = SEED;
        for case in 0..64 {
            input = input.wrapping_mul(6364136223846793005).wrapping_add(1);
            let host = format!("ads-{input:x}.example");
            for prefix in ["", "*."] {
                let adapted = crate::adapt::adapt(&format!("{prefix}{host}"));
                assert_eq!(
                    adapted.main,
                    format!("||{host}^\n"),
                    "seed={SEED:#x} case={case} prefix={prefix}"
                );
                assert!(adapted.popups.is_empty(), "seed={SEED:#x} case={case}");
            }
            let filename = format!("_tracker-{input:x}.js");
            assert_eq!(
                crate::adapt::adapt(&filename).main,
                format!("{filename}\n"),
                "seed={SEED:#x} case={case}"
            );
        }
    }

    #[test]
    fn seeded_popup_and_csp_options_stay_in_their_request_realms() {
        let mut input = SEED;
        for case in 0..64 {
            input = input.wrapping_mul(6364136223846793005).wrapping_add(1);
            let host = format!("ads-{input:x}.example");
            let adapted = crate::adapt::adapt(&format!(
                "||{host}^$popup\n||{host}^$doc,csp=script-src 'none'"
            ));
            assert_eq!(
                adapted.popups,
                format!("||{host}^$document\n"),
                "seed={SEED:#x} case={case}"
            );
            assert_eq!(
                adapted.main,
                format!("||{host}^$csp=script-src 'none'\n"),
                "seed={SEED:#x} case={case}"
            );
        }
    }

    #[test]
    fn seeded_serialized_blockers_keep_rules_and_refuse_truncated_files() {
        let mut input = SEED;
        for case in 0..8 {
            input = input.wrapping_mul(6364136223846793005).wrapping_add(1);
            let host = format!("ads-{input:x}.example");
            let original = Blocker::new(&format!("||{host}^\n@@||{host}/allowed^"));
            let bytes = original.serialize();
            let copy = Blocker::deserialize(Arc::new(bytes.clone())).expect("valid cache");
            for path in ["/pixel.js", "/allowed/pixel.js"] {
                let url = format!("https://{host}{path}");
                assert_eq!(
                    copy.should_block(&url, "https://news.example/", "script", "GET"),
                    original.should_block(&url, "https://news.example/", "script", "GET"),
                    "seed={SEED:#x} case={case} url={url}"
                );
            }
            assert!(
                copy.should_block(
                    &format!("https://{host}/pixel.js"),
                    "https://news.example/",
                    "script",
                    "GET"
                ),
                "seed={SEED:#x} case={case}"
            );
            for length in [0, 1, bytes.len() / 2, bytes.len() - 1] {
                assert!(
                    Blocker::deserialize(Arc::new(bytes[..length].to_vec())).is_none(),
                    "seed={SEED:#x} case={case} length={length}"
                );
            }
            let garbage = (0..64)
                .map(|n| input.rotate_left(n) as u8)
                .collect::<Vec<_>>();
            assert!(
                Blocker::deserialize(Arc::new(garbage)).is_none(),
                "seed={SEED:#x} case={case}"
            );
        }
    }
}
