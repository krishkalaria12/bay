//! `bay config` and `bay theme`: live-socket-first settings and theme editors with safe offline
//! `session.json` fallback when Bay isn't running.
//!
//! Enforces Bay's control-switch sovereignty invariant: `cliControl` cannot be modified via CLI.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Subcommand};
use serde_json::{Map, Value, json};

use crate::browsing::documents_root;
use crate::call_cli::format_outline;
use crate::control_client::ControlClient;
use crate::endpoint::data_root;
use crate::output::{fail, say};

const PROTECTED_KEYS: &[&str] = &["cliControl"];
const PRESET_COLORS: &[&str] = &[
    "plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral",
];

// ============================================================================
// bay config
// ============================================================================

#[derive(Args)]
pub struct ConfigArgs {
    /// always edit session.json directly without contacting a running Bay
    #[arg(long, global = true)]
    pub offline: bool,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<ConfigCommand>,
}

#[derive(Subcommand)]
pub enum ConfigCommand {
    /// read one setting key (or all settings when omitted)
    Get { key: Option<String> },
    /// set a setting key to a value (parsed as JSON if valid, else string)
    Set { key: String, value: String },
    /// reset a setting key (or all non-protected settings when omitted)
    Reset { key: Option<String> },
    /// print the path to Bay's session.json document
    Path,
}

pub async fn run_config(args: ConfigArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let session_path = session_file_path(dd);

    match args.command {
        Some(ConfigCommand::Path) => {
            if args.json {
                say(&json!({ "path": session_path.to_string_lossy() }).to_string());
            } else {
                say(&session_path.to_string_lossy());
            }
            0
        }
        None | Some(ConfigCommand::Get { key: None }) => {
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
                && let Ok(val) = client
                    .call("settings.get", json!({}), Duration::from_secs(5))
                    .await
            {
                emit(&val, args.json);
                return 0;
            }
            match read_session_doc(&session_path) {
                Ok(doc) => {
                    let settings = doc.get("settings").cloned().unwrap_or_else(|| json!({}));
                    emit(&json!({ "settings": settings, "offline": true }), args.json);
                    0
                }
                Err(err) => fail(1, &format!("bay config: {err}")).status,
            }
        }
        Some(ConfigCommand::Get { key: Some(key) }) => {
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
                && let Ok(val) = client
                    .call(
                        "settings.get",
                        json!({ "key": key }),
                        Duration::from_secs(5),
                    )
                    .await
            {
                emit(&val, args.json);
                return 0;
            }
            match read_session_doc(&session_path) {
                Ok(doc) => {
                    let value = doc
                        .get("settings")
                        .and_then(|s| s.get(&key))
                        .cloned()
                        .unwrap_or(Value::Null);
                    emit(
                        &json!({ "key": key, "value": value, "offline": true }),
                        args.json,
                    );
                    0
                }
                Err(err) => fail(1, &format!("bay config: {err}")).status,
            }
        }
        Some(ConfigCommand::Set { key, value }) => {
            if PROTECTED_KEYS.contains(&key.as_str()) {
                return fail(
                    1,
                    &format!("bay config: setting '{key}' cannot be changed from the CLI."),
                )
                .status;
            }
            let parsed_val = parse_config_value(&value);
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
            {
                match client
                    .call(
                        "settings.set",
                        json!({ "key": key, "value": parsed_val }),
                        Duration::from_secs(5),
                    )
                    .await
                {
                    Ok(val) => {
                        emit(&val, args.json);
                        return 0;
                    }
                    Err(err) => return fail(err.exit_code(), &format!("bay config: {err}")).status,
                }
            }
            match update_session_doc(&session_path, |doc| {
                let settings = ensure_object(doc, "settings");
                settings.insert(key.clone(), parsed_val.clone());
                Ok(())
            }) {
                Ok(()) => {
                    emit(&json!({ "updated": [key], "offline": true }), args.json);
                    0
                }
                Err(err) => fail(1, &format!("bay config: {err}")).status,
            }
        }
        Some(ConfigCommand::Reset { key }) => {
            if let Some(ref k) = key
                && PROTECTED_KEYS.contains(&k.as_str())
            {
                return fail(
                    1,
                    &format!("bay config: setting '{k}' cannot be reset from the CLI."),
                )
                .status;
            }
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
            {
                let params = match key.as_deref() {
                    Some(k) => json!({ "key": k }),
                    None => json!({}),
                };
                match client
                    .call("settings.reset", params, Duration::from_secs(5))
                    .await
                {
                    Ok(val) => {
                        emit(&val, args.json);
                        return 0;
                    }
                    Err(err) => return fail(err.exit_code(), &format!("bay config: {err}")).status,
                }
            }
            match update_session_doc(&session_path, |doc| {
                let settings = ensure_object(doc, "settings");
                if let Some(ref k) = key {
                    settings.remove(k);
                } else {
                    settings.retain(|k, _| PROTECTED_KEYS.contains(&k.as_str()));
                }
                Ok(())
            }) {
                Ok(()) => {
                    emit(&json!({ "reset": key, "offline": true }), args.json);
                    0
                }
                Err(err) => fail(1, &format!("bay config: {err}")).status,
            }
        }
    }
}

// ============================================================================
// bay theme
// ============================================================================

#[derive(Args)]
pub struct ThemeArgs {
    /// always edit session.json directly without contacting a running Bay
    #[arg(long, global = true)]
    pub offline: bool,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<ThemeCommand>,
}

#[derive(Subcommand)]
pub enum ThemeCommand {
    /// set global appearance ('auto', 'light', or 'dark')
    Appearance { mode: String },
    /// set window material ('solid' or 'glass')
    Material { material: String },
    /// set UI density ('comfortable' or 'compact')
    Density { density: String },
    /// set a space's preset color or custom gradient theme
    Space {
        space_id: String,
        /// preset color: plum, blue, purple, pink, red, orange, yellow, green, neutral
        #[arg(long)]
        color: Option<String>,
        /// custom gradient hex colors (1 to 3, repeatable)
        #[arg(long = "gradient")]
        gradient: Vec<String>,
        /// custom theme tint intensity (0.0 to 1.0)
        #[arg(long)]
        intensity: Option<f64>,
        /// custom theme grain (0.0 to 1.0)
        #[arg(long)]
        grain: Option<f64>,
        /// clear custom gradient back to preset color
        #[arg(long = "clear-gradient")]
        clear_gradient: bool,
        /// whether window tint follows active site theme color
        #[arg(long = "follow-site")]
        follow_site: Option<bool>,
    },
    /// enable/disable Adaptive Dark Mode globally or toggle for a site URL
    AdaptiveDark {
        #[arg(long)]
        enabled: Option<bool>,
        #[arg(long = "toggle-site")]
        toggle_site: Option<String>,
    },
}

/// The window's material as saved, else the default Bay gives it (`Settings::defaults` in bay-state).
fn window_material(settings: &Value) -> Value {
    let default = if cfg!(target_os = "macos") {
        "glass"
    } else {
        "solid"
    };
    settings
        .get("windowMaterial")
        .cloned()
        .unwrap_or_else(|| json!(default))
}

pub async fn run_theme(args: ThemeArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let session_path = session_file_path(dd);

    match args.command {
        None => {
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
                && let Ok(settings) = client
                    .call("settings.get", json!({}), Duration::from_secs(5))
                    .await
                && let Ok(spaces) = client
                    .call("spaces.list", json!({}), Duration::from_secs(5))
                    .await
            {
                let s = settings.get("settings").unwrap_or(&Value::Null);
                let summary = json!({
                    "appearance": s.get("appearance").cloned().unwrap_or(json!("auto")),
                    "windowMaterial": window_material(s),
                    "density": s.get("density").cloned().unwrap_or(json!("comfortable")),
                    "adaptiveDarkMode": s.get("adaptiveDarkMode").cloned().unwrap_or(json!(false)),
                    "spaces": spaces.get("spaces").cloned().unwrap_or(json!([])),
                });
                emit(&summary, args.json);
                return 0;
            }
            match read_session_doc(&session_path) {
                Ok(doc) => {
                    let s = doc.get("settings").unwrap_or(&Value::Null);
                    let summary = json!({
                        "appearance": s.get("appearance").cloned().unwrap_or(json!("auto")),
                        "windowMaterial": window_material(s),
                        "density": s.get("density").cloned().unwrap_or(json!("comfortable")),
                        "adaptiveDarkMode": s.get("adaptiveDarkMode").cloned().unwrap_or(json!(false)),
                        "spaces": doc.get("spaces").cloned().unwrap_or(json!({})),
                        "offline": true,
                    });
                    emit(&summary, args.json);
                    0
                }
                Err(err) => fail(1, &format!("bay theme: {err}")).status,
            }
        }
        Some(ThemeCommand::Appearance { mode }) => {
            if !matches!(mode.as_str(), "auto" | "light" | "dark") {
                return fail(2, "bay theme appearance: mode must be auto, light, or dark").status;
            }
            set_theme_setting(
                dd,
                &session_path,
                args.offline,
                args.json,
                "appearance",
                json!(mode),
            )
            .await
        }
        Some(ThemeCommand::Material { material }) => {
            if !matches!(material.as_str(), "solid" | "glass") {
                return fail(2, "bay theme material: material must be solid or glass").status;
            }
            set_theme_setting(
                dd,
                &session_path,
                args.offline,
                args.json,
                "windowMaterial",
                json!(material),
            )
            .await
        }
        Some(ThemeCommand::Density { density }) => {
            if !matches!(density.as_str(), "comfortable" | "compact") {
                return fail(
                    2,
                    "bay theme density: density must be comfortable or compact",
                )
                .status;
            }
            set_theme_setting(
                dd,
                &session_path,
                args.offline,
                args.json,
                "density",
                json!(density),
            )
            .await
        }
        Some(ThemeCommand::Space {
            space_id,
            color,
            gradient,
            intensity,
            grain,
            clear_gradient,
            follow_site,
        }) => {
            if let Some(ref c) = color
                && !PRESET_COLORS.contains(&c.as_str())
            {
                return fail(
                    2,
                    &format!(
                        "bay theme space: unknown color '{c}' (choose one of: {})",
                        PRESET_COLORS.join(", ")
                    ),
                )
                .status;
            }
            if gradient.len() > 3 {
                return fail(2, "bay theme space: --gradient accepts at most 3 colors").status;
            }
            let mut params = json!({ "spaceId": space_id });
            if let Some(c) = color.clone() {
                params["color"] = json!(c);
            }
            if clear_gradient {
                params["theme"] = Value::Null;
            } else if !gradient.is_empty() {
                params["theme"] = json!({
                    "colors": gradient,
                    "intensity": intensity.unwrap_or(0.5).clamp(0.0, 1.0),
                    "grain": grain.unwrap_or(0.3).clamp(0.0, 1.0),
                });
            }
            if let Some(f) = follow_site {
                params["followSite"] = json!(f);
            }
            if !args.offline
                && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await
            {
                match client
                    .call("spaces.update", params, Duration::from_secs(5))
                    .await
                {
                    Ok(val) => {
                        emit(&val, args.json);
                        return 0;
                    }
                    Err(err) => return fail(err.exit_code(), &format!("bay theme: {err}")).status,
                }
            }
            // Offline fallback editing session.json directly.
            match update_session_doc(&session_path, |doc| {
                if let Some(space) = doc
                    .get_mut("spaces")
                    .and_then(Value::as_object_mut)
                    .and_then(|spaces| spaces.get_mut(&space_id))
                    .and_then(Value::as_object_mut)
                {
                    if let Some(c) = color.clone() {
                        space.insert("color".into(), json!(c));
                    }
                    if clear_gradient {
                        space.insert("theme".into(), Value::Null);
                    } else if !gradient.is_empty() {
                        space.insert(
                            "theme".into(),
                            json!({
                                "colors": gradient,
                                "intensity": intensity.unwrap_or(0.5).clamp(0.0, 1.0),
                                "grain": grain.unwrap_or(0.3).clamp(0.0, 1.0),
                            }),
                        );
                    }
                    if let Some(f) = follow_site {
                        space.insert("followSite".into(), json!(f));
                    }
                } else {
                    return Err(format!("no space '{space_id}' in session.json"));
                }
                Ok(())
            }) {
                Ok(()) => {
                    emit(&json!({ "spaceId": space_id, "offline": true }), args.json);
                    0
                }
                Err(err) => fail(1, &format!("bay theme: {err}")).status,
            }
        }
        Some(ThemeCommand::AdaptiveDark {
            enabled,
            toggle_site,
        }) => {
            if let Some(url) = toggle_site {
                if args.offline {
                    return fail(
                        2,
                        "bay theme adaptive-dark --toggle-site requires a running Bay",
                    )
                    .status;
                }
                match ControlClient::connect(dd, Duration::from_secs(5)).await {
                    Ok(mut client) => match client
                        .call(
                            "adaptiveDark.toggleSite",
                            json!({ "url": url }),
                            Duration::from_secs(5),
                        )
                        .await
                    {
                        Ok(val) => {
                            emit(&val, args.json);
                            0
                        }
                        Err(err) => fail(err.exit_code(), &format!("bay theme: {err}")).status,
                    },
                    Err(err) => fail(err.exit_code(), &format!("bay theme: {err}")).status,
                }
            } else if let Some(on) = enabled {
                set_theme_setting(
                    dd,
                    &session_path,
                    args.offline,
                    args.json,
                    "adaptiveDarkMode",
                    json!(on),
                )
                .await
            } else if args.offline {
                match read_session_doc(&session_path) {
                    Ok(doc) => {
                        let settings = &doc["settings"];
                        emit(
                            &json!({"enabled":settings["adaptiveDarkMode"].as_bool().unwrap_or(false),
                            "sites":settings.get("adaptiveDarkModeSites").cloned().unwrap_or_else(||json!({}))}),
                            args.json,
                        );
                        0
                    }
                    Err(err) => fail(1, &format!("bay theme: {err}")).status,
                }
            } else {
                match ControlClient::connect(dd, Duration::from_secs(2)).await {
                    Ok(mut client) => match client
                        .call("adaptiveDark.status", json!({}), Duration::from_secs(5))
                        .await
                    {
                        Ok(val) => {
                            emit(&val, args.json);
                            0
                        }
                        Err(err) => fail(err.exit_code(), &format!("bay theme: {err}")).status,
                    },
                    Err(err) => fail(err.exit_code(), &format!("bay theme: {err}")).status,
                }
            }
        }
    }
}

async fn set_theme_setting(
    dd: Option<&str>,
    session_path: &Path,
    offline: bool,
    as_json: bool,
    key: &str,
    value: Value,
) -> i32 {
    if !offline && let Ok(mut client) = ControlClient::connect(dd, Duration::from_secs(2)).await {
        match client
            .call(
                "settings.set",
                json!({ "key": key, "value": value }),
                Duration::from_secs(5),
            )
            .await
        {
            Ok(val) => {
                emit(&val, as_json);
                return 0;
            }
            Err(err) => return fail(err.exit_code(), &format!("bay theme: {err}")).status,
        }
    }
    match update_session_doc(session_path, |doc| {
        let settings = ensure_object(doc, "settings");
        settings.insert(key.to_owned(), value.clone());
        Ok(())
    }) {
        Ok(()) => {
            emit(&json!({ "updated": [key], "offline": true }), as_json);
            0
        }
        Err(err) => fail(1, &format!("bay theme: {err}")).status,
    }
}

fn session_file_path(data_dir: Option<&str>) -> PathBuf {
    documents_root(&data_root(data_dir)).join("session.json")
}

fn read_session_doc(path: &Path) -> Result<Value, String> {
    if !path.exists() {
        return Ok(json!({}));
    }
    let text =
        fs::read_to_string(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{} isn't valid JSON: {e}", path.display()))
}

fn update_session_doc(
    path: &Path,
    edit: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<(), String> {
    let parent = path.parent().ok_or("Missing session folder.")?;
    let dir = bay_state::DataDir::new(parent);
    let fresh = !path.try_exists().map_err(|e| e.to_string())?;
    let mut doc = if fresh {
        let b = bay_state::Browser::new(bay_state::store::resolve_typed, || {
            chrono::Utc::now().timestamp_millis() as f64
        });
        serde_json::to_value(b.to_session()).map_err(|e| e.to_string())?
    } else {
        read_session_doc(path)?
    };
    if !doc.is_object() {
        return Err("Invalid session document.".into());
    }
    edit(&mut doc)?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    if fresh {
        serde_json::from_value::<bay_state::Session>(doc)
            .map_err(|e| e.to_string())?
            .save(&dir)
    } else {
        // Preserve fields from other desktop versions exactly as supplied.
        dir.write(bay_state::session::SESSION, &doc.to_string())
    }
    .map_err(|e| e.to_string())
}

fn ensure_object<'a>(doc: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !doc.is_object() {
        *doc = json!({});
    }
    let obj = doc.as_object_mut().expect("object");
    if !obj.get(key).is_some_and(Value::is_object) {
        obj.insert(key.to_owned(), Value::Object(Map::new()));
    }
    obj.get_mut(key)
        .and_then(Value::as_object_mut)
        .expect("object")
}

fn parse_config_value(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.to_owned()))
}

fn emit(value: &Value, as_json: bool) {
    if as_json {
        let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into());
        say(&text);
    } else {
        say(&format_outline(value, 0));
    }
}
