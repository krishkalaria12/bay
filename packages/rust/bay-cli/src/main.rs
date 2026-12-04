//! `bay`: the command's argument tree and how each command ends.

use std::io::{IsTerminal, Read};

use clap::{Args, Parser, Subcommand};

use bay_cli::endpoint::{self, EndpointChoice};
use bay_cli::engine::{self, ExecFailure};
use bay_cli::output::{complain, fail, say};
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

#[derive(Parser)]
#[command(name = "bay", version = VERSION, about = DESCRIPTION, disable_help_subcommand = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// run code against the running Bay
    #[command(long_about = EXEC_LONG)]
    Exec(ExecArgs),
    /// install the bay agent skill
    #[command(long_about = SKILLS_LONG)]
    Skills(SkillsArgs),
    /// write, test and install userscripts
    #[command(long_about = scripts_cli::SCRIPTS_DESCRIPTION)]
    Scripts(ScriptsArgs),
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
        #[arg(long = "target")]
        target: Vec<String>,
        /// install into the current directory instead of your home folder
        #[arg(long)]
        project: bool,
    },
}

fn seconds(text: &str) -> Result<f64, String> {
    match text.parse::<f64>() {
        Ok(seconds) if seconds.is_finite() && seconds >= 0.0 => Ok(seconds),
        _ => Err("must be a finite, nonnegative number".to_owned()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let status = run(&args);

    std::process::exit(status);
}

fn run(args: &[String]) -> i32 {
    let cli =
        match Cli::try_parse_from(std::iter::once("bay".to_owned()).chain(args.iter().cloned())) {
            Ok(cli) => cli,
            Err(error) => return clap_failure(&error, args),
        };

    let lease = bay_cli::lease::take_lease();
    let status = match cli.command {
        Command::Exec(args) => run_exec(args),
        Command::Skills(args) => match args.command {
            SkillsCommand::Install { target, project } => {
                let targets = if target.is_empty() {
                    vec!["general".to_owned()]
                } else {
                    target
                };

                skills::install(&targets, project)
            }
        },
        Command::Scripts(args) => run_scripts(args.command),
    };

    lease.release();
    status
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
            let command = args.first().map(String::as_str).unwrap_or("bay");
            let message = error.to_string();
            let message = message.strip_prefix("error: ").unwrap_or(&message);
            let first = message.lines().next().unwrap_or("invalid arguments");

            complain(&format!("bay {command}: {first}"));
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
