//! boosts.json as the Library lists it (lib/boosts.ts parseBoostDocument, LibraryPage.tsx BoostsSection): every site's
//! Boosts, its switch and each Boost's, and deleting one. The rest of the document is kept as it was written.

use bay_state::DataDir;
use serde_json::{Map, Value};

use crate::history_page::matches_query;

pub const BOOSTS: &str = "boosts.json";

/// What the Library shows of a Boost.
#[derive(Clone, Debug, PartialEq)]
pub struct BoostRow {
    pub id: String,
    pub host: String,
    pub name: String,
    pub enabled: bool,
    pub created_at: f64,
    /// What it changes (boostSummary).
    pub summary: String,
}

/// The Boosts document, kept whole so what the Library doesn't show survives its writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoostsDoc(pub Map<String, Value>);

/// A Boost's site as normalizeBoost has it: lowercase, without "www." or the last dot; letters, digits, dots, hyphens.
pub fn boost_host(raw: &str) -> Option<String> {
    let lower = raw.trim().to_lowercase();
    let host = lower.strip_suffix('.').unwrap_or(&lower);
    let host = host.strip_prefix("www.").unwrap_or(host);
    let ok = !host.is_empty()
        && host.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    ok.then(|| host.to_owned())
}

fn row(raw: &Value, script_on: bool) -> Option<BoostRow> {
    let b = raw.as_object()?;
    let id = b.get("id")?.as_str().filter(|s| !s.is_empty())?.to_owned();
    let host = boost_host(b.get("host")?.as_str()?)?;
    let num = |k: &str| b.get(k).and_then(Value::as_f64).filter(|n| n.is_finite());
    let name = b
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let size = num("size").map_or(1., |s| s.clamp(0.5, 3.));
    let list_len = |k: &str| {
        b.get(k).and_then(Value::as_array).map_or(0, |l| {
            l.iter()
                .filter(|s| s.as_str().is_some_and(|s| !s.trim().is_empty()))
                .count()
        })
    };
    let color = b.get("color").and_then(Value::as_object);
    let font = b
        .get("font")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    let text_case = b.get("textCase").and_then(Value::as_str);
    let css = b.get("css").and_then(Value::as_str).unwrap_or_default();
    let zaps = list_len("zaps");
    let parts: Vec<String> = [
        color.map(|c| {
            if c.get("theme") == Some(&Value::Bool(true)) {
                "Space colours".to_owned()
            } else {
                "Colours".to_owned()
            }
        }),
        (b.get("invert") == Some(&Value::Bool(true))).then(|| "Inverted".to_owned()),
        (!font.is_empty()).then(|| font.to_owned()),
        (size != 1.).then(|| format!("{}%", (size * 100.).round())),
        matches!(text_case, Some("uppercase" | "lowercase" | "capitalize"))
            .then(|| "Case".to_owned()),
        (zaps > 0).then(|| format!("{zaps} zapped")),
        (list_len("focus") > 0).then(|| "Focus".to_owned()),
        (!css.trim().is_empty()).then(|| "CSS".to_owned()),
        script_on.then(|| "JavaScript".to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(BoostRow {
        id,
        host,
        name: if name.is_empty() {
            "My Boost".into()
        } else {
            name.to_owned()
        },
        enabled: b.get("enabled") != Some(&Value::Bool(false)),
        created_at: num("createdAt").unwrap_or(0.),
        summary: if parts.is_empty() {
            "No changes yet".into()
        } else {
            parts.join(" · ")
        },
    })
}

impl BoostsDoc {
    /// The document's text: none is no Boosts, one that isn't an object an error.
    pub fn parse(json: Option<&str>) -> Result<Self, String> {
        let Some(json) = json else {
            return Ok(Self::default());
        };
        match serde_json::from_str::<Value>(json).map_err(|e| e.to_string())? {
            Value::Object(map) => Ok(Self(map)),
            _ => Err("Boosts file isn't a JSON object".into()),
        }
    }

    pub fn load(dir: &DataDir) -> Result<Self, String> {
        Self::parse(dir.read(BOOSTS).map_err(|e| e.to_string())?.as_deref())
    }

    pub fn save(&self, dir: &DataDir) -> Result<(), String> {
        dir.write(BOOSTS, &Value::Object(self.0.clone()).to_string())
            .map_err(|e| e.to_string())
    }

    /// Boosts' own switch (Settings › Boosts): on unless turned off.
    pub fn on(&self) -> bool {
        self.0.get("on") != Some(&Value::Bool(false))
    }

    pub fn set_on(&mut self, on: bool) {
        self.0.insert("on".into(), Value::Bool(on));
    }

    fn boosts(&self) -> impl Iterator<Item = (&String, &Value)> {
        self.0
            .get("boosts")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
    }

    fn script_on(&self, id: &str) -> bool {
        self.0
            .get("scripts")
            .and_then(|s| s.get(id))
            .and_then(|s| s.get("enabled"))
            == Some(&Value::Bool(true))
    }

    /// Every valid Boost.
    pub fn rows(&self) -> Vec<BoostRow> {
        self.boosts()
            .filter_map(|(_, raw)| {
                let id = raw.get("id").and_then(Value::as_str).unwrap_or_default();
                row(raw, self.script_on(id))
            })
            .collect()
    }

    fn boost_key(&self, id: &str) -> Option<String> {
        self.boosts()
            .find(|(_, raw)| raw.get("id").and_then(Value::as_str) == Some(id))
            .map(|(k, _)| k.clone())
    }

    /// Switches one Boost on or off (updateBoost's enabled), stamping its change.
    pub fn set_enabled(&mut self, id: &str, enabled: bool, now: f64) -> bool {
        let Some(key) = self.boost_key(id) else {
            return false;
        };
        let Some(b) = self
            .0
            .get_mut("boosts")
            .and_then(|b| b.get_mut(&key))
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        b.insert("enabled".into(), Value::Bool(enabled));
        b.insert("updatedAt".into(), serde_json::json!(now as i64));
        true
    }

    /// Deletes the Boost and its script (deleteBoost).
    pub fn delete(&mut self, id: &str) -> bool {
        let Some(key) = self.boost_key(id) else {
            return false;
        };
        if let Some(b) = self.0.get_mut("boosts").and_then(Value::as_object_mut) {
            b.shift_remove(&key);
        }
        for field in ["scripts", "elementRules"] {
            if let Some(s) = self.0.get_mut(field).and_then(Value::as_object_mut) {
                s.shift_remove(id);
            }
        }
        true
    }
}

/// The Boosts that match, by site (sites A to Z, each site's oldest first), as BoostsSection groups them.
pub fn boost_sites(rows: &[BoostRow], query: &str) -> Vec<(String, Vec<BoostRow>)> {
    let mut sorted: Vec<&BoostRow> = rows.iter().collect();
    sorted.sort_by(|a, b| {
        a.host
            .cmp(&b.host)
            .then(a.created_at.total_cmp(&b.created_at))
    });
    let mut sites: Vec<(String, Vec<BoostRow>)> = Vec::new();
    for b in sorted
        .into_iter()
        .filter(|b| matches_query(query, &[&b.name, &b.host]))
    {
        match sites.last_mut() {
            Some((host, list)) if *host == b.host => list.push(b.clone()),
            _ => sites.push((b.host.clone(), vec![b.clone()])),
        }
    }
    sites
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> BoostsDoc {
        BoostsDoc::parse(Some(
            &serde_json::json!({
                "on": true,
                "boosts": {
                    "b2": {"id": "b2", "host": "www.News.example", "name": "Reader", "createdAt": 5, "css": "body{}", "size": 1.25,
                           "zaps": [".ad", ""], "color": {"theme": true}},
                    "b1": {"id": "b1", "host": "news.example", "name": " ", "createdAt": 1, "enabled": false},
                    "b3": {"id": "b3", "host": "art.example", "name": "Gallery", "createdAt": 9, "invert": true, "font": "Inter",
                           "textCase": "uppercase", "focus": ["main"]},
                    "bad": {"id": "bad", "host": "https://x.example/"}
                },
                "scripts": {"b3": {"code": "1", "enabled": true}},
                "scriptsAcknowledged": true
            })
            .to_string(),
        ))
        .unwrap()
    }

    #[test]
    fn lists_each_site_with_what_its_boosts_change() {
        let d = doc();
        let sites = boost_sites(&d.rows(), "");
        let names: Vec<(&str, Vec<&str>)> = sites
            .iter()
            .map(|(h, l)| (h.as_str(), l.iter().map(|b| b.name.as_str()).collect()))
            .collect();
        assert_eq!(
            names,
            [
                ("art.example", vec!["Gallery"]),
                ("news.example", vec!["My Boost", "Reader"])
            ]
        );
        assert_eq!(
            sites[0].1[0].summary,
            "Inverted · Inter · Case · Focus · JavaScript"
        );
        assert_eq!(
            sites[1].1[1].summary,
            "Space colours · 125% · 1 zapped · CSS"
        );
        assert_eq!(sites[1].1[0].summary, "No changes yet");
        assert!(!sites[1].1[0].enabled);
        assert_eq!(boost_sites(&d.rows(), "gallery").len(), 1);
    }

    #[test]
    fn switches_and_deletes_keep_the_rest_of_the_document() {
        let mut d = doc();
        assert!(d.on());
        d.set_on(false);
        assert!(!d.on());
        assert!(d.set_enabled("b1", true, 50.));
        assert!(d.rows().iter().find(|b| b.id == "b1").unwrap().enabled);
        assert!(d.delete("b3"));
        assert!(d.0["scripts"].get("b3").is_none());
        assert_eq!(d.0["scriptsAcknowledged"], Value::Bool(true));
        assert!(!d.delete("b3"));
    }

    #[test]
    fn hosts_are_normalized_as_normalize_boost_does() {
        assert_eq!(
            boost_host(" WWW.Example.com. ").as_deref(),
            Some("example.com")
        );
        assert_eq!(boost_host("a b"), None);
        assert_eq!(boost_host("example.com/x"), None);
        assert!(BoostsDoc::parse(Some("[]")).is_err());
        assert!(BoostsDoc::parse(None).unwrap().on());
    }
}
