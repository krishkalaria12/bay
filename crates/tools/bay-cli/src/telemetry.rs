//! Read the desktop's consent but never write its state or queue. Capture
//! categories from the parsed command, never from argv or command output.
mod spool;

use super::{Command, McpCommand, ScriptsCommand};
use bay_cli::{
    browsing::documents_root,
    endpoint::{data_root, explicit_data_root},
    version::VERSION,
};
use bay_telemetry::{Client, MAX_DOC, STATE_DOC, ids, keys, local};
use serde_json::json;
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use url::Url;

fn now() -> f64 {
    chrono::Utc::now().timestamp_millis() as f64
}

pub fn read(dir: &Path) -> Option<Client> {
    let path = dir.join(STATE_DOC);
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut state = String::new();
    file.take(MAX_DOC as u64 + 1)
        .read_to_string(&mut state)
        .ok()?;
    if state.len() > MAX_DOC {
        return None;
    }
    let mut client = Client::read(Some(&state), None);
    client.expire_watch(now(), 0.);
    if !client.saved.sharing {
        let _ = bay_telemetry::cli::clear(dir);
    }
    Some(client)
}

pub fn endpoint(isolated: bool) -> Option<Url> {
    let value = bay_telemetry::collector(
        cfg!(debug_assertions),
        isolated,
        std::env::var("BAY_TEST_TELEMETRY_ENDPOINT").ok().as_deref(),
    )?;
    Url::parse(&value).ok()
}

fn category(command: &Command) -> (&'static str, Option<&str>) {
    match command {
        #[cfg(target_os = "macos")]
        Command::Pair { data_dir, .. } => ("call", data_dir.as_deref()),
        Command::Exec(args) => ("exec", args.data_dir.as_deref()),
        Command::Plugins { .. } => ("plugins", None),
        Command::Feedback(_) => ("feedback", None),
        Command::Skills(_) => ("skills", None),
        Command::Scripts(args) => (
            "scripts",
            match &args.command {
                ScriptsCommand::New { .. } => None,
                ScriptsCommand::List { data_dir, .. }
                | ScriptsCommand::Test { data_dir, .. }
                | ScriptsCommand::Install { data_dir, .. }
                | ScriptsCommand::Uninstall { data_dir, .. } => data_dir.as_deref(),
            },
        ),
        Command::Mcp(args) => (
            "mcp",
            match &args.command {
                McpCommand::Serve { data_dir, .. } => data_dir.as_deref(),
                McpCommand::Install { .. }
                | McpCommand::Uninstall { .. }
                | McpCommand::Status { .. } => None,
            },
        ),
        Command::On(args) => ("on", args.data_dir.as_deref()),
        Command::Call(args) => ("call", args.data_dir.as_deref()),
        Command::Methods(args) => ("methods", args.data_dir.as_deref()),
        Command::Tabs(args) => ("tabs", args.data_dir.as_deref()),
        Command::Groups(args) => ("groups", args.data_dir.as_deref()),
        Command::Spaces(args) => ("spaces", args.data_dir.as_deref()),
        Command::Windows(args) => ("windows", args.data_dir.as_deref()),
        Command::Apply(args) => ("apply", args.data_dir.as_deref()),
        Command::Commands(args) => ("commands", args.data_dir.as_deref()),
        Command::Run(args) => ("run", args.data_dir.as_deref()),
        Command::History(args) => ("history", args.data_dir.as_deref()),
        Command::Bookmarks(args) => ("bookmarks", args.data_dir.as_deref()),
        Command::Downloads(args) => ("downloads", args.data_dir.as_deref()),
        Command::Config(args) => ("config", args.data_dir.as_deref()),
        Command::Theme(args) => ("theme", args.data_dir.as_deref()),
        Command::Browse(args) => ("browse", args.data_dir.as_deref()),
        Command::Repl(args) => ("repl", args.data_dir.as_deref()),
        Command::Notes(args) => ("notes", args.data_dir.as_deref()),
        Command::Events(args) => ("events", args.data_dir.as_deref()),
        Command::Hooks(args) => ("hooks", args.data_dir.as_deref()),
        Command::Computer(args) => ("computer", args.data_dir.as_deref()),
    }
}

pub struct Measurement {
    command: &'static str,
    dir: PathBuf,
    isolated_root: Option<PathBuf>,
    start: Instant,
    epoch: u64,
    install: Option<String>,
    sharing: bool,
}

pub fn computer_action(root: Option<&str>, tool: &'static str) -> Box<dyn FnOnce(bool) + Send> {
    let measurement = Measurement::begin("computer", root);
    Box::new(move |success| {
        if let Some(m) = measurement {
            m.record(success, Some(tool));
        }
    })
}

impl Measurement {
    pub fn start(command: &Command) -> Option<Self> {
        let (command, root) = category(command);
        Self::begin(command, root)
    }

    fn begin(command: &'static str, root: Option<&str>) -> Option<Self> {
        let dir = documents_root(&data_root(root));
        let client = read(&dir)?;
        Some(Self {
            command,
            dir,
            isolated_root: explicit_data_root(root),
            start: Instant::now(),
            epoch: client.saved.epoch,
            install: client.saved.install_id,
            sharing: client.saved.sharing,
        })
    }

    pub fn finish(self, success: bool) {
        self.record(success, None)
    }

    fn record(self, success: bool, tool: Option<&'static str>) {
        // A long-running command may outlive a consent period or ID reset.
        let Some(mut client) = read(&self.dir) else {
            return;
        };
        if self.epoch != client.saved.epoch
            || self.install != client.saved.install_id
            || self.sharing != client.saved.sharing
        {
            return;
        }
        let ms = now();
        let mut session = [0u8; 16];
        let mut event = [0u8; 16];
        if getrandom::fill(&mut session).is_err() || getrandom::fill(&mut event).is_err() {
            return;
        }
        if !client.saved.session_open
            || client
                .saved
                .session_id
                .as_deref()
                .is_none_or(|id| !ids::valid(id))
        {
            client.saved.session_id = Some(ids::uuid(ms, session));
        }
        let duration = self.start.elapsed().as_millis().min(u32::MAX as u128);
        let uuid = ids::uuid(ms, event);
        if let Some(tool) = tool {
            client.record(
                "computer_action",
                json!({"tool":tool,"computer_route":bay_cli::computer::platform::route(),"success":success,"duration_ms":duration}),
                uuid, ms,
            );
        } else {
            client.record(
                "cli_command",
                json!({"command":self.command,"success":success,"duration_ms":duration}),
                uuid,
                ms,
            );
        }
        let _ = local::append(
            &self.dir.join("Telemetry/local"),
            &ids::day(ms),
            "cli-",
            &client.take_local(),
            4_000_000,
        );
        let isolated = self.isolated_root.is_some();
        if client.saved.sharing
            && endpoint(isolated).is_some()
            && spool::append(&self.dir, isolated, &client).unwrap_or(false)
        {
            let _ = spawn_sender(self.isolated_root.as_deref());
        }
    }
}

pub const SEND_USAGE: &str = "--internal-send-usage";

fn spawn_sender(root: Option<&Path>) -> std::io::Result<()> {
    use std::process::{Command, Stdio};

    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg(SEND_USAGE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(root) = root {
        cmd.env("BAY_DATA_DIR", std::path::absolute(root)?);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(windows)]
    let _handles = bay_cli::browse::client::win_spawn::UninheritedStdHandles::acquire();
    cmd.spawn().map(drop)
}

pub fn send_usage() {
    let isolated = explicit_data_root(None).is_some();
    let dir = documents_root(&data_root(None));
    let Some(url) = endpoint(isolated) else {
        return;
    };
    let Ok(bytes) = spool::take(&dir, isolated) else {
        return;
    };
    let Some(client) = read(&dir) else { return };
    let resource = json!({"service.name":"bay-cli","$app_version":VERSION,"$os":std::env::consts::OS,
        "arch":std::env::consts::ARCH,"$lib":"bay-telemetry","$environment":if isolated {"test"}else{"production"},
        "$geoip_disable":true,"$process_person_profile":false});
    let batches = bay_telemetry::cli::batches(&client, &bytes, now(), &resource);
    if batches.is_empty() {
        return;
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    runtime.block_on(async {
        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_millis(500));
        if isolated {
            builder = builder.no_proxy();
        }
        let Ok(http) = builder.build() else { return };
        for body in batches {
            let request = http
                .post(url.clone())
                .header("X-Bay-Key", keys::CLI)
                .json(&body);
            // Building the HTTPS client can take longer than the command.
            if !spool::current(&dir, &client) {
                return;
            }
            let _ = request.send().await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_of_consent_suppress_the_entire_measurement() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().to_string();
        let doc = documents_root(dir.path());
        std::fs::create_dir_all(&doc).unwrap();
        let state = doc.join(STATE_DOC);
        let write = |epoch: u64| {
            std::fs::write(&state,json!({"version":2,"sharing":true,"epoch":epoch,"installId":"3aed16ca-6115-43d8-876a-06c437bdd848"}).to_string()).unwrap()
        };
        write(1);
        let command = Command::Scripts(super::super::ScriptsArgs {
            command: ScriptsCommand::List {
                json: false,
                data_dir: Some(root),
            },
        });
        let measurement = Measurement::start(&command).unwrap();
        write(2);
        measurement.finish(true);
        assert!(!doc.join("Telemetry").exists());
    }
}
