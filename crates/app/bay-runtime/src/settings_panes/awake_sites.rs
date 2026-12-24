//! Settings › Tabs' "Always keep these sites awake" list (AwakeSitesSection): the hosts as saved, one added from what
//! was typed, one taken away.

use bay_state::Browser;
use bay_state::store::normalize_awake_site;
use serde_json::Value;

const KEY: &str = "awakeSites";

/// The sites kept awake, as saved.
pub fn sites(b: &Browser) -> Vec<String> {
    b.settings
        .value(KEY)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// The site typed as it's kept (its host), or None when it isn't a website.
pub fn site_of(typed: &str) -> Option<String> {
    normalize_awake_site(typed)
}

/// Adds a site (as [`site_of`] gives it), once.
pub fn add(b: &mut Browser, site: &str) {
    let mut sites = sites(b);
    if !sites.iter().any(|s| s == site) {
        sites.push(site.to_owned());
        save(b, sites);
    }
}

pub fn remove(b: &mut Browser, site: &str) {
    let mut sites = sites(b);
    sites.retain(|s| s != site);
    save(b, sites);
}

fn save(b: &mut Browser, sites: Vec<String>) {
    let list = sites.into_iter().map(Value::String).collect();
    b.update_settings([(KEY.to_owned(), Value::Array(list))]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::resolve_typed;

    #[test]
    fn adds_a_typed_site_once_and_removes_it() {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        b.update_settings([(KEY.to_owned(), serde_json::json!(["slack.com"]))]);
        let site = site_of(" https://Example.com/path ").unwrap();
        add(&mut b, &site);
        add(&mut b, &site_of("example.com").unwrap());
        assert_eq!(sites(&b), ["slack.com", "example.com"]);
        assert_eq!(site_of("*.example.com"), None);
        assert_eq!(site_of("not a site"), None);
        remove(&mut b, "slack.com");
        assert_eq!(sites(&b), ["example.com"]);
    }
}
