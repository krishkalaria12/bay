//! New Tab's check-in and release notes use the same saved documents and expiry as the React app.

use serde_json::{Value, json};

pub const CHECK_IN_AFTER: f64 = 7. * 24. * 60. * 60. * 1000.;
pub const POSTCARD_FOR: f64 = 24. * 60. * 60. * 1000.;
pub const RELEASE_NOTES: &str = "release-notes.json";

pub fn check_in_due(onboarding: &Value, now: f64) -> bool {
    onboarding["defaultBrowserTrialStartedAt"]
        .as_f64()
        .is_some_and(|at| at.is_finite() && now - at >= CHECK_IN_AFTER)
        && onboarding["defaultBrowserCheckInDoneAt"].is_null()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Banner {
    CheckIn,
    Diagnostics,
}

/// The trial check-in can accompany a release postcard. Diagnostics waits for both to clear.
pub fn banner(
    onboarding: &Value,
    now: f64,
    notes: bool,
    asked: impl FnOnce() -> bool,
) -> Option<Banner> {
    if check_in_due(onboarding, now) {
        Some(Banner::CheckIn)
    } else if !notes && !asked() {
        Some(Banner::Diagnostics)
    } else {
        None
    }
}

/// Notes currently bundled with the app. Unknown releases never claim to have notes.
pub fn has_notes(version: &str) -> bool {
    version == "1.0"
}

pub fn track_version(
    saved: Option<&Value>,
    version: &str,
    existing: bool,
    now: f64,
    force: bool,
) -> Value {
    let updated = saved.map_or(existing, |s| s["lastVersion"].as_str() != Some(version));
    let mut pending = saved.map(|s| s["pending"].clone()).unwrap_or(Value::Null);
    if (force || updated) && has_notes(version) {
        pending = json!({"version":version,"since":now});
    }
    if pending["since"]
        .as_f64()
        .is_none_or(|at| !at.is_finite() || now - at > POSTCARD_FOR)
        || !pending["version"].as_str().is_some_and(has_notes)
    {
        pending = Value::Null;
    }
    json!({"version":1,"lastVersion":version,"pending":pending})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_in_waits_a_week_and_stays_dismissed() {
        let mut doc = json!({"defaultBrowserTrialStartedAt":1000.});
        assert!(!check_in_due(&doc, CHECK_IN_AFTER));
        assert!(check_in_due(&doc, CHECK_IN_AFTER + 1000.));
        doc["defaultBrowserCheckInDoneAt"] = json!(CHECK_IN_AFTER + 1000.);
        assert!(!check_in_due(&doc, CHECK_IN_AFTER * 2.));
        assert!(!check_in_due(&json!({}), CHECK_IN_AFTER * 2.));
    }

    #[test]
    fn diagnostics_waits_for_check_in_and_notes() {
        let mut doc = json!({"defaultBrowserTrialStartedAt":0.});
        assert_eq!(
            banner(&doc, CHECK_IN_AFTER, true, || false),
            Some(Banner::CheckIn)
        );
        doc["defaultBrowserCheckInDoneAt"] = json!(CHECK_IN_AFTER);
        assert_eq!(banner(&doc, CHECK_IN_AFTER, true, || false), None);
        assert_eq!(
            banner(&doc, CHECK_IN_AFTER, false, || false),
            Some(Banner::Diagnostics)
        );
        assert_eq!(banner(&doc, CHECK_IN_AFTER, false, || true), None);
    }

    #[test]
    fn release_postcards_expire_and_fresh_installs_do_not_get_one() {
        assert!(track_version(None, "1.0", false, 0., false)["pending"].is_null());
        let update = track_version(None, "1.0", true, 1000., false);
        assert_eq!(update["pending"]["version"], "1.0");
        assert!(
            !track_version(Some(&update), "1.0", true, POSTCARD_FOR, false)["pending"].is_null()
        );
        assert!(
            track_version(Some(&update), "1.0", true, POSTCARD_FOR + 1001., false)["pending"]
                .is_null()
        );
        assert!(track_version(None, "2.0", true, 0., true)["pending"].is_null());
    }
}
