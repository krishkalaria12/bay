//! Chromium reports registration and update state separately. Neither guarantees a site's
//! codec, device requirements or playback license will be supported.
use serde_json::Value;

const COMPONENT: &str = "oimompecagnajdejgnnjijobebaeigek";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Widevine {
    Unknown,
    Unavailable,
    Missing,
    Updating,
    UpdateFailed(Option<String>),
    Installed(String),
}

impl Widevine {
    pub fn read(answer: Option<&Value>) -> Self {
        let Some(list) = answer.and_then(Value::as_array).filter(|l| !l.is_empty()) else {
            return Self::Unknown;
        };
        let Some(component) = list.iter().find(|c| c["id"] == COMPONENT) else {
            return Self::Unavailable;
        };
        let version = component["version"]
            .as_str()
            .filter(|v| !v.is_empty() && *v != "0.0.0.0")
            .map(str::to_owned);
        match component["state"].as_str() {
            Some("updateError") => Self::UpdateFailed(version),
            Some(
                "checking" | "canUpdate" | "downloading" | "decompressing" | "patching"
                | "updating",
            ) if version.is_none() => Self::Updating,
            _ => version.map_or(Self::Missing, Self::Installed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_empty_or_failed_query_does_not_mean_the_component_is_missing() {
        assert_eq!(Widevine::read(None), Widevine::Unknown);
        assert_eq!(Widevine::read(Some(&json!([]))), Widevine::Unknown);
        assert_eq!(
            Widevine::read(Some(&json!([{"id":"other"}]))),
            Widevine::Unavailable
        );
    }

    #[test]
    fn registered_and_installed_are_distinct_even_when_an_update_fails() {
        let read = |version: &str, state: &str| {
            Widevine::read(Some(&json!([
                {"id":"other","version":"1.2.3.4"},
                {"id":COMPONENT,"version":version,"state":state}
            ])))
        };
        assert_eq!(read("", "new"), Widevine::Missing);
        assert_eq!(read("0.0.0.0", "unknown"), Widevine::Missing);
        assert_eq!(read("0.0.0.0", "downloading"), Widevine::Updating);
        assert_eq!(read("0.0.0.0", "updateError"), Widevine::UpdateFailed(None));
        assert_eq!(
            read("4.10.1.0", "updateError"),
            Widevine::UpdateFailed(Some("4.10.1.0".into()))
        );
        assert_eq!(
            read("4.10.1.0", "upToDate"),
            Widevine::Installed("4.10.1.0".into())
        );
    }
}
