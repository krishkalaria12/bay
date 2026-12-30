//! `bay`: the command's argument tree and how each command ends.

mod feedback;
mod plugin_build;
mod plugin_host;
mod plugin_init;
mod plugin_test;
mod telemetry;
use std::io::{IsTerminal, Read};

use clap::{Args, Parser, Subcommand};

use bay_cli::agent_access::{AccessOptions, is_valid_agent_id, request_agent_access, with_token};
use bay_cli::browse::cli::{self as browse_cli, BrowseArgs};
use bay_cli::browse::notes::{self as notes_cli, NotesArgs};
use bay_cli::browse::script_runner::{self as repl_cli, ReplArgs};
use bay_cli::browser::Session;
use bay_cli::call_cli::{self, CallArgs, MethodsArgs};
use bay_cli::computer::{self as computer_cli, ComputerArgs};
use bay_cli::config_cli::{self, ConfigArgs, ThemeArgs};
use bay_cli::endpoint::{self, EndpointChoice};
use bay_cli::engine::{self, ExecFailure};
use bay_cli::events_cli::{self, EventsArgs};
use bay_cli::hooks::{self, HookEvent, HookOptions, WatchOutcome, hook_filter, watch_hooks};
use bay_cli::hooks_daemon::{self, HooksArgs};
use bay_cli::mcp::{self, McpAgent, McpRuntimeContext};
use bay_cli::output::{complain, fail, say};
use bay_cli::scripts_cli;
use bay_cli::skills;
use bay_cli::version::VERSION;
use bay_cli::workspace_cli::{
    self, ApplyArgs, BookmarksArgs, CommandsArgs, DownloadsArgs, GroupsArgs, HistoryArgs, RunArgs,
    SpacesArgs, TabsArgs, WindowsArgs,
};

const DESCRIPTION: &str = "Control a running Bay from the terminal.";

const EXEC_LONG: &str = "Run TypeScript/JavaScript against the running Bay, with top-level await.

In scope:
  browser        session attached to Bay (closing it only drops the connection)
  tab            the web page the user is looking at; NoPageTab on first use when there is none (New Tab)
  tabs           every web page tab (http, https, about, data, blob), plus the ones newTab opens
  newTab(url, background=true) / new_tab(...)  open a tab and return it once the page has loaded
  js(expression, tab=null)                     evaluate JavaScript in tab and return its value
  pinned()       the user's favorites and pinned tabs from Bay's saved session
  history(options) recent history per URL, newest first; domains=true rolls it up per domain.

The value of the last expression is printed (strings as is, other values as inspect, or JSON with --json).

Exit status: 0 done, 1 the code raised or timed out, 2 Bay can't be reached or closed the connection, 130 interrupted.";

const SKILLS_LONG: &str =
    "Install the bay agent skill (SKILL.md) so coding agents know how to drive Bay.

Targets and where they install (user level; --project uses the current directory):
  general       ~/.agents/skills            ./.agents/skills
  codex         ~/.agents/skills            ./.agents/skills
  claude-code   ~/.claude/skills            ./.claude/skills
  cursor        ~/.cursor/skills            ./.cursor/skills
  opencode      ~/.config/opencode/skills   ./.opencode/skills";

#[derive(Parser)]
#[command(name = "bay", version = VERSION, about = DESCRIPTION, disable_help_subcommand = true)]
struct Cli {
    /// print the bundled Bay agent SKILL.md to stdout and exit
    #[arg(long = "skill")]
    skill: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// approve a new shell or command in Bay Settings (bay pair -- program args...)
    #[cfg(target_os = "macos")]
    Pair {
        #[arg(long)]
        data_dir: Option<String>,
        #[arg(last = true)]
        command: Vec<String>,
    },
    /// send Bay a problem report and optional files
    Feedback(feedback::Args),
    /// create and test plugins offline, or manage plugins in the running desktop app
    Plugins {
        #[command(subcommand)]
        command: PluginsCommand,
    },
    /// run code against the running Bay
    #[command(long_about = EXEC_LONG)]
    Exec(ExecArgs),
    /// install the bay agent skill
    #[command(long_about = SKILLS_LONG)]
    Skills(SkillsArgs),
    /// write, test and install userscripts
    #[command(long_about = scripts_cli::SCRIPTS_DESCRIPTION)]
    Scripts(ScriptsArgs),
    /// serve Bay to coding agents over MCP
    #[command(long_about = mcp::MCP_DESCRIPTION)]
    Mcp(McpArgs),
    /// run a program when something happens in Bay
    #[command(long_about = hooks::ON_DESCRIPTION)]
    On(OnArgs),
    /// call any method on Bay over its native control socket
    #[command(long_about = call_cli::CALL_DESCRIPTION)]
    Call(CallArgs),
    /// list every method Bay offers over its native control socket
    #[command(long_about = call_cli::METHODS_DESCRIPTION)]
    Methods(MethodsArgs),
    /// list and control Bay tabs, pins, sleep, mute, and tidy
    Tabs(TabsArgs),
    /// list and manage Bay tab groups
    Groups(GroupsArgs),
    /// list and manage Bay spaces and profiles
    Spaces(SpacesArgs),
    /// list and manage Bay windows and Little Bay
    Windows(WindowsArgs),
    /// atomically apply up to 500 workspace operations with $0.id/$1.id backreferences
    Apply(ApplyArgs),
    /// list safe Bay app commands callable via `bay run`
    Commands(CommandsArgs),
    /// run a safe Bay app command without stealing OS focus
    Run(RunArgs),
    /// query and manage live Bay browsing history
    History(HistoryArgs),
    /// list, search, and manage Bay bookmarks
    Bookmarks(BookmarksArgs),
    /// list and control Bay downloads
    Downloads(DownloadsArgs),
    /// read or edit Bay settings (live over control socket or offline)
    Config(ConfigArgs),
    /// inspect or edit Bay appearance, window material, density, and space themes
    Theme(ThemeArgs),
    /// fast persistent-session page automation backed by a warm background daemon
    #[command(long_about = browse_cli::BROWSE_DESCRIPTION)]
    Browse(BrowseArgs),
    /// interactive persistent JS/TS REPL connected to the warm `bay browse` daemon
    Repl(ReplArgs),
    /// read, write, list, or delete per-site plain-text notes auto-injected into snapshots
    Notes(NotesArgs),
    /// stream real-time typed lifecycle events over Bay's native control socket
    #[command(long_about = events_cli::EVENTS_DESCRIPTION)]
    Events(EventsArgs),
    /// manage and run persistent declarative Bay hooks (hooks.json)
    Hooks(HooksArgs),
    /// operate native desktop applications outside Bay (accessibility, screenshots, input)
    #[command(long_about = computer_cli::COMPUTER_DESCRIPTION)]
    Computer(ComputerArgs),
}

#[derive(Subcommand)]
enum PluginsCommand {
    /// create a v2 TypeScript project with local types, schema and a runnable example
    Init {
        #[arg(default_value = ".")]
        folder: std::path::PathBuf,
        /// plugin identifier (defaults to the directory name)
        #[arg(long)]
        id: Option<String>,
    },
    #[command(flatten)]
    Host(plugin_host::Command),
    /// compile a v2 plugin with TypeScript or TSX into a self-contained dist folder
    Build {
        #[arg(default_value = ".")]
        folder: std::path::PathBuf,
        /// entry relative to the plugin folder (defaults to main.ts, main.tsx or main.js)
        #[arg(long)]
        entry: Option<std::path::PathBuf>,
    },
    /// execute a v2 entry in a disposable QuickJS process with no browser APIs
    Test {
        #[arg(default_value = ".")]
        folder: std::path::PathBuf,
        /// run a declared, page-independent command after startup
        #[arg(long)]
        command: Option<String>,
        /// JSON value passed to the command as input
        #[arg(long, requires = "command")]
        input: Option<String>,
    },
    /// check manifest versions, declared access, paths and contribution references
    Check {
        #[arg(default_value = ".")]
        folder: std::path::PathBuf,
        /// print a machine-readable result; 0 valid, 1 invalid
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct ScriptsArgs {
    #[command(subcommand)]
    command: ScriptsCommand,
}

#[derive(Subcommand)]
enum ScriptsCommand {
    /// scaffold NAME.user.ts in the current directory
    New {
        /// the script's name
        name: Option<String>,
        /// a page pattern it runs on (repeatable)
        #[arg(long = "match")]
        patterns: Vec<String>,
    },
    /// run it once in a background tab of its own and report what it did
    #[command(long_about = scripts_cli::TEST_DESCRIPTION)]
    Test {
        /// the script to test
        file: Option<String>,
        /// the page to open (else the first concrete @match)
        #[arg(long)]
        url: Option<String>,
        /// a JavaScript expression that must turn truthy
        #[arg(long)]
        expect: Option<String>,
        /// listen this many seconds after the page loaded
        #[arg(long, default_value_t = 2.0, value_parser = seconds)]
        wait: f64,
        /// save a PNG of the page here
        #[arg(long)]
        screenshot: Option<String>,
        /// leave the test tab open
        #[arg(long)]
        keep: bool,
        /// print the report as JSON
        #[arg(long)]
        json: bool,
        /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
        #[arg(long = "data-dir")]
        data_dir: Option<String>,
        /// a plain DevTools server's port on 127.0.0.1
        #[arg(long, value_parser = clap::value_parser!(i64).range(1..=65535))]
        port: Option<i64>,
        /// a ws://host:port/devtools/browser/<id> URL
        #[arg(long)]
        ws: Option<String>,
    },
    /// build it and have Bay run it (needs "Let the bay command control Bay" on)
    #[command(long_about = scripts_cli::INSTALL_DESCRIPTION)]
    Install {
        /// the script to install
        file: Option<String>,
        /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
        #[arg(long = "data-dir")]
        data_dir: Option<String>,
    },
    /// remove an installed script by @name or id
    Uninstall {
        /// the script's @name or id
        name: Option<String>,
        /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
        #[arg(long = "data-dir")]
        data_dir: Option<String>,
    },
    /// the installed scripts
    List {
        /// print the scripts as JSON
        #[arg(long)]
        json: bool,
        /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
        #[arg(long = "data-dir")]
        data_dir: Option<String>,
    },
}

#[derive(Args)]
struct ExecArgs {
    /// the code to run, or - for stdin
    code: Option<String>,
    /// run FILE (- for stdin)
    #[arg(short = 'f', long = "file")]
    file: Option<String>,
    /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    /// a plain DevTools server's port on 127.0.0.1
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..=65535))]
    port: Option<i64>,
    /// a ws://host:port/devtools/browser/<id> URL
    #[arg(long)]
    ws: Option<String>,
    /// give up after SECONDS (0 never)
    #[arg(long, default_value_t = 300.0, value_parser = seconds)]
    timeout: f64,
    /// print the value as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct SkillsArgs {
    #[command(subcommand)]
    command: SkillsCommand,
}

#[derive(Subcommand)]
enum SkillsCommand {
    /// install the skill
    Install {
        /// where the skill goes (repeatable)
        #[arg(long = "target", value_parser = ["claude-code", "codex", "cursor", "general", "opencode"])]
        target: Vec<String>,
        /// auto-detect installed coding agents on this computer
        #[arg(long)]
        auto: bool,
        /// install into the current directory instead of your home folder
        #[arg(long)]
        project: bool,
    },
    /// show installation and SHA-256 freshness across supported agent skill directories
    Status {
        #[arg(long)]
        project: bool,
        #[arg(long)]
        json: bool,
    },
    /// refresh any outdated Bay skill installations
    Refresh {
        #[arg(long)]
        project: bool,
    },
    /// print the bundled SKILL.md (or SKILL.md + all references with --full)
    Get {
        #[arg(long)]
        full: bool,
    },
}

#[derive(Args)]
struct McpArgs {
    #[command(subcommand)]
    command: McpCommand,
}

#[derive(Subcommand)]
enum McpCommand {
    /// serve MCP to an agent
    #[command(long_about = "Serve MCP on stdin and stdout.")]
    Serve {
        /// ask Bay for this agent's own access, kept to the spaces you allow
        #[arg(long, value_parser = agent_id)]
        agent: Option<String>,
        /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
        #[arg(long = "data-dir")]
        data_dir: Option<String>,
        /// a plain DevTools server's port on 127.0.0.1
        #[arg(long, value_parser = clap::value_parser!(i64).range(1..=65535))]
        port: Option<i64>,
        /// a ws://host:port/devtools/browser/<id> URL
        #[arg(long)]
        ws: Option<String>,
    },
    /// add Bay to an agent
    #[command(long_about = "Add Bay to agents' MCP servers.")]
    Install {
        /// the agent to add Bay to (repeatable)
        #[arg(long, value_enum, required = true)]
        agent: Vec<McpAgent>,
        /// preview the updated config without writing to disk
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// remove Bay from an agent's MCP servers
    Uninstall {
        /// the agent to remove Bay from (repeatable)
        #[arg(long, value_enum, required = true)]
        agent: Vec<McpAgent>,
        /// preview removal without writing to disk
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
    /// report which supported coding agents have Bay MCP installed
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct OnArgs {
    /// what to run on
    #[arg(value_enum)]
    event: HookEvent,
    /// only pages matching a Chrome match pattern, like https://*.example.com/*
    #[arg(long = "match")]
    match_pattern: Option<String>,
    /// stop after the first run, with the program's exit status
    #[arg(long)]
    once: bool,
    /// how many runs at once
    #[arg(long, default_value_t = 4, value_parser = parallel_count)]
    parallel: usize,
    /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
    #[arg(long = "data-dir")]
    data_dir: Option<String>,
    /// a plain DevTools server's port on 127.0.0.1
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..=65535))]
    port: Option<i64>,
    /// a ws://host:port/devtools/browser/<id> URL
    #[arg(long)]
    ws: Option<String>,
    /// the program and its arguments, after --
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

fn agent_id(text: &str) -> Result<String, String> {
    if is_valid_agent_id(text) {
        Ok(text.to_owned())
    } else {
        Err("--agent must be a short lowercase name, like claude-code".to_owned())
    }
}

fn parallel_count(text: &str) -> Result<usize, String> {
    match text.parse::<usize>() {
        Ok(n) if (1..=32).contains(&n) => Ok(n),
        _ => Err("--parallel must be between 1 and 32".to_owned()),
    }
}

fn seconds(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(seconds)
            if std::time::Duration::try_from_secs_f64(seconds).is_ok_and(|duration| {
                std::time::Instant::now().checked_add(duration).is_some()
            }) =>
        {
            Ok(seconds)
        }
        _ => Err("must be a finite, nonnegative number".to_owned()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == [telemetry::SEND_USAGE] {
        telemetry::send_usage();
        return;
    }
    if args == ["--internal-plugin-network"] {
        std::process::exit(i32::from(bay_plugin_network::serve().is_err()));
    }
    if args == ["--internal-plugin-host"] {
        // SAFETY: dedicated plugin child, before other startup or threads.
        let result = unsafe { bay_script_engine::host::serve() };
        std::process::exit(i32::from(result.is_err()));
    }
    if args == [plugin_test::HOST] {
        // SAFETY: dedicated plugin child, before other startup or threads.
        let result = unsafe { bay_script_engine::host::serve_scratch() };
        std::process::exit(i32::from(result.is_err()));
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = bay_cli::control_client::protect_pairing_fd() {
        std::process::exit(fail(2, error).status);
    }
    if args == [bay_cli::browse::DAEMON_ARG] {
        std::process::exit(bay_cli::browse::daemon::run_daemon_entrypoint());
    }
    let status = run(&args);

    std::process::exit(status);
}

fn run(args: &[String]) -> i32 {
    let cli =
        match Cli::try_parse_from(std::iter::once("bay".to_owned()).chain(args.iter().cloned())) {
            Ok(cli) => cli,
            Err(error) => return clap_failure(&error, args),
        };

    if cli.skill {
        say(&skills::get_skill_text(false));
        return 0;
    }

    let Some(command) = cli.command else {
        if let Err(help) = Cli::try_parse_from(["bay", "--help"]) {
            return clap_failure(&help, args);
        }
        return 0;
    };

    let measurement = telemetry::Measurement::start(&command);
    let lease = bay_cli::lease::take_lease();
    let status = match command {
        #[cfg(target_os = "macos")]
        Command::Pair { data_dir, command } => block_on(async {
            match bay_cli::control_client::pair(data_dir.as_deref(), &command).await {
                Ok(status) => status,
                Err(err) => fail(err.exit_code(), &format!("bay pair: {err}")).status,
            }
        }),
        Command::Feedback(args) => block_on(feedback::run(args)),
        Command::Plugins {
            command: PluginsCommand::Host(command),
        } => block_on(plugin_host::run(command)),
        Command::Plugins {
            command: PluginsCommand::Init { folder, id },
        } => match plugin_init::create(&folder, id.as_deref()) {
            Ok(id) => {
                say(&format!(
                    "Created {id} in {}. From there, run bay plugins test dist --command hello.",
                    folder.display()
                ));
                0
            }
            Err(error) => fail(1, &format!("bay plugins init: {error}")).status,
        },
        Command::Plugins {
            command: PluginsCommand::Build { folder, entry },
        } => match plugin_build::build(&folder, entry.as_deref()) {
            Ok(path) => {
                say(&format!("Built {}", path.display()));
                0
            }
            Err(error) => fail(1, &format!("bay plugins build: {error}")).status,
        },
        Command::Plugins {
            command:
                PluginsCommand::Test {
                    folder,
                    command,
                    input,
                },
        } => block_on(async {
            match plugin_test::run(&folder, command.as_deref(), input.as_deref()).await {
                Ok(report) => {
                    say(&serde_json::json!(report).to_string());
                    i32::from(report.error.is_some())
                }
                Err(error) => fail(1, &format!("bay plugins test: {error}")).status,
            }
        }),
        Command::Plugins {
            command: PluginsCommand::Check { folder, json },
        } => match bay_plugins::files::check_package(&folder) {
            Ok(package) => {
                let runnable = package.manifest.legacy_runtime().is_ok();
                let kind = package.manifest.kind;
                if json {
                    say(&serde_json::json!({"valid":true,"kind":kind,"id":package.manifest.id,"manifestVersion":package.manifest.manifest_version,"apiVersion":package.manifest.api_version,"sha256":package.digest,"legacyRuntime":runnable}).to_string());
                } else {
                    say(&format!(
                        "{}: valid manifest v{}, SHA-256 {}",
                        package.manifest.id, package.manifest.manifest_version, package.digest
                    ));
                    if package.manifest.is_mod() {
                        say(
                            "A mod: it only changes how Bay draws its own controls and runs no code.",
                        );
                    } else if !runnable {
                        say("v2 declarations are valid; desktop execution requires host approval.");
                    }
                }
                0
            }
            Err(error) => {
                if json {
                    say(&serde_json::json!({"valid":false,"error":error.0}).to_string());
                } else {
                    complain(&format!("bay plugins check: {error}"));
                }
                1
            }
        },
        Command::Exec(args) => run_exec(args),
        Command::Skills(args) => match args.command {
            SkillsCommand::Install {
                target,
                auto,
                project,
            } => {
                let targets = if auto {
                    skills::detect_auto_targets(project)
                } else if target.is_empty() {
                    vec!["general".to_owned()]
                } else {
                    target
                };

                skills::install(&targets, project)
            }
            SkillsCommand::Status { project, json } => skills::status(project, json),
            SkillsCommand::Refresh { project } => skills::refresh(project),
            SkillsCommand::Get { full } => {
                say(&skills::get_skill_text(full));
                0
            }
        },
        Command::Scripts(args) => run_scripts(args.command),
        Command::Mcp(args) => run_mcp(args.command),
        Command::On(args) => block_on(run_on(args)),
        Command::Call(args) => block_on(call_cli::run_call(args)),
        Command::Methods(args) => block_on(call_cli::run_methods(args)),
        Command::Tabs(args) => block_on(workspace_cli::run_tabs(args)),
        Command::Groups(args) => block_on(workspace_cli::run_groups(args)),
        Command::Spaces(args) => block_on(workspace_cli::run_spaces(args)),
        Command::Windows(args) => block_on(workspace_cli::run_windows(args)),
        Command::Apply(args) => block_on(workspace_cli::run_apply(args)),
        Command::Commands(args) => block_on(workspace_cli::run_commands(args)),
        Command::Run(args) => block_on(workspace_cli::run_app_command(args)),
        Command::History(args) => block_on(workspace_cli::run_history(args)),
        Command::Bookmarks(args) => block_on(workspace_cli::run_bookmarks(args)),
        Command::Downloads(args) => block_on(workspace_cli::run_downloads(args)),
        Command::Config(args) => block_on(config_cli::run_config(args)),
        Command::Theme(args) => block_on(config_cli::run_theme(args)),
        Command::Browse(args) => block_on(async move { browse_cli::run_browse(args).await.0 }),
        Command::Repl(args) => repl_cli::run_repl(args),
        Command::Notes(args) => notes_cli::run_notes(args),
        Command::Events(args) => block_on(events_cli::run_events(args)),
        Command::Hooks(args) => block_on(hooks_daemon::run_hooks_cli(args)),
        Command::Computer(args) => {
            block_on(computer_cli::run_computer(args, telemetry::computer_action))
        }
    };

    lease.release();
    if let Some(measurement) = measurement {
        measurement.finish(status == 0);
    }
    status
}

fn run_mcp(command: McpCommand) -> i32 {
    match command {
        McpCommand::Serve {
            agent,
            data_dir,
            port,
            ws,
        } => block_on(async move {
            let ctx = McpRuntimeContext {
                data_dir: data_dir.clone(),
                ws: ws.clone(),
                port,
                session: agent.clone().or_else(|| Some("mcp".to_owned())),
            };
            let choice = EndpointChoice { ws, port, data_dir };

            mcp::serve_mcp_with_context(
                || {
                    let choice = choice.clone();
                    let agent = agent.clone();

                    async move {
                        let endpoint = endpoint::resolve_endpoint(&choice)
                            .await
                            .map_err(|error| error.0)?;
                        let session = Session::new(endpoint.clone());
                        session.connect().await.map_err(|error| error.0)?;

                        let Some(agent) = agent else {
                            return Ok(session);
                        };

                        let mut notice = |message: &str| complain(&format!("bay: {message}"));
                        let token_result = request_agent_access(
                            &session.cdp,
                            &agent,
                            AccessOptions {
                                notice: Some(&mut notice),
                                ..AccessOptions::default()
                            },
                        )
                        .await;
                        session.close().await;

                        let token = token_result.map_err(|error| error.0)?;
                        let own_endpoint =
                            with_token(&endpoint, &token).map_err(|error| error.0)?;
                        let own = Session::new(own_endpoint);
                        own.connect().await.map_err(|error| error.0)?;

                        Ok(own)
                    }
                },
                ctx,
                VERSION,
            )
            .await
        }),
        McpCommand::Install { agent, dry_run } => {
            for item in agent {
                match mcp::install_mcp_options(item, None, dry_run) {
                    Ok((path, preview)) => {
                        if dry_run {
                            say(&format!(
                                "[dry-run] {}: would write {}:\n{preview}",
                                item.as_str(),
                                path.display()
                            ));
                        } else {
                            say(&format!(
                                "{}: added bay to {}",
                                item.as_str(),
                                path.display()
                            ));
                        }
                    }
                    Err(error) => {
                        return fail(1, &format!("bay mcp install: {}: {error}", item.as_str()))
                            .status;
                    }
                }
            }

            0
        }
        McpCommand::Uninstall { agent, dry_run } => {
            for item in agent {
                match mcp::uninstall_mcp(item, None, dry_run) {
                    Ok((path, removed)) => {
                        if dry_run {
                            say(&format!(
                                "[dry-run] {}: {} in {}",
                                item.as_str(),
                                if removed {
                                    "would remove bay"
                                } else {
                                    "bay not present"
                                },
                                path.display()
                            ));
                        } else if removed {
                            say(&format!(
                                "{}: removed bay from {}",
                                item.as_str(),
                                path.display()
                            ));
                        } else {
                            say(&format!(
                                "{}: bay was not configured in {}",
                                item.as_str(),
                                path.display()
                            ));
                        }
                    }
                    Err(error) => {
                        return fail(1, &format!("bay mcp uninstall: {}: {error}", item.as_str()))
                            .status;
                    }
                }
            }
            0
        }
        McpCommand::Status { json } => {
            let status = mcp::status_mcp(None);
            if json {
                say(&serde_json::to_string_pretty(&status).unwrap_or_else(|_| "{}".into()));
            } else if let Some(rows) = status.get("agents").and_then(serde_json::Value::as_array) {
                for row in rows {
                    let state = if row["installed"] == serde_json::json!(true) {
                        "installed"
                    } else {
                        "not-installed"
                    };
                    say(&format!(
                        "{:12} {:14} {}",
                        row["agent"].as_str().unwrap_or(""),
                        state,
                        row["path"].as_str().unwrap_or("")
                    ));
                }
            }
            0
        }
    }
}

async fn run_on(args: OnArgs) -> i32 {
    let match_filter = match hook_filter(args.match_pattern.as_deref()) {
        Ok(filter) => filter,
        Err(error) => return fail(1, &format!("bay on: --match: {error}")).status,
    };

    let choice = EndpointChoice {
        ws: args.ws,
        port: args.port,
        data_dir: args.data_dir,
    };
    let endpoint = match endpoint::resolve_endpoint(&choice).await {
        Ok(endpoint) => endpoint,
        Err(error) => return fail(2, &format!("bay: {error}")).status,
    };
    let session = Session::new(endpoint);

    if let Err(error) = session.connect().await {
        return fail(2, &format!("bay: {error}")).status;
    }

    let options = HookOptions {
        event: args.event,
        match_filter,
        command: args.command,
        once: args.once,
        parallel: args.parallel,
        spawn: None,
        warn: None,
    };
    let outcome = watch_hooks(std::sync::Arc::clone(&session), options).await;
    session.close().await;

    match outcome {
        Ok(WatchOutcome::Once(status)) => status,
        Ok(WatchOutcome::ConnectionLost) => {
            fail(
                2,
                &format!("bay on: lost the connection to {}", session.lost()),
            )
            .status
        }
        Ok(WatchOutcome::Interrupted) => 130,
        Err(error) => fail(2, &format!("bay on: {error}")).status,
    }
}

fn run_scripts(command: ScriptsCommand) -> i32 {
    match command {
        ScriptsCommand::New { name, patterns } => scripts_cli::new(name, patterns),
        ScriptsCommand::Test {
            file,
            url,
            expect,
            wait,
            screenshot,
            keep,
            json,
            data_dir,
            port,
            ws,
        } => block_on(scripts_cli::test(scripts_cli::TestRequest {
            file,
            url,
            expect,
            wait,
            screenshot,
            keep,
            json,
            choice: EndpointChoice {
                ws,
                port,
                data_dir: data_dir.clone(),
            },
            data_dir,
        })),
        ScriptsCommand::Install { file, data_dir } => {
            block_on(scripts_cli::install(file, data_dir))
        }
        ScriptsCommand::Uninstall { name, data_dir } => {
            block_on(scripts_cli::uninstall(name, data_dir))
        }
        ScriptsCommand::List { json, data_dir } => block_on(scripts_cli::list(json, data_dir)),
    }
}

fn block_on<F: std::future::Future<Output = i32>>(future: F) -> i32 {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime.block_on(future),
        Err(error) => fail(1, &format!("bay: {error}")).status,
    }
}

fn format_clap_error(error: &clap::Error, args: &[String]) -> String {
    let top = args.first().map(String::as_str).filter(|arg| {
        matches!(
            *arg,
            "exec"
                | "skills"
                | "scripts"
                | "mcp"
                | "on"
                | "plugins"
                | "feedback"
                | "call"
                | "methods"
        )
    });
    let command = match top {
        Some(sub) => format!("bay {sub}"),
        None => "bay".to_owned(),
    };
    let message = error.to_string();
    let message = message.strip_prefix("error: ").unwrap_or(&message);
    let first = message.lines().next().unwrap_or("invalid arguments");

    format!("{command}: {first}")
}

fn clap_failure(error: &clap::Error, args: &[String]) -> i32 {
    use clap::error::ErrorKind;

    match error.kind() {
        ErrorKind::DisplayHelp
        | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        | ErrorKind::DisplayVersion => {
            print!("{error}");
            0
        }
        _ => {
            complain(&format_clap_error(error, args));
            1
        }
    }
}

fn run_exec(args: ExecArgs) -> i32 {
    let (source, filename) = match read_source(args.code.as_deref(), args.file.as_deref()) {
        Ok(source) => source,
        Err(stop) => return stop.status,
    };
    let choice = EndpointChoice {
        ws: args.ws,
        port: args.port,
        data_dir: args.data_dir.clone(),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => return fail(1, &format!("bay exec: {error}")).status,
    };

    runtime.block_on(async move {
        let endpoint = match endpoint::resolve_endpoint(&choice).await {
            Ok(endpoint) => endpoint,
            Err(error) => return fail(2, &format!("bay: {error}")).status,
        };
        let root = if endpoint.explicit {
            endpoint::explicit_data_root(choice.data_dir.as_deref())
                .map(|root| root.to_string_lossy().into_owned())
        } else {
            Some(
                endpoint::data_root(choice.data_dir.as_deref())
                    .to_string_lossy()
                    .into_owned(),
            )
        };
        let options = engine::ExecOptions {
            endpoint,
            filename,
            root,
            timeout_seconds: (args.timeout > 0.0).then_some(args.timeout),
        };

        match engine::run(&source, options).await {
            Ok(value) => {
                let text = if args.json {
                    value.json.or(value.text)
                } else {
                    value.text
                };

                if let Some(text) = text {
                    say(&text);
                }

                0
            }
            Err(ExecFailure::Syntax(error)) => fail(1, &error).status,
            Err(ExecFailure::Endpoint(error)) => fail(2, &format!("bay: {error}")).status,
            Err(ExecFailure::User(error)) => fail(1, &error).status,
            Err(ExecFailure::Timeout(seconds)) => {
                fail(1, &format!("bay exec: timed out after {seconds}s")).status
            }
            Err(ExecFailure::Interrupted) => 130,
            Err(ExecFailure::Internal(error)) => fail(1, &format!("bay exec: {error}")).status,
        }
    })
}

fn read_source(
    code: Option<&str>,
    file: Option<&str>,
) -> Result<(String, String), bay_cli::output::Stop> {
    if let Some(file) = file {
        if code.is_some() {
            return Err(fail(1, "bay exec: give CODE or -f FILE, not both"));
        }

        if file == "-" {
            return stdin_source();
        }

        return std::fs::read_to_string(file)
            .map(|source| (source, file.to_owned()))
            .map_err(|error| fail(1, &format!("bay exec: {error}")));
    }

    match code {
        None | Some("-") => {
            if code.is_none() && std::io::stdin().is_terminal() {
                return Err(fail(1, "bay exec: give CODE, - (stdin) or -f FILE"));
            }

            stdin_source()
        }
        Some(code) => Ok((code.to_owned(), "<exec>".to_owned())),
    }
}

fn stdin_source() -> Result<(String, String), bay_cli::output::Stop> {
    let mut source = String::new();

    std::io::stdin()
        .read_to_string(&mut source)
        .map_err(|error| fail(1, &format!("bay exec: {error}")))?;

    Ok((source, "<stdin>".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_arguments() {
        let cases: &[&[&str]] = &[
            &["exec", "--port"],
            &["exec", "1", "--port", "123abc"],
            &["exec", "1", "--timeout", "NaN"],
            &["exec", "1", "--timeout", "-1"],
            &["exec", "1", "--timeout", "Infinity"],
            &["exec", "1", "--unknown"],
            &["exec", "1", "2"],
            &["scripts", "new", "--match"],
            &["scripts", "test", "file.ts", "--wait", "NaN"],
            &["scripts", "test", "file.ts", "--wait", "1e30"],
            &["scripts", "install", "file.ts", "--data-dir"],
            &["scripts", "list", "--data-dir"],
            &["skills", "install", "--target"],
            &["skills", "install", "--target", "constructor"],
            &["skills", "typo"],
            &["on", "tab-opened"],
            &["on", "page-done", "--", "true"],
            &["on", "tab-opened", "--parallel", "0", "--", "true"],
            &["mcp", "serve", "--agent", "BadAgent"],
            &["mcp", "install", "--agent", "unknown"],
        ];

        for args in cases {
            let argv: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
            let err = Cli::try_parse_from(std::iter::once("bay").chain(args.iter().copied()))
                .err()
                .unwrap_or_else(|| panic!("expected parse failure for {args:?}"));
            let formatted = format_clap_error(&err, &argv);
            assert!(
                formatted.starts_with("bay exec:")
                    || formatted.starts_with("bay scripts:")
                    || formatted.starts_with("bay skills:")
                    || formatted.starts_with("bay on:")
                    || formatted.starts_with("bay mcp:"),
                "unexpected error for {args:?}: {formatted}"
            );
        }
    }

    #[test]
    fn skill_examples_match_the_platform_cli() {
        let docs = [
            ("SKILL.md", skills::SKILL_MD),
            ("references/browse.md", skills::BROWSE_MD),
            ("references/control.md", skills::CONTROL_MD),
        ];
        let mut checked = 0usize;
        for (doc_name, text) in docs {
            for argv in skills::extract_shell_bay_commands(text) {
                let parsed = Cli::try_parse_from(&argv);
                if !cfg!(target_os = "macos") && argv == ["bay", "pair"] {
                    // The control reference labels pairing as macOS-only.
                    assert!(
                        matches!(parsed, Err(err) if err.kind() == clap::error::ErrorKind::InvalidSubcommand)
                    );
                    continue;
                }
                parsed.unwrap_or_else(|err| {
                    panic!("example command in {doc_name} failed CLI parse: {argv:?}\n{err}")
                });
                checked += 1;
            }
        }
        assert!(
            checked >= 40,
            "expected >=40 verified CLI examples in skill docs, got {checked}"
        );
    }
}
