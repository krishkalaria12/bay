//! `bay`: the command's argument tree and how each command ends.

mod feedback;
mod plugin_build;
mod plugin_host;
mod plugin_init;
mod plugin_network;
mod plugin_test;
mod telemetry;

use std::io::{IsTerminal, Read};
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use bay_cli::agent_access::{AccessOptions, is_valid_agent_id, request_agent_access, with_token};
use bay_cli::browser::Session;
use bay_cli::endpoint::{self, EndpointChoice};
use bay_cli::engine::{self, ExecFailure};
use bay_cli::hooks::{self, HookEvent, HookOptions, WatchOutcome, hook_filter, watch_hooks};
use bay_cli::mcp::{self, McpAgent};
use bay_cli::output::{Stop, complain, fail, say};
use bay_cli::scripts_cli;
use bay_cli::skills;
use bay_cli::version::VERSION;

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

#[derive(Args, Clone)]
pub(crate) struct EndpointArgs {
    /// Bay's data folder (else $BAY_DATA_DIR, else the installed Bay's)
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
    /// a plain DevTools server's port on 127.0.0.1
    #[arg(long, value_parser = clap::value_parser!(i64).range(1..=65535))]
    pub port: Option<i64>,
    /// a ws://host:port/devtools/browser/<id> URL
    #[arg(long)]
    pub ws: Option<String>,
}

impl EndpointArgs {
    fn choice(&self) -> EndpointChoice {
        EndpointChoice {
            ws: self.ws.clone(),
            port: self.port,
            data_dir: self.data_dir.clone(),
        }
    }
}

#[derive(Parser)]
#[command(name = "bay", version = VERSION, about = DESCRIPTION, disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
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
    Skills {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    /// write, test and install userscripts
    #[command(long_about = scripts_cli::SCRIPTS_DESCRIPTION)]
    Scripts {
        #[command(subcommand)]
        command: ScriptsCommand,
    },
    /// serve Bay to coding agents over MCP
    #[command(long_about = mcp::MCP_DESCRIPTION)]
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    /// run a program when something happens in Bay
    #[command(long_about = hooks::ON_DESCRIPTION)]
    On(OnArgs),
}

#[derive(Subcommand)]
enum PluginsCommand {
    /// create a v2 TypeScript project with local types, schema and a runnable example
    Init {
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// plugin identifier (defaults to the directory name)
        #[arg(long)]
        id: Option<String>,
    },
    #[command(flatten)]
    Host(plugin_host::Command),
    /// compile a v2 plugin with TypeScript or TSX into a self-contained dist folder
    Build {
        #[arg(default_value = ".")]
        folder: PathBuf,
        /// entry relative to the plugin folder (defaults to main.ts, main.tsx or main.js)
        #[arg(long)]
        entry: Option<PathBuf>,
    },
    /// execute a v2 entry in a disposable QuickJS process with no browser APIs
    Test {
        #[arg(default_value = ".")]
        folder: PathBuf,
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
        folder: PathBuf,
        /// print a machine-readable result; 0 valid, 1 invalid
        #[arg(long)]
        json: bool,
    },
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
        #[command(flatten)]
        endpoint: EndpointArgs,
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
    #[command(flatten)]
    endpoint: EndpointArgs,
    /// give up after SECONDS (0 never)
    #[arg(long, default_value_t = 300.0, value_parser = seconds)]
    timeout: f64,
    /// print the value as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum SkillsCommand {
    /// install the skill
    Install {
        /// where the skill goes (repeatable)
        #[arg(long = "target", value_parser = ["claude-code", "codex", "cursor", "general", "opencode"])]
        target: Vec<String>,
        /// install into the current directory instead of your home folder
        #[arg(long)]
        project: bool,
    },
}

#[derive(Subcommand)]
enum McpCommand {
    /// serve MCP to an agent
    #[command(long_about = "Serve MCP on stdin and stdout.")]
    Serve {
        /// ask Bay for this agent's own access, kept to the spaces you allow
        #[arg(long, value_parser = agent_id)]
        agent: Option<String>,
        #[command(flatten)]
        endpoint: EndpointArgs,
    },
    /// add Bay to an agent
    #[command(long_about = "Add Bay to agents' MCP servers.")]
    Install {
        /// the agent to add Bay to (repeatable)
        #[arg(long, value_enum, required = true)]
        agent: Vec<McpAgent>,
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
    #[command(flatten)]
    endpoint: EndpointArgs,
    /// the program and its arguments, after --
    #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
    command: Vec<String>,
}

fn agent_id(text: &str) -> Result<String, String> {
    is_valid_agent_id(text)
        .then(|| text.to_owned())
        .ok_or_else(|| "--agent must be a short lowercase name, like claude-code".into())
}

fn parallel_count(text: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|n| (1..=32).contains(n))
        .ok_or_else(|| "--parallel must be between 1 and 32".into())
}

fn seconds(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|s| s.is_finite() && *s >= 0.0)
        .ok_or_else(|| "must be a finite, nonnegative number".into())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args == ["--internal-plugin-network"] {
        std::process::exit(i32::from(plugin_network::serve().is_err()));
    }
    if args == ["--internal-plugin-host"] {
        std::process::exit(i32::from(bay_script_engine::host::serve().is_err()));
    }
    if args == [plugin_test::HOST] {
        std::process::exit(i32::from(plugin_test::host().is_err()));
    }
    std::process::exit(run(&args));
}

fn run(args: &[String]) -> i32 {
    let cli =
        match Cli::try_parse_from(std::iter::once("bay".to_owned()).chain(args.iter().cloned())) {
            Ok(cli) => cli,
            Err(error) => return clap_failure(&error, args),
        };

    let measurement = telemetry::Measurement::start(&cli.command);
    let lease = bay_cli::lease::take_lease();
    let status = match cli.command {
        Command::Feedback(args) => block_on(feedback::run(args)),
        Command::Plugins { command } => run_plugins(command),
        Command::Exec(args) => run_exec(args),
        Command::Skills {
            command: SkillsCommand::Install { target, project },
        } => {
            let targets = if target.is_empty() {
                vec!["general".into()]
            } else {
                target
            };
            skills::install(&targets, project)
        }
        Command::Scripts { command } => run_scripts(command),
        Command::Mcp { command } => run_mcp(command),
        Command::On(args) => block_on(run_on(args)),
    };

    lease.release();
    if let Some(measurement) = measurement {
        measurement.finish(status == 0);
    }
    status
}

fn run_plugins(command: PluginsCommand) -> i32 {
    match command {
        PluginsCommand::Host(command) => block_on(plugin_host::run(command)),
        PluginsCommand::Init { folder, id } => match plugin_init::create(&folder, id.as_deref()) {
            Ok(id) => {
                say(&format!(
                    "Created {id} in {}. From there, run bay plugins test dist --command hello.",
                    folder.display()
                ));
                0
            }
            Err(error) => fail(1, &format!("bay plugins init: {error}")).status,
        },
        PluginsCommand::Build { folder, entry } => {
            match plugin_build::build(&folder, entry.as_deref()) {
                Ok(path) => {
                    say(&format!("Built {}", path.display()));
                    0
                }
                Err(error) => fail(1, &format!("bay plugins build: {error}")).status,
            }
        }
        PluginsCommand::Test {
            folder,
            command,
            input,
        } => block_on(async {
            match plugin_test::run(&folder, command.as_deref(), input.as_deref()).await {
                Ok(report) => {
                    say(&serde_json::json!(report).to_string());
                    i32::from(report.error.is_some())
                }
                Err(error) => fail(1, &format!("bay plugins test: {error}")).status,
            }
        }),
        PluginsCommand::Check { folder, json } => {
            match bay_plugins::files::check_package(&folder) {
                Ok(package) => {
                    let runnable = package.manifest.legacy_runtime().is_ok();
                    if json {
                        say(&serde_json::json!({"valid":true,"id":package.manifest.id,"manifestVersion":package.manifest.manifest_version,"apiVersion":package.manifest.api_version,"sha256":package.digest,"legacyRuntime":runnable}).to_string());
                    } else {
                        say(&format!(
                            "{}: valid manifest v{}, SHA-256 {}",
                            package.manifest.id, package.manifest.manifest_version, package.digest
                        ));
                        if !runnable {
                            say(
                                "v2 declarations are valid; desktop execution requires host approval.",
                            );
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
            }
        }
    }
}

fn run_mcp(command: McpCommand) -> i32 {
    match command {
        McpCommand::Serve { agent, endpoint } => block_on(async move {
            let choice = endpoint.choice();
            mcp::serve_mcp(
                || {
                    let choice = choice.clone();
                    let agent = agent.clone();
                    async move {
                        let ep = endpoint::resolve_endpoint(&choice).await.map_err(|e| e.0)?;
                        let session = Session::new(ep.clone());
                        session.connect().await.map_err(|e| e.0)?;
                        let Some(agent) = agent else {
                            return Ok(session);
                        };
                        let mut notice = |msg: &str| complain(&format!("bay: {msg}"));
                        let token_res = request_agent_access(
                            &session.cdp,
                            &agent,
                            AccessOptions {
                                notice: Some(&mut notice),
                                ..AccessOptions::default()
                            },
                        )
                        .await;
                        session.close().await;
                        let token = token_res.map_err(|e| e.0)?;
                        let own = Session::new(with_token(&ep, &token).map_err(|e| e.0)?);
                        own.connect().await.map_err(|e| e.0)?;
                        Ok(own)
                    }
                },
                VERSION,
            )
            .await
        }),
        McpCommand::Install { agent } => {
            for item in agent {
                match mcp::install_mcp(item, None) {
                    Ok(path) => say(&format!(
                        "{}: added bay to {}",
                        item.as_str(),
                        path.display()
                    )),
                    Err(error) => {
                        return fail(1, &format!("bay mcp install: {}: {error}", item.as_str()))
                            .status;
                    }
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
    let endpoint = match endpoint::resolve_endpoint(&args.endpoint.choice()).await {
        Ok(ep) => ep,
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
            endpoint,
        } => block_on(scripts_cli::test(scripts_cli::TestRequest {
            file,
            url,
            expect,
            wait,
            screenshot,
            keep,
            json,
            choice: endpoint.choice(),
            data_dir: endpoint.data_dir,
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
    let command = match args.first().map(String::as_str) {
        Some(sub @ ("exec" | "skills" | "scripts" | "mcp" | "on" | "plugins" | "feedback")) => {
            format!("bay {sub}")
        }
        _ => "bay".into(),
    };
    let message = error.to_string();
    let first = message
        .strip_prefix("error: ")
        .unwrap_or(&message)
        .lines()
        .next()
        .unwrap_or("invalid arguments");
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
    let choice = args.endpoint.choice();
    block_on(async move {
        let endpoint = match endpoint::resolve_endpoint(&choice).await {
            Ok(ep) => ep,
            Err(error) => return fail(2, &format!("bay: {error}")).status,
        };
        let root = if endpoint.explicit {
            endpoint::explicit_data_root(choice.data_dir.as_deref())
        } else {
            Some(endpoint::data_root(choice.data_dir.as_deref()))
        }
        .map(|r| r.to_string_lossy().into_owned());
        let options = engine::ExecOptions {
            endpoint,
            filename,
            root,
            timeout_seconds: (args.timeout > 0.0).then_some(args.timeout),
        };
        match engine::run(&source, options).await {
            Ok(value) => {
                if let Some(text) = if args.json {
                    value.json.or(value.text)
                } else {
                    value.text
                } {
                    say(&text);
                }
                0
            }
            Err(ExecFailure::Syntax(e) | ExecFailure::User(e)) => fail(1, &e).status,
            Err(ExecFailure::Endpoint(e)) => fail(2, &format!("bay: {e}")).status,
            Err(ExecFailure::Timeout(s)) => {
                fail(1, &format!("bay exec: timed out after {s}s")).status
            }
            Err(ExecFailure::Interrupted) => 130,
            Err(ExecFailure::Internal(e)) => fail(1, &format!("bay exec: {e}")).status,
        }
    })
}

fn read_source(code: Option<&str>, file: Option<&str>) -> Result<(String, String), Stop> {
    if let Some(file) = file {
        if code.is_some() {
            return Err(fail(1, "bay exec: give CODE or -f FILE, not both"));
        }
        if file == "-" {
            return stdin_source();
        }
        return std::fs::read_to_string(file)
            .map(|s| (s, file.to_owned()))
            .map_err(|e| fail(1, &format!("bay exec: {e}")));
    }
    match code {
        None | Some("-") => {
            if code.is_none() && std::io::stdin().is_terminal() {
                return Err(fail(1, "bay exec: give CODE, - (stdin) or -f FILE"));
            }
            stdin_source()
        }
        Some(code) => Ok((code.to_owned(), "<exec>".into())),
    }
}

fn stdin_source() -> Result<(String, String), Stop> {
    let mut source = String::new();
    std::io::stdin()
        .read_to_string(&mut source)
        .map_err(|e| fail(1, &format!("bay exec: {e}")))?;
    Ok((source, "<stdin>".into()))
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
}
