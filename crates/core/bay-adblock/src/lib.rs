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

    #[test]
    fn serialized_blocker_keeps_rules_and_refuses_truncated_or_corrupt_files() {
        let host = "ads-cache.example";
        let original = Blocker::new(&format!("||{host}^\n@@||{host}/allowed^"));
        let bytes = original.serialize();
        let copy = Blocker::deserialize(Arc::new(bytes.clone())).expect("valid cache");
        for path in ["/pixel.js", "/allowed/pixel.js"] {
            let url = format!("https://{host}{path}");
            assert_eq!(
                copy.should_block(&url, "https://news.example/", "script", "GET"),
                original.should_block(&url, "https://news.example/", "script", "GET"),
                "url={url}"
            );
        }
        assert!(copy.should_block(
            &format!("https://{host}/pixel.js"),
            "https://news.example/",
            "script",
            "GET"
        ));
        for length in [0, 1, bytes.len() / 2, bytes.len() - 1] {
            assert!(
                Blocker::deserialize(Arc::new(bytes[..length].to_vec())).is_none(),
                "length={length}"
            );
        }
        let garbage: Vec<u8> = (0..64u8).map(|n| n.wrapping_mul(37)).collect();
        assert!(Blocker::deserialize(Arc::new(garbage)).is_none());
    }
}
