//! Ergonomic desktop-control CLI subcommands over Bay's native control socket:
//! `bay tabs`, `bay groups`, `bay spaces`, `bay windows`, `bay apply`, `bay commands`, `bay run`,
//! `bay history`, `bay bookmarks`, and `bay downloads`.

use std::io::Read;
use std::time::Duration;

use clap::{Args, Subcommand};
use serde_json::{Map, Value, json};

use crate::call_cli::format_outline;
use crate::control_client::{ControlClient, DEFAULT_TIMEOUT_SECS, sanitize_terminal_text};
use crate::output::{fail, say};

fn default_timeout() -> Duration {
    Duration::from_secs_f64(DEFAULT_TIMEOUT_SECS)
}

async fn invoke(
    cmd_label: &str,
    data_dir: Option<&str>,
    method: &str,
    params: Value,
) -> Result<Value, i32> {
    let timeout = default_timeout();
    let mut client = ControlClient::connect(data_dir, timeout)
        .await
        .map_err(|err| fail(err.exit_code(), &format!("bay {cmd_label}: {err}")).status)?;
    client
        .call(method, params, timeout)
        .await
        .map_err(|err| fail(err.exit_code(), &format!("bay {cmd_label}: {err}")).status)
}

fn print_json(value: &Value) {
    let text = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into());
    say(&text);
}

// ============================================================================
// bay tabs
// ============================================================================

#[derive(Args)]
pub struct TabsArgs {
    /// filter by window ID (when listing)
    #[arg(long)]
    pub window: Option<String>,
    /// filter by space ID (when listing)
    #[arg(long)]
    pub space: Option<String>,
    /// only show pinned tabs/favorites (when listing)
    #[arg(long)]
    pub pinned: bool,
    /// include process memory and CPU usage (when listing)
    #[arg(long)]
    pub usage: bool,
    /// print JSON
    #[arg(long, global = true)]
    pub json: bool,
    /// Bay's data folder
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<TabsCommand>,
}

#[derive(Subcommand)]
pub enum TabsCommand {
    /// open a new tab
    Open {
        url: Option<String>,
        #[arg(long)]
        window: Option<String>,
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        background: bool,
        #[arg(long)]
        pinned: bool,
        #[arg(long)]
        index: Option<usize>,
    },
    /// close one or more tabs
    Close {
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// activate a tab
    Activate {
        tab_id: String,
        #[arg(long)]
        window: Option<String>,
    },
    /// navigate a tab to a URL or search query
    Navigate { tab_id: String, url: String },
    /// reload a tab
    Reload {
        tab_id: String,
        #[arg(long)]
        ignore_cache: bool,
    },
    /// navigate a tab backward
    Back { tab_id: String },
    /// navigate a tab forward
    Forward { tab_id: String },
    /// duplicate a tab
    Duplicate { tab_id: String },
    /// move a tab to a new index without reloading
    Move { tab_id: String, index: usize },
    /// move a tab to another space
    MoveToSpace {
        tab_id: String,
        space_id: String,
        #[arg(long)]
        window: Option<String>,
    },
    /// move tabs to another window (or a new window if --window is omitted)
    MoveToWindow {
        #[arg(required = true)]
        tab_ids: Vec<String>,
        #[arg(long)]
        window: Option<String>,
    },
    /// pin tabs as favorites
    Pin {
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// unpin favorite tabs
    Unpin {
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// pin tabs as pinned rows (optionally inside a folder)
    PinRow {
        #[arg(required = true)]
        tab_ids: Vec<String>,
        #[arg(long)]
        folder: Option<String>,
    },
    /// unpin pinned rows
    UnpinRow {
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// mute a tab
    Mute { tab_id: String },
    /// unmute a tab
    Unmute { tab_id: String },
    /// put a tab to sleep / discard its view
    Sleep { tab_id: String },
    /// wake an unloaded tab
    Wake { tab_id: String },
    /// set a tab's custom title (or --clear to reset)
    Rename {
        tab_id: String,
        title: Option<String>,
        #[arg(long)]
        clear: bool,
    },
    /// automatically group loose tabs in the active space
    Tidy {
        #[arg(long)]
        window: Option<String>,
    },
    /// put away inactive unpinned tabs
    CleanUp {
        #[arg(long)]
        window: Option<String>,
        #[arg(long)]
        space: Option<String>,
    },
    /// undo the most recent sidebar edit
    UndoSidebar {
        #[arg(long)]
        window: Option<String>,
    },
}

pub async fn run_tabs(args: TabsArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let (method, params) = match args.command {
        None => {
            let mut p = Map::new();
            if let Some(w) = args.window {
                p.insert("windowId".into(), json!(w));
            }
            if let Some(s) = args.space {
                p.insert("spaceId".into(), json!(s));
            }
            if args.pinned {
                p.insert("pinned".into(), json!(true));
            }
            if args.usage {
                p.insert("usage".into(), json!(true));
            }
            let res = match invoke("tabs", dd, "tabs.list", Value::Object(p)).await {
                Ok(v) => v,
                Err(code) => return code,
            };
            if args.json {
                print_json(&res);
            } else {
                format_tabs_table(&res);
            }
            return 0;
        }
        Some(TabsCommand::Open {
            url,
            window,
            space,
            background,
            pinned,
            index,
        }) => {
            let mut p = Map::new();
            if let Some(u) = url {
                p.insert("url".into(), json!(u));
            }
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            if let Some(s) = space {
                p.insert("spaceId".into(), json!(s));
            }
            if background {
                p.insert("background".into(), json!(true));
            }
            if pinned {
                p.insert("pinned".into(), json!(true));
            }
            if let Some(i) = index {
                p.insert("index".into(), json!(i));
            }
            ("tabs.open", Value::Object(p))
        }
        Some(TabsCommand::Close { tab_ids }) => ("tabs.close", json!({ "tabIds": tab_ids })),
        Some(TabsCommand::Activate { tab_id, window }) => {
            let mut p = json!({ "tabId": tab_id });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("tabs.activate", p)
        }
        Some(TabsCommand::Navigate { tab_id, url }) => {
            ("tabs.navigate", json!({ "tabId": tab_id, "url": url }))
        }
        Some(TabsCommand::Reload {
            tab_id,
            ignore_cache,
        }) => (
            "tabs.reload",
            json!({ "tabId": tab_id, "ignoreCache": ignore_cache }),
        ),
        Some(TabsCommand::Back { tab_id }) => ("tabs.back", json!({ "tabId": tab_id })),
        Some(TabsCommand::Forward { tab_id }) => ("tabs.forward", json!({ "tabId": tab_id })),
        Some(TabsCommand::Duplicate { tab_id }) => ("tabs.duplicate", json!({ "tabId": tab_id })),
        Some(TabsCommand::Move { tab_id, index }) => {
            ("tabs.move", json!({ "tabId": tab_id, "index": index }))
        }
        Some(TabsCommand::MoveToSpace {
            tab_id,
            space_id,
            window,
        }) => {
            let mut p = json!({ "tabId": tab_id, "spaceId": space_id });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("tabs.moveToSpace", p)
        }
        Some(TabsCommand::MoveToWindow { tab_ids, window }) => {
            let mut p = json!({ "tabIds": tab_ids });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("tabs.moveToWindow", p)
        }
        Some(TabsCommand::Pin { tab_ids }) => {
            ("tabs.pin", json!({ "tabIds": tab_ids, "pinned": true }))
        }
        Some(TabsCommand::Unpin { tab_ids }) => {
            ("tabs.pin", json!({ "tabIds": tab_ids, "pinned": false }))
        }
        Some(TabsCommand::PinRow { tab_ids, folder }) => {
            let mut p = json!({ "tabIds": tab_ids, "pinned": true });
            if let Some(f) = folder {
                p["folderId"] = json!(f);
            }
            ("tabs.pinRow", p)
        }
        Some(TabsCommand::UnpinRow { tab_ids }) => {
            ("tabs.pinRow", json!({ "tabIds": tab_ids, "pinned": false }))
        }
        Some(TabsCommand::Mute { tab_id }) => {
            ("tabs.mute", json!({ "tabId": tab_id, "muted": true }))
        }
        Some(TabsCommand::Unmute { tab_id }) => {
            ("tabs.mute", json!({ "tabId": tab_id, "muted": false }))
        }
        Some(TabsCommand::Sleep { tab_id }) => ("tabs.sleep", json!({ "tabId": tab_id })),
        Some(TabsCommand::Wake { tab_id }) => ("tabs.wake", json!({ "tabId": tab_id })),
        Some(TabsCommand::Rename {
            tab_id,
            title,
            clear,
        }) => {
            let val = if clear {
                Value::Null
            } else {
                match title {
                    Some(t) => json!(t),
                    None => {
                        return fail(2, "bay tabs rename: pass a TITLE or --clear").status;
                    }
                }
            };
            (
                "tabs.update",
                json!({ "tabId": tab_id, "customTitle": val }),
            )
        }
        Some(TabsCommand::Tidy { window }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            ("workspace.tidy", Value::Object(p))
        }
        Some(TabsCommand::CleanUp { window, space }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            if let Some(s) = space {
                p.insert("spaceId".into(), json!(s));
            }
            ("workspace.cleanUp", Value::Object(p))
        }
        Some(TabsCommand::UndoSidebar { window }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            ("workspace.undoSidebar", Value::Object(p))
        }
    };

    match invoke("tabs", dd, method, params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

fn format_tabs_table(res: &Value) {
    if let Some(tabs) = res.get("tabs").and_then(Value::as_array) {
        if tabs.is_empty() {
            say("(no tabs)");
        } else {
            for tab in tabs {
                let id = tab.get("id").and_then(Value::as_str).unwrap_or("");
                let active = if tab.get("active").and_then(Value::as_bool) == Some(true) {
                    "*"
                } else {
                    " "
                };
                let pin = if tab.get("pinned").and_then(Value::as_bool) == Some(true) {
                    "[fav]"
                } else if tab.get("pinnedRow").and_then(Value::as_bool) == Some(true) {
                    "[pin]"
                } else {
                    "     "
                };
                let space = tab.get("spaceId").and_then(Value::as_str).unwrap_or("");
                let label = tab
                    .get("label")
                    .or_else(|| tab.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let url = tab.get("url").and_then(Value::as_str).unwrap_or("");
                say(&format!(
                    "{active} {id:<18} {pin} {space:<10} {}  {}",
                    sanitize_terminal_text(label),
                    sanitize_terminal_text(url)
                ));
            }
        }
    }
    if let Some(usage) = res.get("usage") {
        let total = usage.get("totalMb").and_then(Value::as_f64).unwrap_or(0.0);
        let cpu = usage.get("cpuPct").and_then(Value::as_f64).unwrap_or(0.0);
        let renderers = usage.get("renderers").and_then(Value::as_u64).unwrap_or(0);
        say(&format!(
            "usage: {total:.1} MB total ({renderers} renderers, {cpu:.1}% CPU)"
        ));
    }
}

// ============================================================================
// bay groups
// ============================================================================

#[derive(Args)]
pub struct GroupsArgs {
    /// filter by space ID (when listing)
    #[arg(long)]
    pub space: Option<String>,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<GroupsCommand>,
}

#[derive(Subcommand)]
pub enum GroupsCommand {
    /// create a group from existing tabs
    Create {
        #[arg(required = true)]
        tab_ids: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long)]
        pinned: bool,
    },
    /// rename or update a group
    Update {
        group_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        collapsed: Option<bool>,
        #[arg(long)]
        pinned: Option<bool>,
    },
    /// add tabs to an existing group
    Add {
        group_id: String,
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// remove tabs from their groups
    Remove {
        #[arg(required = true)]
        tab_ids: Vec<String>,
    },
    /// ungroup tabs without closing them
    Ungroup { group_id: String },
    /// close a group and all its tabs
    Close { group_id: String },
}

pub async fn run_groups(args: GroupsArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let (method, params) = match args.command {
        None => {
            let mut p = Map::new();
            if let Some(s) = args.space {
                p.insert("spaceId".into(), json!(s));
            }
            ("groups.list", Value::Object(p))
        }
        Some(GroupsCommand::Create {
            tab_ids,
            name,
            color,
            icon,
            pinned,
        }) => {
            let mut p = json!({ "tabIds": tab_ids });
            if let Some(n) = name {
                p["name"] = json!(n);
            }
            if let Some(c) = color {
                p["color"] = json!(c);
            }
            if let Some(i) = icon {
                p["icon"] = json!(i);
            }
            if pinned {
                p["pinned"] = json!(true);
            }
            ("groups.create", p)
        }
        Some(GroupsCommand::Update {
            group_id,
            name,
            color,
            collapsed,
            pinned,
        }) => {
            let mut p = json!({ "groupId": group_id });
            if let Some(n) = name {
                p["name"] = json!(n);
            }
            if let Some(c) = color {
                p["color"] = json!(c);
            }
            if let Some(c) = collapsed {
                p["collapsed"] = json!(c);
            }
            if let Some(pin) = pinned {
                p["pinned"] = json!(pin);
            }
            ("groups.update", p)
        }
        Some(GroupsCommand::Add { group_id, tab_ids }) => (
            "groups.addTabs",
            json!({ "groupId": group_id, "tabIds": tab_ids }),
        ),
        Some(GroupsCommand::Remove { tab_ids }) => {
            ("groups.removeTabs", json!({ "tabIds": tab_ids }))
        }
        Some(GroupsCommand::Ungroup { group_id }) => {
            ("groups.ungroup", json!({ "groupId": group_id }))
        }
        Some(GroupsCommand::Close { group_id }) => ("groups.close", json!({ "groupId": group_id })),
    };
    match invoke("groups", dd, method, params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

// ============================================================================
// bay spaces
// ============================================================================

#[derive(Args)]
pub struct SpacesArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<SpacesCommand>,
}

#[derive(Subcommand)]
pub enum SpacesCommand {
    /// create a new space
    Create {
        name: String,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        icon: Option<String>,
        #[arg(long = "share-with")]
        share_with: Option<String>,
    },
    /// update a space's name, color, or icon
    Update {
        space_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        icon: Option<String>,
    },
    /// switch a window to a space
    Switch {
        space_id: String,
        #[arg(long)]
        window: Option<String>,
    },
    /// reorder spaces
    Reorder {
        #[arg(required = true)]
        space_ids: Vec<String>,
    },
    /// set the default space
    SetDefault { space_id: String },
    /// ask Bay to confirm deleting a space
    Delete { space_id: String },
}

pub async fn run_spaces(args: SpacesArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let (method, params) = match args.command {
        None => ("spaces.list", json!({})),
        Some(SpacesCommand::Create {
            name,
            color,
            icon,
            share_with,
        }) => {
            let mut p = json!({ "name": name });
            if let Some(c) = color {
                p["color"] = json!(c);
            }
            if let Some(i) = icon {
                p["icon"] = json!(i);
            }
            if let Some(s) = share_with {
                p["shareWith"] = json!(s);
            }
            ("spaces.create", p)
        }
        Some(SpacesCommand::Update {
            space_id,
            name,
            color,
            icon,
        }) => {
            let mut p = json!({ "spaceId": space_id });
            if let Some(n) = name {
                p["name"] = json!(n);
            }
            if let Some(c) = color {
                p["color"] = json!(c);
            }
            if let Some(i) = icon {
                p["icon"] = json!(i);
            }
            ("spaces.update", p)
        }
        Some(SpacesCommand::Switch { space_id, window }) => {
            let mut p = json!({ "spaceId": space_id });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("spaces.switch", p)
        }
        Some(SpacesCommand::Reorder { space_ids }) => {
            ("spaces.reorder", json!({ "spaceIds": space_ids }))
        }
        Some(SpacesCommand::SetDefault { space_id }) => {
            ("spaces.setDefault", json!({ "spaceId": space_id }))
        }
        Some(SpacesCommand::Delete { space_id }) => {
            ("spaces.delete", json!({ "spaceId": space_id }))
        }
    };
    match invoke("spaces", dd, method, params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

// ============================================================================
// bay windows
// ============================================================================

#[derive(Args)]
pub struct WindowsArgs {
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<WindowsCommand>,
}

#[derive(Subcommand)]
pub enum WindowsCommand {
    /// open a new window (or Little Bay with --small)
    Create {
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        space: Option<String>,
        #[arg(long)]
        small: bool,
        #[arg(long)]
        background: bool,
    },
    /// close a window
    Close { window_id: String },
    /// focus a window
    Focus { window_id: String },
    /// move and resize a window
    SetFrame {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        #[arg(long)]
        window: Option<String>,
    },
    /// set tab layout ('sidebar' or 'top')
    SetLayout {
        layout: String,
        #[arg(long)]
        window: Option<String>,
    },
    /// toggle sidebar visibility
    ToggleSidebar {
        #[arg(long)]
        window: Option<String>,
    },
    /// merge all non-private main windows into one
    MergeAll {
        #[arg(long)]
        window: Option<String>,
    },
}

pub async fn run_windows(args: WindowsArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let (method, params) = match args.command {
        None => ("windows.list", json!({})),
        Some(WindowsCommand::Create {
            url,
            space,
            small,
            background,
        }) => {
            let mut p = json!({ "small": small, "background": background });
            if let Some(u) = url {
                p["url"] = json!(u);
            }
            if let Some(s) = space {
                p["spaceId"] = json!(s);
            }
            ("windows.create", p)
        }
        Some(WindowsCommand::Close { window_id }) => {
            ("windows.close", json!({ "windowId": window_id }))
        }
        Some(WindowsCommand::Focus { window_id }) => {
            ("windows.focus", json!({ "windowId": window_id }))
        }
        Some(WindowsCommand::SetFrame {
            x,
            y,
            width,
            height,
            window,
        }) => {
            let mut p = json!({ "frame": [x, y, width, height] });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("windows.setFrame", p)
        }
        Some(WindowsCommand::SetLayout { layout, window }) => {
            let mut p = json!({ "layout": layout });
            if let Some(w) = window {
                p["windowId"] = json!(w);
            }
            ("windows.setLayout", p)
        }
        Some(WindowsCommand::ToggleSidebar { window }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            ("windows.toggleSidebar", Value::Object(p))
        }
        Some(WindowsCommand::MergeAll { window }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            ("windows.mergeAll", Value::Object(p))
        }
    };
    match invoke("windows", dd, method, params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

// ============================================================================
// bay apply
// ============================================================================

#[derive(Args)]
pub struct ApplyArgs {
    /// JSON operations array (or {"ops":[...]}) or '-' to read from stdin
    pub spec: Option<String>,
    /// read operations JSON from FILE
    #[arg(short = 'f', long = "file")]
    pub file: Option<String>,
    /// validate operations without committing mutations
    #[arg(long = "dry-run")]
    pub dry_run: bool,
    #[arg(long)]
    pub json: bool,
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

fn apply_params(parsed: Value, flag: bool) -> Result<(Value, bool), String> {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct ApplyRequest {
        ops: Vec<Value>,
        #[serde(default)]
        dry_run: bool,
    }

    let request = match parsed {
        Value::Array(ops) => ApplyRequest {
            ops,
            dry_run: false,
        },
        object @ Value::Object(_) => {
            serde_json::from_value(object).map_err(|err| err.to_string())?
        }
        _ => return Err("expected an array of operations or an object containing ops".to_owned()),
    };
    let dry_run = flag || request.dry_run;
    Ok((json!({"ops": request.ops, "dryRun": dry_run}), dry_run))
}

pub async fn run_apply(args: ApplyArgs) -> i32 {
    let raw = if let Some(path) = args.file.as_deref() {
        match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) => return fail(2, &format!("bay apply: couldn't read {path}: {err}")).status,
        }
    } else if matches!(args.spec.as_deref(), None | Some("-")) {
        let mut buf = String::new();
        if let Err(err) = std::io::stdin().read_to_string(&mut buf) {
            return fail(2, &format!("bay apply: couldn't read stdin: {err}")).status;
        }
        buf
    } else {
        args.spec.unwrap_or_default()
    };

    let parsed: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => return fail(2, &format!("bay apply: invalid JSON: {err}")).status,
    };
    let (params, dry_run) = match apply_params(parsed, args.dry_run) {
        Ok(request) => request,
        Err(message) => return fail(2, &format!("bay apply: {message}")).status,
    };
    match invoke("apply", args.data_dir.as_deref(), "apply", params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                let count = val.get("applied").and_then(Value::as_u64).unwrap_or(0);
                if dry_run {
                    say(&format!("✓ validated {count} operation(s) (dry-run)"));
                } else {
                    say(&format!("✓ applied {count} operation(s)"));
                }
            }
            0
        }
        Err(code) => code,
    }
}

// ============================================================================
// bay commands & bay run
// ============================================================================

#[derive(Args)]
pub struct CommandsArgs {
    #[arg(long)]
    pub json: bool,
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

#[derive(Args)]
pub struct RunArgs {
    /// safe command ID (see `bay commands`)
    pub command: String,
    /// optional command argument (e.g. space ID, index, pane name)
    pub arg: Option<String>,
    /// target window ID (without stealing OS focus)
    #[arg(long)]
    pub window: Option<String>,
    /// target tab ID
    #[arg(long)]
    pub tab: Option<String>,
    #[arg(long)]
    pub json: bool,
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

pub async fn run_commands(args: CommandsArgs) -> i32 {
    match invoke(
        "commands",
        args.data_dir.as_deref(),
        "commands.list",
        json!({}),
    )
    .await
    {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else if let Some(list) = val.get("commands").and_then(Value::as_array) {
                for item in list {
                    let name = item.get("name").and_then(Value::as_str).unwrap_or("");
                    let arg = if item.get("acceptsArg").and_then(Value::as_bool) == Some(true) {
                        "[arg]"
                    } else {
                        "     "
                    };
                    let desc = item
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    say(&format!(
                        "{name:<28} {arg}  {}",
                        sanitize_terminal_text(desc)
                    ));
                }
            }
            0
        }
        Err(code) => code,
    }
}

pub async fn run_app_command(args: RunArgs) -> i32 {
    let mut p = json!({ "command": args.command });
    if let Some(a) = args.arg {
        p["arg"] = json!(a);
    }
    if let Some(w) = args.window {
        p["windowId"] = json!(w);
    }
    if let Some(t) = args.tab {
        p["tabId"] = json!(t);
    }
    match invoke("run", args.data_dir.as_deref(), "commands.run", p).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format!("✓ {}", args.command));
            }
            0
        }
        Err(code) => code,
    }
}

// ============================================================================
// bay history, bay bookmarks, bay downloads
// ============================================================================

#[derive(Args)]
pub struct HistoryArgs {
    /// search text
    #[arg(long, global = true)]
    pub query: Option<String>,
    /// look back this many days
    #[arg(long, global = true)]
    pub days: Option<f64>,
    /// max rows to return
    #[arg(long)]
    pub limit: Option<usize>,
    /// roll up counts per domain
    #[arg(long)]
    pub domains: bool,
    /// restrict to one space ID
    #[arg(long, global = true)]
    pub space: Option<String>,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<HistoryCommand>,
}

#[derive(Subcommand)]
pub enum HistoryCommand {
    /// delete specific URLs from a space's history
    Remove {
        #[arg(required = true)]
        urls: Vec<String>,
    },
    /// clear history for a space
    Clear {
        #[arg(long = "since-ms")]
        since_ms: Option<f64>,
    },
}

fn history_request(args: HistoryArgs) -> Result<(&'static str, Value), &'static str> {
    if args.command.is_some()
        && (args.days.is_some() || args.query.is_some() || args.domains || args.limit.is_some())
    {
        return Err("bay history: search filters cannot be used with clear or remove");
    }
    let (method, params) = match args.command {
        None => {
            let mut p = json!({ "limit": args.limit.unwrap_or(50), "domains": args.domains });
            if let Some(q) = args.query {
                p["query"] = json!(q);
            }
            if let Some(d) = args.days {
                p["days"] = json!(d);
            }
            if let Some(s) = args.space {
                p["spaceId"] = json!(s);
            }
            ("history.search", p)
        }
        Some(HistoryCommand::Remove { urls }) => {
            let mut p = json!({ "urls": urls });
            if let Some(s) = args.space {
                p["spaceId"] = json!(s);
            }
            ("history.remove", p)
        }
        Some(HistoryCommand::Clear { since_ms }) => {
            let mut p = Map::new();
            if let Some(s) = args.space {
                p.insert("spaceId".into(), json!(s));
            }
            if let Some(ms) = since_ms {
                p.insert("sinceMs".into(), json!(ms));
            }
            ("history.clear", Value::Object(p))
        }
    };
    Ok((method, params))
}

pub async fn run_history(args: HistoryArgs) -> i32 {
    let dd = args.data_dir.clone();
    let json = args.json;
    let (method, params) = match history_request(args) {
        Ok(request) => request,
        Err(message) => return fail(2, message).status,
    };
    match invoke("history", dd.as_deref(), method, params).await {
        Ok(val) => {
            if json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

#[derive(Args)]
pub struct BookmarksArgs {
    #[arg(long, global = true)]
    pub space: Option<String>,
    #[arg(long, global = true)]
    pub query: Option<String>,
    #[arg(long)]
    pub limit: Option<usize>,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<BookmarksCommand>,
}

#[derive(Subcommand)]
pub enum BookmarksCommand {
    /// add a bookmark
    Add {
        url: String,
        title: String,
        #[arg(long)]
        parent: Option<String>,
    },
    /// create a bookmark folder
    AddFolder {
        title: String,
        #[arg(long)]
        parent: Option<String>,
    },
    /// update a bookmark's title or URL
    Update {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        url: Option<String>,
    },
    /// move a bookmark into another folder
    Move {
        id: String,
        parent_id: String,
        #[arg(long)]
        index: Option<usize>,
    },
    /// remove a bookmark or folder
    Remove { id: String },
}

fn bookmarks_request(args: BookmarksArgs) -> Result<(&'static str, Value), &'static str> {
    if args.command.is_some() && (args.query.is_some() || args.limit.is_some()) {
        return Err("bay bookmarks: filters only apply when listing bookmarks");
    }
    if args.space.is_some()
        && matches!(
            args.command,
            Some(
                BookmarksCommand::Move { .. }
                    | BookmarksCommand::Update { .. }
                    | BookmarksCommand::Remove { .. }
            )
        )
    {
        return Err("bay bookmarks: --space only applies to listing or adding bookmarks");
    }
    let (method, params) = match args.command {
        None => {
            let mut p = Map::new();
            if let Some(s) = args.space {
                p.insert("spaceId".into(), json!(s));
            }
            if let Some(q) = args.query {
                p.insert("query".into(), json!(q));
            }
            if let Some(l) = args.limit {
                p.insert("limit".into(), json!(l));
            }
            ("bookmarks.list", Value::Object(p))
        }
        Some(BookmarksCommand::Add { url, title, parent }) => {
            let mut p = json!({ "url": url, "title": title });
            if let Some(s) = args.space {
                p["spaceId"] = json!(s);
            }
            if let Some(par) = parent {
                p["parentId"] = json!(par);
            }
            ("bookmarks.add", p)
        }
        Some(BookmarksCommand::AddFolder { title, parent }) => {
            let mut p = json!({ "title": title });
            if let Some(s) = args.space {
                p["spaceId"] = json!(s);
            }
            if let Some(par) = parent {
                p["parentId"] = json!(par);
            }
            ("bookmarks.addFolder", p)
        }
        Some(BookmarksCommand::Update { id, title, url }) => {
            let mut p = json!({ "id": id });
            if let Some(t) = title {
                p["title"] = json!(t);
            }
            if let Some(u) = url {
                p["url"] = json!(u);
            }
            ("bookmarks.update", p)
        }
        Some(BookmarksCommand::Move {
            id,
            parent_id,
            index,
        }) => {
            let mut p = json!({ "id": id, "parentId": parent_id });
            if let Some(i) = index {
                p["index"] = json!(i);
            }
            ("bookmarks.move", p)
        }
        Some(BookmarksCommand::Remove { id }) => ("bookmarks.remove", json!({ "id": id })),
    };
    Ok((method, params))
}

pub async fn run_bookmarks(args: BookmarksArgs) -> i32 {
    let dd = args.data_dir.clone();
    let json = args.json;
    let (method, params) = match bookmarks_request(args) {
        Ok(request) => request,
        Err(message) => return fail(2, message).status,
    };
    match invoke("bookmarks", dd.as_deref(), method, params).await {
        Ok(val) => {
            if json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

#[derive(Args)]
pub struct DownloadsArgs {
    #[arg(long)]
    pub state: Option<String>,
    #[arg(long)]
    pub limit: Option<usize>,
    #[arg(long, global = true)]
    pub json: bool,
    #[arg(long = "data-dir", global = true)]
    pub data_dir: Option<String>,
    #[command(subcommand)]
    pub command: Option<DownloadsCommand>,
}

#[derive(Subcommand)]
pub enum DownloadsCommand {
    /// pause an active download
    Pause { id: String },
    /// resume a paused download
    Resume { id: String },
    /// cancel a download
    Cancel { id: String },
    /// clear completed downloads
    Clear {
        #[arg(long)]
        window: Option<String>,
    },
    /// reveal a downloaded file in the OS file manager
    Reveal { id: String },
}

pub async fn run_downloads(args: DownloadsArgs) -> i32 {
    let dd = args.data_dir.as_deref();
    let (method, params) = match args.command {
        None => {
            let mut p = Map::new();
            if let Some(st) = args.state {
                p.insert("state".into(), json!(st));
            }
            if let Some(l) = args.limit {
                p.insert("limit".into(), json!(l));
            }
            ("downloads.list", Value::Object(p))
        }
        Some(DownloadsCommand::Pause { id }) => ("downloads.pause", json!({ "id": id })),
        Some(DownloadsCommand::Resume { id }) => ("downloads.resume", json!({ "id": id })),
        Some(DownloadsCommand::Cancel { id }) => ("downloads.cancel", json!({ "id": id })),
        Some(DownloadsCommand::Clear { window }) => {
            let mut p = Map::new();
            if let Some(w) = window {
                p.insert("windowId".into(), json!(w));
            }
            ("downloads.clear", Value::Object(p))
        }
        Some(DownloadsCommand::Reveal { id }) => ("downloads.reveal", json!({ "id": id })),
    };
    match invoke("downloads", dd, method, params).await {
        Ok(val) => {
            if args.json {
                print_json(&val);
            } else {
                say(&format_outline(&val, 0));
            }
            0
        }
        Err(code) => code,
    }
}

#[test]
fn apply_preview_wins_from_either_source_and_rejects_malformed_flags() {
    for flag in [true, false] {
        for (input, expected) in [
            (json!([]), flag),
            (json!({"ops":[]}), flag),
            (json!({"ops":[],"dryRun":false}), flag),
            (json!({"ops":[],"dryRun":true}), true),
        ] {
            let (params, preview) = apply_params(input, flag).unwrap();
            assert_eq!(preview, expected);
            assert_eq!(params, json!({"ops":[],"dryRun":expected}));
        }
        for invalid in [json!("true"), Value::Null, json!(1)] {
            assert!(apply_params(json!({"ops":[],"dryRun":invalid}), flag).is_err());
        }
    }
}

#[test]
fn apply_object_matches_runtime_wire_format() {
    use bay_runtime::control::apply::ApplyRequest;

    for input in [
        json!({"ops":[{"op":"tabs.open","url":"https://example.org"}]}),
        json!({"ops":[],"dryRun":true}),
        json!({"ops":[],"dryRun":false}),
        json!({"ops":[],"dryRun":null}),
        json!({"ops":[],"dryRun":"true"}),
        json!({"ops":[],"dryRun":1}),
        json!({"ops":[],"dry_run":true}),
        json!({"ops":null}),
        json!({}),
    ] {
        let runtime = ApplyRequest::decode(&input).ok().map(|request| {
            (
                json!({"ops":request.ops,"dryRun":request.dry_run}),
                request.dry_run,
            )
        });
        assert_eq!(apply_params(input.clone(), false).ok(), runtime, "{input}");
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    use bay_runtime::control::history_clear::ClearHistory;
    use bay_state::{
        Browser,
        store::{HistoryRow, resolve_typed},
    };
    use clap::Parser;
    #[derive(Parser)]
    struct History {
        #[command(flatten)]
        args: HistoryArgs,
    }
    #[derive(Parser)]
    struct Bookmarks {
        #[command(flatten)]
        args: BookmarksArgs,
    }

    #[test]
    fn named_clear_only_clears_the_requested_profile() {
        let mut browser = Browser::new(resolve_typed, || 1.0);
        let default = browser.settings.default_space_id().to_owned();
        let work = browser.create_space("work", None, None, None, None);
        for space in [&default, &work] {
            browser.import_history(
                space,
                &[HistoryRow {
                    url: "https://example.org/".into(),
                    title: String::new(),
                    visits: 1.,
                    last_visit: 1.,
                }],
            );
        }
        let args = History::parse_from(["history", "--space", &work, "clear"]).args;
        let (method, params) = history_request(args).unwrap();
        assert_eq!(method, "history.clear");
        let request = ClearHistory::parse(&browser, &params).unwrap();
        request.start(|profile, _, _| assert_eq!(profile, browser.engine_profile(&work)));
        request.finish(&mut browser, Some(true)).unwrap();
        assert!(browser.history_of(&work).is_empty());
        assert_eq!(browser.history_of(&default).len(), 1);
    }
    #[test]
    fn mutations_keep_space_and_reject_unused_filters() {
        for args in [
            "history --space work remove url",
            "history clear --space work",
        ] {
            assert_eq!(
                history_request(History::parse_from(args.split_whitespace()).args)
                    .unwrap()
                    .1["spaceId"],
                "work"
            );
        }
        for args in [
            "history --days 1 clear",
            "history remove url --query foo",
            "history --limit 1 clear",
        ] {
            assert!(history_request(History::parse_from(args.split_whitespace()).args).is_err());
        }
        for args in [
            "bookmarks --space work add url title",
            "bookmarks add-folder title --space work",
        ] {
            assert_eq!(
                bookmarks_request(Bookmarks::parse_from(args.split_whitespace()).args)
                    .unwrap()
                    .1["spaceId"],
                "work"
            );
        }
        for args in [
            "bookmarks --query foo add url title",
            "bookmarks remove id --space work",
        ] {
            assert!(
                bookmarks_request(Bookmarks::parse_from(args.split_whitespace()).args).is_err()
            );
        }
    }
}
