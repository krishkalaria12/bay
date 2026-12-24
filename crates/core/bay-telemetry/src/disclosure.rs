//! The same schema that accepts a record supplies its user-facing explanation.
use crate::sanitize::REGISTRY;
use std::sync::OnceLock;

const GROUPS: [&str; 8] = [
    "With everything",
    "Crashes and errors",
    "Usage",
    "Speed",
    "The daily count",
    "Even with sharing off",
    "The local copy",
    "Never",
];

pub struct Group {
    pub title: &'static str,
    pub lines: Vec<String>,
}

pub fn groups() -> &'static [Group] {
    static GROUPED: OnceLock<Vec<Group>> = OnceLock::new();
    GROUPED.get_or_init(|| {
        let schema = &*REGISTRY;
        let events = schema["events"].as_object().expect("event list");
        GROUPS
            .into_iter()
            .map(|title| {
                let mut lines = Vec::new();
                if let Some(summary) = schema["disclosures"][title].as_str() {
                    lines.push(summary.to_owned());
                }
                for event in events.values().filter(|event| event["group"] == title) {
                    if let Some(line) = event["line"].as_str()
                        && !lines.iter().any(|s| s == line)
                    {
                        lines.push(line.to_owned());
                    }
                }
                Group { title, lines }
            })
            .collect()
    })
}

fn byte(id: &str, i: usize) -> usize {
    // A v7 UUID starts with a timestamp. Use the random suffix.
    let i = id.len().saturating_sub(6) + i;
    id.get(i..i + 2)
        .and_then(|s| usize::from_str_radix(s, 16).ok())
        .unwrap_or_default()
}

/// A local mnemonic, not unique enough for lookup or authentication.
pub fn name(id: &str) -> String {
    let adjective = [
        "Amber", "Bright", "Calm", "Daring", "Gentle", "Merry", "Quiet", "Swift",
    ][byte(id, 0) % 8];
    let animal = [
        "Badger", "Finch", "Fox", "Heron", "Lynx", "Otter", "Panda", "Seal",
    ][byte(id, 2) % 8];
    format!("{adjective} {animal}")
}

pub fn colors(id: &str) -> [u32; 3] {
    const PALETTE: [u32; 8] = [
        0x00796B, 0x0288D1, 0x3949AB, 0x6A1B9A, 0xAD1457, 0xD84315, 0xF9A825, 0x66BB6A,
    ];
    [0, 2, 4].map(|offset| PALETTE[(byte(id, 4) + offset) % 8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_event_is_disclosed() {
        let schema = &*REGISTRY;
        for (key, event) in schema["events"].as_object().unwrap() {
            let line = event["line"].as_str().unwrap();
            assert!(
                !line.trim().is_empty()
                    && groups().iter().any(|group| event["group"] == group.title
                        && group.lines.iter().any(|s| s == line)),
                "{key}"
            );
        }
        assert!(groups().iter().all(|group| !group.lines.is_empty()));
    }

    #[test]
    fn mnemonic_matches_the_inbox() {
        assert_eq!(name("123456ab-f048-76ef-baa9-72aef30a0706"), "Calm Seal");
        assert_eq!(
            colors("123456ab-f048-76ef-baa9-72aef30a0706"),
            [0xF9A825, 0x00796B, 0x3949AB]
        );
    }
}
