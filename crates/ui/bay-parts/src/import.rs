//! Bringing things over from another browser: where the importer looks, what each browser's icon is, and the flow that
//! the import window and onboarding's handoff both run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

#[cfg(target_os = "macos")]
use bay_import::browsers::Places;
use gpui::{Image, ImageFormat};

mod flow;

pub use flow::ImportFlow;

/// An import handed off by setup remains the same job when opened in the import window.
#[derive(Default)]
pub struct BackgroundImport(pub Option<gpui::Entity<ImportFlow>>);
impl gpui::Global for BackgroundImport {}

/// Where the importer looks. BAY_IMPORT_ROOT (an Application Support folder) and BAY_IMPORT_APPS (Applications
/// folders, ':' between) point it at stand-in profiles; a test instance (BAY_BACKGROUND) without them reads none, so a
/// check never opens the person's own browsers' data.
#[cfg(target_os = "macos")]
pub fn places() -> Option<Places> {
    if let Some(root) = std::env::var_os("BAY_IMPORT_ROOT").filter(|r| !r.is_empty()) {
        let applications = std::env::var("BAY_IMPORT_APPS")
            .map(|apps| {
                apps.split(':')
                    .filter(|a| !a.is_empty())
                    .map(std::path::PathBuf::from)
                    .collect()
            })
            .unwrap_or_default();
        return Some(Places {
            support: root.into(),
            applications,
        });
    }
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        return None;
    }
    std::env::var_os("HOME").map(|home| Places::home(std::path::Path::new(&home)))
}

/// Discovery uses the platform's existing browser roots and profile identity.
pub(super) async fn list_browsers(
    cx: &mut gpui::AsyncApp,
) -> Result<Vec<serde_json::Value>, String> {
    #[cfg(target_os = "macos")]
    {
        let places = places();
        Ok(cx
            .background_executor()
            .spawn(async move { places.map(|p| p.list()).unwrap_or_default() })
            .await)
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        let _ = cx;
        let answer = bay_platform::services::answer(
            bay_platform::services::Verb::ImportList,
            serde_json::json!({}),
        )
        .await;
        serde_json::from_value(answer).map_err(|_| {
            "Couldn’t look for other browsers on this device. Close this window and open it again."
                .to_owned()
        })
    }
}

macro_rules! bundled {
    ($($id:literal),*) => {
        &[$(($id, include_bytes!(concat!("../assets/browsers/", $id, ".png")))),*]
    };
}

/// The browsers' icons bundled with the app.
const BROWSER_ICONS: &[(&str, &[u8])] = bundled!(
    "arc", "dia", "chrome", "brave", "edge", "firefox", "zen", "safari", "opera", "operaGX",
    "vivaldi", "chromium", "helium", "island"
);

const APP_ICON: &[u8] = include_bytes!("../assets/app-icon.png");

thread_local! {
    static ICONS: RefCell<HashMap<&'static str, Arc<Image>>> = RefCell::new(HashMap::new());
}

fn cached(key: &'static str, bytes: &'static [u8]) -> Arc<Image> {
    ICONS.with_borrow_mut(|icons| {
        icons
            .entry(key)
            .or_insert_with(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
            .clone()
    })
}

/// A browser's icon by its id (Dia's tabs take Dia's; Chrome's channels take Chrome's).
pub fn browser_icon(id: &str) -> Option<Arc<Image>> {
    let id = match id {
        bay_import::browsers::DIA_TABS_ID => "dia",
        "chromeBeta" | "chromeDev" | "chromeCanary" => "chrome",
        other => other,
    };
    BROWSER_ICONS
        .iter()
        .find(|(name, _)| *name == id)
        .map(|(name, bytes)| cached(name, bytes))
}

/// Bay's own icon (lib/assets.ts APP_ICON).
pub fn app_icon() -> Arc<Image> {
    cached("bay", APP_ICON)
}
