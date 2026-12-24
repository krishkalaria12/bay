//! A deleted space's engine data (lib/profileCleanup.ts): the store queues its profile (`orphaned_profile_data`), and
//! once its pages have had time to close both engines delete it. What they couldn't delete stays queued (in
//! session.json) and is tried again at the next launch.

use std::collections::HashSet;

use bay_state::Browser;
use bay_state::store::engine_id_of;

/// How long the pages get to close before their profile's data goes (PROFILE_CLOSE_DELAY_MS).
pub const CLOSE_DELAY_MS: u64 = 1500;

/// What the cleanup does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// The profile is a space's again (its space came back before its data went): it leaves the queue as it is.
    Restored(String),
    /// Its data goes.
    Delete(String),
}

/// The next queued profile, skipping those that failed this launch.
pub fn next(b: &Browser, failed: &HashSet<String>) -> Option<Next> {
    let profile = b
        .orphaned_profile_data
        .iter()
        .find(|p| !failed.contains(*p))?
        .clone();
    Some(if b.spaces.values().any(|s| engine_id_of(s) == profile) {
        Next::Restored(profile)
    } else {
        Next::Delete(profile)
    })
}

/// What the engines kept of a profile, from their answer (`{remaining: […]}`): nothing when it all went, "data" when
/// they didn't answer.
pub fn remaining(answer: &serde_json::Value) -> Vec<String> {
    answer
        .get("remaining")
        .and_then(serde_json::Value::as_array)
        .map_or_else(
            || vec!["data".to_owned()],
            |kept| {
                kept.iter()
                    .filter_map(|k| k.as_str().map(str::to_owned))
                    .collect()
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn browser() -> Browser {
        let mut b = Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        b.create_window(Default::default());
        b
    }

    #[test]
    fn a_deleted_space_queues_its_profile_and_it_goes_next() {
        let mut b = browser();
        let work = b.create_space("Work", None, None, None, None);
        let profile = engine_id_of(&b.spaces[&work]).to_owned();
        b.delete_space(&work);
        assert_eq!(
            next(&b, &HashSet::new()),
            Some(Next::Delete(profile.clone()))
        );
        b.profile_data_deleted(&profile);
        assert_eq!(next(&b, &HashSet::new()), None);
    }

    #[test]
    fn a_failed_profile_waits_for_the_next_launch() {
        let mut b = browser();
        b.orphaned_profile_data = vec!["p1".into(), "p2".into()];
        let failed = HashSet::from(["p1".to_owned()]);
        assert_eq!(next(&b, &failed), Some(Next::Delete("p2".into())));
        let failed = HashSet::from(["p1".to_owned(), "p2".to_owned()]);
        assert_eq!(next(&b, &failed), None);
    }

    #[test]
    fn a_profile_a_space_uses_again_is_not_deleted() {
        let mut b = browser();
        let work = b.create_space("Work", None, None, None, None);
        let profile = engine_id_of(&b.spaces[&work]).to_owned();
        b.orphaned_profile_data = vec![profile.clone()];
        assert_eq!(next(&b, &HashSet::new()), Some(Next::Restored(profile)));
    }

    #[test]
    fn remaining_reads_the_engines_answer() {
        assert!(remaining(&json!({"remaining": []})).is_empty());
        assert_eq!(
            remaining(&json!({"remaining": ["WebKit data"]})),
            vec!["WebKit data"]
        );
        assert_eq!(remaining(&serde_json::Value::Null), vec!["data"]);
    }
}
