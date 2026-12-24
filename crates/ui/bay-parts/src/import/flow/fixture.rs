//! Import outcomes supplied by background checks, without reading browser profiles or secrets.

use super::*;

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub(super) fn details(flow: &mut ImportFlow, command: &Value) {
    if let Some(unlocking) = command["unlocking"].as_bool() {
        flow.unlocking = unlocking;
    }
    if let Some(preparing) = command["preparing"].as_u64() {
        flow.preparing = preparing as usize;
    }
    if let Some(error) = command.get("error") {
        flow.error = error.as_str().map(str::to_owned);
    }
    if let Some(notes) = command.get("notes") {
        flow.notes = strings(notes);
    }
    if let Some(counts) = command.get("counts") {
        let count = |key: &str| counts[key].as_u64().unwrap_or(0) as usize;
        flow.counts = Counts {
            bookmarks: count("bookmarks"),
            history: count("history"),
            tabs: count("tabs"),
            passwords: count("passwords"),
            cookies: count("cookies"),
            addresses: count("addresses"),
            cards: count("cards"),
            extensions: count("extensions"),
            extension_settings: count("extensionSettings"),
            ..Counts::default()
        };
    }
    if let Some(failures) = command["failures"].as_array() {
        flow.failures = failures
            .iter()
            .filter_map(|f| {
                Some(Failure {
                    kind: f["kind"].as_str()?.to_owned(),
                    profiles: strings(&f["profiles"]),
                })
            })
            .collect();
    }
    if let Some(locked) = command["locked"].as_array() {
        flow.locked = locked
            .iter()
            .filter_map(|p| {
                Some(Locked {
                    id: p["id"].as_str()?.to_owned(),
                    name: p["name"].as_str()?.to_owned(),
                    spaces: strings(&p["spaces"]),
                })
            })
            .collect();
    }
}
