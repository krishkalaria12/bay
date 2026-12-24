//! Resolve the surfaces of a validated view again at paint time. A tab belongs
//! to the stock page manager for its lifetime, including while a plugin lays it out.
use crate::{plugin_browser, plugin_policy};
use base64::{Engine, engine::general_purpose::STANDARD};
use bay_plugins::{
    capabilities::{CapabilityKind as Kind, Scope},
    manifest::{Manifest, host_pattern},
    protocol::{host_allowed, web_address},
};
use bay_state::Browser;
use bay_state::store::MAX_SPLIT_PANES;
use serde_json::Value;
use url::Url;

#[derive(Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    Tab(String),
    Web(String),
}

impl Surface {
    pub fn from_node(node: &Value) -> Option<Self> {
        match node["type"].as_str()? {
            "viewport" => Some(Self::Tab(node["tabId"].as_str()?.to_owned())),
            "web" => Some(Self::Web(node["url"].as_str()?.to_owned())),
            _ => None,
        }
    }
}

pub fn contains(view: &Value) -> bool {
    matches!(view["type"].as_str(), Some("viewport" | "web"))
        || view["children"]
            .as_array()
            .is_some_and(|children| children.iter().any(contains))
}

fn collect(node: &Value, surfaces: &mut Vec<Surface>) -> Result<(), String> {
    if node["type"] == "list" && contains(node) {
        return Err("A virtual list cannot own a page".into());
    }
    if let Some(surface) = Surface::from_node(node) {
        if surfaces.len() >= MAX_SPLIT_PANES || surfaces.contains(&surface) {
            return Err(format!(
                "Use up to {MAX_SPLIT_PANES} distinct pages per layout"
            ));
        }
        surfaces.push(surface);
    }
    if let Some(children) = node["children"].as_array() {
        for child in children {
            collect(child, surfaces)?;
        }
    }
    Ok(())
}

fn allowed(manifest: &Manifest, url: &str) -> bool {
    // CSP upgrades HTTP source expressions to HTTPS. Only accept HTTPS and
    // literal DNS names here. A wildcard grant must never allow source syntax
    // (including a star or punctuation) in the concrete frame policy.
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let origin = parsed.origin().ascii_serialization();
    if parsed.scheme() != "https" || origin.contains('*') || host_pattern(&origin).is_none() {
        return false;
    }
    manifest.capabilities.iter().flatten().any(|cap| {
        cap.kind == Kind::Embed
            && matches!(&cap.scope, Scope::Origin{origin}
            if host_allowed(std::slice::from_ref(origin), url))
    })
}

/// Called only after the view protocol has checked node types, fields and depth.
pub fn plan(
    manifest: &Manifest,
    b: &Browser,
    slot: &str,
    view: &Value,
) -> Result<Vec<Surface>, String> {
    let (window, _) = plugin_browser::scope(b)?;
    plan_for_window(manifest, b, &window, slot, view)
}

/// Paint an already authorized layout against its original window. This never
/// changes focus or authorizes a new plugin request for an inactive window.
pub fn plan_for_window(
    manifest: &Manifest,
    b: &Browser,
    window: &str,
    slot: &str,
    view: &Value,
) -> Result<Vec<Surface>, String> {
    let mut surfaces = Vec::new();
    collect(view, &mut surfaces)?;
    if surfaces.is_empty() {
        return Ok(surfaces);
    }
    let scope = plugin_browser::window_scope(b, window)?;
    if slot != "root" || b.shown_peek(&scope.0).is_some() {
        return Err("Pages require the main window's root layout".into());
    }
    let mut tabs = Vec::new();
    for surface in &surfaces {
        match surface {
            Surface::Web(url) if !allowed(manifest, url) => {
                return Err("Embedded origin not granted".into());
            }
            Surface::Web(_) => {}
            Surface::Tab(id) => {
                if !plugin_policy::browser(manifest, Kind::Viewport, &scope)
                    || plugin_browser::scoped_tab(b, &scope.0, &scope.1, id)
                        .is_none_or(|tab| !web_address(&tab.url))
                {
                    return Err("Viewport unavailable or outside the grant".into());
                }
                tabs.push(id.as_str());
            }
        }
    }
    // The browser owns lifecycle, focus and DevTools for the active split.
    // Never attach a hidden page or leave a split pane running under another.
    if !tabs.is_empty() {
        let active = b.active_tab_id_ref(&scope.0, None).ok_or("No active tab")?;
        let complete = b.split_of(active).map_or(tabs.len() == 1, |split| {
            split.tab_ids.len() == tabs.len()
                && split.tab_ids.iter().all(|id| tabs.contains(&id.as_str()))
        });
        if !tabs.contains(&active) || !complete {
            return Err("Present the active tab or all panes of its current split".into());
        }
    }
    Ok(surfaces)
}

/// The outer document has no script or privileged bridge. Pin the frame to
/// one canonical origin even if the grant includes sibling subdomains.
pub fn wrapper(manifest: &Manifest, address: &str) -> Option<String> {
    if !allowed(manifest, address) {
        return None;
    }
    let url = Url::parse(address).ok()?;
    let origin = url.origin().ascii_serialization();
    let src = url
        .as_str()
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let html = format!(
        r#"<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; frame-src {origin}; base-uri 'none'; form-action 'none'; style-src 'unsafe-inline'"><style>body{{margin:0}}iframe{{display:block;border:0;width:100%;height:100vh}}</style><iframe sandbox="allow-scripts" title="{origin}" referrerpolicy="no-referrer" src="{src}"></iframe>"#
    );
    Some(format!("data:text/html;base64,{}", STANDARD.encode(html)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};
    use serde_json::json;

    fn manifest() -> Manifest {
        bay_plugins::manifest::check(&json!({"manifestVersion":2,"apiVersion":1,"id":"tiling","name":"Tiling","version":"1",
            "capabilities":[{"kind":"viewport","scope":{"type":"browser","window":"current","profile":"current","private":false}},
                {"kind":"embed","scope":{"type":"origin","origin":"https://*.example.org"}}]
        }).to_string()).unwrap()
    }

    fn setup() -> (Browser, String, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow {
            url: Some("https://example.com".into()),
            ..Default::default()
        });
        let tab = b.active_tab_id(&window, None).unwrap();
        (b, window, tab)
    }

    #[test]
    fn rechecks_visibility_and_window_ownership() {
        let (mut b, w, a) = setup();
        let m = manifest();
        let one = json!({"type":"viewport","tabId":a});
        assert!(plan(&m, &b, "root", &one).is_ok());
        assert!(plan(&m, &b, "left", &one).is_err());
        let other = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://example.org".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let pair = json!({"type":"row","children":[one,{"type":"viewport","tabId":other}]});
        assert!(plan(&m, &b, "root", &one).is_err());
        assert!(plan(&m, &b, "root", &pair).is_err());
        b.create_split(&[a, other], "horizontal").unwrap();
        assert_eq!(plan(&m, &b, "root", &pair).unwrap().len(), 2);
        assert!(plan(&m, &b, "root", &one).is_err());
        let second = b.create_window(CreateWindow::default());
        assert!(plan(&m, &b, "root", &pair).is_err());
        assert!(plan_for_window(&m, &b, &w, "root", &pair).is_ok());
        assert!(plan_for_window(&m, &b, &second, "root", &pair).is_err());
        b.windows.get_mut(&w).unwrap().incognito = true;
        assert!(plan_for_window(&m, &b, &w, "root", &pair).is_err());
    }

    #[test]
    fn rejects_virtual_duplicate_unapproved_and_private_pages() {
        let (mut b, w, a) = setup();
        let mut m = manifest();
        let one = json!({"type":"viewport","tabId":a});
        let web = json!({"type":"web","url":"https://example.org"});
        assert!(plan(&m, &b, "root", &json!({"type":"list","children":[one]})).is_err());
        assert!(plan(&m, &b, "root", &json!({"type":"row","children":[web,web]})).is_err());
        b.windows.get_mut(&w).unwrap().incognito = true;
        assert!(plan(&m, &b, "root", &web).is_err());
        b.windows.get_mut(&w).unwrap().incognito = false;
        m.capabilities = None;
        assert!(plan(&m, &b, "root", &one).is_err());
        assert!(plan(&m, &b, "root", &web).is_err());
    }

    #[test]
    fn pins_frame_to_granted_origin_and_escapes_attributes() {
        let m = manifest();
        for bad in [
            "https://example.org.evil.test",
            "https://*.example.org",
            "https://foo;bar.example.org",
            "https://example.org:9443",
            "https://x@example.org",
            "data:text/html,x",
            "http://example.org",
        ] {
            assert!(wrapper(&m, bad).is_none());
        }
        let data = wrapper(&m, "https://a.example.org/?x=<tag>&y=\"").unwrap();
        let html =
            String::from_utf8(STANDARD.decode(data.split_once(',').unwrap().1).unwrap()).unwrap();
        assert!(html.contains("frame-src https://a.example.org;"));
        assert!(html.contains(r#"sandbox="allow-scripts""#));
        assert!(html.contains("x=%3Ctag%3E&amp;y=%22"));
    }
}
