//! A history clear is scoped to the engine profile selected when the request arrives.
use super::{ControlError, resolve_public_space};
use bay_state::Browser;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct UnixMillis(f64);

pub struct ClearHistory {
    space: String,
    profile: String,
    since: Option<UnixMillis>,
}

impl ClearHistory {
    pub fn parse(b: &Browser, params: &Value) -> Result<Self, ControlError> {
        let Some(params) = params.as_object() else {
            return Err(ControlError::bad_request(
                "Expected history.clear parameters.",
            ));
        };
        if params
            .keys()
            .any(|key| !matches!(key.as_str(), "spaceId" | "sinceMs"))
        {
            return Err(ControlError::bad_request(
                "history.clear accepts only spaceId and sinceMs.",
            ));
        }
        let requested = params
            .get("spaceId")
            .map(|v| {
                v.as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or_else(|| ControlError::bad_request("Invalid spaceId."))
            })
            .transpose()?;
        let space = resolve_public_space(b, requested)?;
        let since = params
            .get("sinceMs")
            .map(|v| {
                v.as_f64()
                    .filter(|ms| (0.0..=8_640_000_000_000_000.0).contains(ms) && ms.fract() == 0.0)
                    .map(UnixMillis)
                    .ok_or_else(|| {
                        ControlError::bad_request(
                            "sinceMs must be a nonnegative whole UNIX millisecond timestamp.",
                        )
                    })
            })
            .transpose()?;
        Ok(Self {
            profile: b.engine_profile(&space),
            space,
            since,
        })
    }

    pub fn start(&self, clear: impl FnOnce(&str, &[&str], Option<f64>)) {
        clear(&self.profile, &["history"], self.since.map(|ms| ms.0));
    }

    pub fn finish(self, b: &mut Browser, cleared: Option<bool>) -> Result<Value, ControlError> {
        if cleared != Some(true) {
            return Err(ControlError::failed("Bay couldn’t clear browsing history."));
        }
        // The original space may have closed or changed profiles while the engine worked.
        let shared = b
            .spaces
            .keys()
            .find(|id| b.engine_profile_ref(id) == self.profile)
            .cloned();
        if let Some(space) = shared {
            b.clear_history(&space, self.since.map(|ms| ms.0));
        }
        Ok(json!({"cleared": true, "spaceId": self.space}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{HistoryRow, resolve_typed};

    #[test]
    fn only_engine_success_clears_shared_history_since_the_cutoff() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let space = b.settings.default_space_id().to_owned();
        let shared = b.create_space("Shared", None, None, None, Some(&space));
        let params = json!({"spaceId":shared,"sinceMs":5});
        let request = ClearHistory::parse(&b, &params).unwrap();
        assert!(!b.history_is_ready(&space));
        let mut calls = 0;
        request.start(|profile, types, since| {
            calls += 1;
            assert_eq!(profile, b.engine_profile(&space));
            assert_eq!(types, &["history"]);
            assert_eq!(since, Some(5.0));
        });
        assert_eq!(calls, 1);
        request.finish(&mut b, Some(true)).unwrap();
        assert!(!b.history_is_ready(&space));
        b.import_history(
            &space,
            &[1., 5.].map(|last_visit| HistoryRow {
                url: format!("https://example.com/{last_visit}"),
                title: String::new(),
                visits: 1.,
                last_visit,
            }),
        );
        assert!(
            super::super::dispatch_store_method(
                &mut b,
                "history.clear",
                &params,
                &Default::default()
            )
            .unwrap()
            .is_none()
        );
        let cancelled = ClearHistory::parse(&b, &params).unwrap();
        assert!(cancelled.finish(&mut b, None).is_err());
        let failed = ClearHistory::parse(&b, &params).unwrap();
        assert!(failed.finish(&mut b, Some(false)).is_err());
        assert_eq!(b.history_of(&space).len(), 2);
        let succeeded = ClearHistory::parse(&b, &params).unwrap();
        assert_eq!(
            succeeded.finish(&mut b, Some(true)).unwrap()["spaceId"],
            shared
        );
        for id in [&space, &shared] {
            assert_eq!(b.history_of(id).len(), 1);
            assert_eq!(b.history_of(id)[0].last_visit.0, 1.);
        }
    }

    #[test]
    fn only_omitted_or_empty_params_default_to_all_history() {
        use crate::control::parse_request;
        let b = Browser::new(resolve_typed, crate::clock::now_ms);
        assert!(parse_request(br#"{"id":1,"method":"history.clear","params":null}"#).is_err());
        for line in [
            r#"{"id":1,"method":"history.clear"}"#,
            r#"{"id":1,"method":"history.clear","params":{}}"#,
        ] {
            let request = parse_request(line.as_bytes()).unwrap();
            ClearHistory::parse(&b, &request.params)
                .unwrap()
                .start(|profile, _, since| {
                    assert_eq!(profile, b.engine_profile(b.settings.default_space_id()));
                    assert_eq!(since, None);
                });
        }
        for params in [
            json!(null),
            json!({"sinceMS":5}),
            json!({"spaceID":"other"}),
            json!({"sinceMs":5,"extra":true}),
        ] {
            assert!(ClearHistory::parse(&b, &params).is_err());
        }
    }

    #[test]
    fn malformed_cutoff_or_space_never_defaults_to_all_history() {
        let b = Browser::new(resolve_typed, crate::clock::now_ms);
        for value in [
            json!(null),
            json!(false),
            json!("0"),
            json!(-1),
            json!(0.5),
            json!(1e30),
        ] {
            assert!(ClearHistory::parse(&b, &json!({"sinceMs":value})).is_err());
        }
        assert!(ClearHistory::parse(&b, &json!({"spaceId":null})).is_err());
        ClearHistory::parse(&b, &json!({}))
            .unwrap()
            .start(|_, _, since| assert_eq!(since, None));
    }
}
