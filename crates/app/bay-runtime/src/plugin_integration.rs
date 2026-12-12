//! Turn reviewed package assets into an unpacked, host-controlled Chromium extension.
//! Only the gate is persistent. It needs a live host authorization for each document.
mod lease;
#[cfg(test)]
mod tests;

use crate::plugin_policy::named;
use bay_plugins::{
    capabilities::{CapabilityKind as Kind, Scope},
    files::{Package, checked_assets},
    manifest::valid_path,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Registration {
    origin: String,
    world: String,
    script: Option<String>,
    style: Option<String>,
    extension: Option<String>,
}

// Only a static, top-level, idle content contribution can be translated.
// Never load a plugin-supplied background worker, permissions, key or web resources.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Extension {
    manifest_version: u8,
    name: String,
    version: String,
    #[serde(rename = "description")]
    _description: Option<String>,
    content_scripts: [Content; 1],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    matches: [String; 1],
    world: Option<String>,
    run_at: Option<String>,
    #[serde(default)]
    all_frames: bool,
    #[serde(default)]
    js: Vec<String>,
    #[serde(default)]
    css: Vec<String>,
}

pub struct Integration {
    path: PathBuf,
    staged: Option<tempfile::TempDir>,
    lease: lease::Lease,
    origin: String,
    world: String,
}

impl Integration {
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Publish only once the start turn succeeds and any previous install finishes.
    pub fn publish(&mut self) -> Result<(), String> {
        let temp = self.staged.take().ok_or("Already published")?;
        let path = &self.path;
        let base = path.parent().ok_or("Missing staging folder")?;
        let publish = || -> std::io::Result<()> {
            let backup = tempfile::tempdir_in(base)?;
            let old = backup.path().join("old");
            if path.try_exists()? {
                fs::rename(path, &old)?;
            }
            if let Err(e) = fs::rename(temp.path(), path) {
                let _ = fs::rename(&old, path);
                return Err(e);
            }
            Ok(())
        };
        publish().map_err(|e| e.to_string())
    }
    pub fn arm(&self, extension_id: &str) -> bool {
        self.lease.arm(extension_id)
    }
    pub fn description(&self) -> String {
        format!("{} · {}", self.origin, self.world)
    }
}

pub fn stage(
    source: &Path,
    package: &Package,
    base: &Path,
    profile: &str,
    args: Value,
    active: impl Fn() -> bool + Send + 'static,
) -> Result<Integration, String> {
    let Registration {
        origin,
        world,
        script,
        style,
        extension,
    } = serde_json::from_value(args).map_err(|_| "Invalid integration options")?;
    let manifest = &package.manifest;
    let url = url::Url::parse(&origin).map_err(|_| "Invalid page origin")?;
    if !matches!(url.scheme(), "https" | "http")
        || url.origin().ascii_serialization() != origin
        || origin.contains('*')
        || !manifest.capabilities.iter().flatten().any(|c| {
            c.kind == Kind::PageOrigin
                && matches!(&c.scope, Scope::Origin{origin: grant} if grant == &origin)
        })
        || !matches!(world.as_str(), "MAIN" | "ISOLATED")
        || !named(manifest, Kind::PageWorld, &world)
    {
        return Err("Exact page origin and execution world grants required".into());
    }
    // Chromium match patterns omit ports. The isolated gate and worker check the exact origin.
    let pattern = format!(
        "{}://{}/*",
        url.scheme(),
        url.host_str().ok_or("Missing host")?
    );
    let paths: BTreeSet<_> = manifest
        .capabilities
        .iter()
        .flatten()
        .filter_map(|cap| match &cap.scope {
            Scope::Named { name }
                if matches!(
                    cap.kind,
                    Kind::PageExtension | Kind::PageScript | Kind::PageStyle
                ) =>
            {
                Some(name.clone())
            }
            _ => None,
        })
        .collect();
    let assets = checked_assets(source, package, &paths).map_err(|e| e.0)?;
    let asset = |kind, path: &str, suffix: &str| {
        if !valid_path(path) || !path.ends_with(suffix) || !named(manifest, kind, path) {
            return Err("Missing grant for bundled asset".to_string());
        }
        let bytes = assets.get(path).ok_or("Missing bundled asset")?;
        if bytes.len() > 1024 * 1024 || std::str::from_utf8(bytes).is_err() {
            return Err("Page assets must be UTF-8 and at most 1 MiB".into());
        }
        Ok(bytes)
    };
    let (scripts, styles) = if let Some(path) = extension {
        if script.is_some() || style.is_some() || !path.ends_with("/manifest.json") {
            return Err("Use a nested extension manifest or individual assets".into());
        }
        let ext: Extension = serde_json::from_slice(asset(Kind::PageExtension, &path, ".json")?)
            .map_err(|_| "Only content-only MV3 extensions are supported")?;
        let [content] = ext.content_scripts;
        if ext.manifest_version != 3
            || ext.name.trim().is_empty()
            || ext.version.trim().is_empty()
            || content.matches[0] != pattern
            || content.all_frames
            || content.world.as_deref().unwrap_or("ISOLATED") != world
            || content.run_at.as_deref().unwrap_or("document_idle") != "document_idle"
        {
            return Err("Extension does not match reviewed top-frame integration".into());
        }
        let base = path.trim_end_matches("manifest.json");
        let relative = |files: Vec<String>| {
            files
                .into_iter()
                .map(|file| format!("{base}{file}"))
                .collect::<Vec<_>>()
        };
        (relative(content.js), relative(content.css))
    } else {
        (script.into_iter().collect(), style.into_iter().collect())
    };
    if !(1..=16).contains(&(scripts.len() + styles.len())) {
        return Err("Expected one to sixteen page assets".into());
    }
    let mut seen = BTreeSet::new();
    let mut files = vec![];
    let mut collect = |paths: Vec<String>, kind: Kind, suffix: &str| {
        let mut names = vec![];
        for path in paths {
            let bytes = asset(kind.clone(), &path, suffix)?;
            if !seen.insert(path) {
                return Err("Duplicate page asset".to_string());
            }
            let name = format!("asset{}{}", files.len(), suffix);
            files.push((name.clone(), bytes));
            names.push(name);
        }
        Ok(names)
    };
    let scripts = collect(scripts, Kind::PageScript, ".js")?;
    let styles = collect(styles, Kind::PageStyle, ".css")?;
    let lease = lease::Lease::new(active)?;
    let config = json!({"origin":origin, "world":world, "scripts":scripts, "styles":styles, "auth":lease.config});
    let wrapper = json!({
        "manifest_version":3,"name":format!("Bay · {}",manifest.id),"version":"1.0",
        "incognito":"not_allowed", "permissions":["scripting"],"host_permissions":[pattern],
        "background":{"service_worker":"worker.js"},
        "content_scripts":[{"matches":[pattern],"js":["gate.js"],"world":"ISOLATED","run_at":"document_idle"}]
    });
    let key = Sha256::digest(format!("{profile}\0{}", manifest.id));
    let key = key.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let path = base.join(&key);
    let write = || -> std::io::Result<tempfile::TempDir> {
        fs::create_dir_all(base)?;
        let temp = tempfile::tempdir_in(base)?;
        for (name, bytes) in files {
            fs::write(temp.path().join(name), bytes)?;
        }
        fs::write(temp.path().join("manifest.json"), wrapper.to_string())?;
        fs::write(
            temp.path().join("worker.js"),
            format!(
                "const integration = {config};\n{}",
                include_str!("plugin_integration/worker.js")
            ),
        )?;
        fs::write(
            temp.path().join("gate.js"),
            format!(
                "if (location.origin === {}) chrome.runtime.sendMessage('activate').catch(() => {{}});",
                json!(origin)
            ),
        )?;
        Ok(temp)
    };
    let staged = Some(write().map_err(|e| e.to_string())?);
    Ok(Integration {
        path,
        staged,
        lease,
        origin,
        world,
    })
}
