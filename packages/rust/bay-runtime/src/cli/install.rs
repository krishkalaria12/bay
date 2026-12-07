//! Installing the bay command (packages/desktop/ios/CliInstaller.swift, automationService.ts install): the installer the
//! app bundles (apps/cli/install.sh) run for the app's own version with the digest pinned in the signed bundle, its
//! lines read as they come, and what Settings says of it. An isolated instance (its own data folder) installs only
//! where BAY_CLI_HOME and BAY_CLI_BIN_DIR say, so a check or a development build never touches the installed command.

use std::collections::HashMap;
#[cfg(unix)]
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::process::{Command, Stdio};
#[cfg(unix)]
use std::sync::mpsc::{RecvTimeoutError, channel};
#[cfg(unix)]
use std::time::Duration;

use serde_json::{Value, json};

/// How long the installer may take.
#[cfg(unix)]
const DEADLINE: Duration = Duration::from_secs(300);
const HOME: &str = "BAY_CLI_HOME";
#[cfg(unix)]
const BIN_DIR: &str = "BAY_CLI_BIN_DIR";
pub const SCRIPT: &str = "bay-cli-install.sh";
pub const DIGEST: &str = "bay-cli.sha256";

/// Where the app installs from and to.
#[derive(Clone, Debug, Default)]
pub struct Installer {
    /// The app bundle's Resources, with the installer and the digest of its release.
    pub resources: PathBuf,
    /// The app's version: the release installed.
    pub version: String,
    /// The app's data folder.
    pub data: PathBuf,
    /// A test instance or a development build, with a data folder of its own.
    pub isolated: bool,
    /// The app's environment, which the installer gets.
    pub environment: HashMap<String, String>,
}

/// How an install went (CliInstallResult).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstallResult {
    pub ok: bool,
    pub bin_path: Option<String>,
    pub error: Option<String>,
    /// The version in place once it finished.
    pub installed_version: Option<String>,
    pub lines: Vec<String>,
}

impl InstallResult {
    fn refused(error: String) -> Self {
        Self {
            error: Some(error),
            ..Default::default()
        }
    }
}

/// Whether this run installs only where BAY_CLI_HOME and BAY_CLI_BIN_DIR say (AppModule's isolatedInstance): a test
/// instance (a data folder or a background run given to it) or a development build. A release build on the data
/// folder it picks for itself installs the real command.
pub fn is_isolated(data_dir_given: bool, background: bool, release: bool) -> bool {
    data_dir_given || background || !release
}

impl Installer {
    fn variable(&self, name: &str) -> Option<&str> {
        self.environment.get(name).map(String::as_str)
    }

    /// The folder the command's versions are in; None for an isolated instance that names none.
    pub fn home(&self) -> Option<PathBuf> {
        if let Some(home) = self.variable(HOME).filter(|h| !h.is_empty()) {
            return Some(PathBuf::from(home));
        }
        (!self.isolated).then(|| self.data.join("CLI"))
    }

    /// The version its `current` link names.
    pub fn installed_version(&self) -> Option<String> {
        let target = std::fs::read_link(self.home()?.join("current")).ok()?;
        let version = target.file_name()?.to_str()?.to_owned();
        Some(version).filter(|v| !v.is_empty())
    }

    #[cfg(unix)]
    fn digest(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.resources.join(DIGEST)).ok()?;
        let digest = text.split_whitespace().next()?.to_lowercase();
        let hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
        (digest.len() == 64 && digest.chars().all(hex)).then_some(digest)
    }

    /// The installer's command, or why it can't run.
    #[cfg(unix)]
    fn command(&self) -> Result<Command, String> {
        if self.isolated && (self.variable(HOME).is_none() || self.variable(BIN_DIR).is_none()) {
            return Err(
                "A test instance installs only with BAY_CLI_HOME and BAY_CLI_BIN_DIR set."
                    .to_owned(),
            );
        }
        if !is_version(&self.version) {
            return Err(format!(
                "This build's version ({}) has no bay command release.",
                self.version
            ));
        }
        let script = std::fs::canonicalize(self.resources.join(SCRIPT))
            .ok()
            .filter(|s| s.is_file())
            .ok_or("The installer isn't in this build of Bay.")?;
        let digest = self.digest().ok_or(
            "This build has no verified bay command release. Build a release with its CLI checksum first.",
        )?;
        let mut command = Command::new("/bin/sh");
        command
            .arg(script)
            .args(["--version", &self.version, "--sha256", &digest])
            .env_clear()
            .envs(&self.environment)
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(command)
    }

    /// Runs the installer to its end, off the main thread: `on_line` hears each line it prints.
    pub fn run(&self, on_line: impl FnMut(&str)) -> InstallResult {
        #[cfg(unix)]
        {
            match self.command() {
                Ok(command) => self.run_within(command, DEADLINE, on_line),
                Err(error) => InstallResult::refused(error),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = on_line;
            InstallResult::refused("The installer isn't in this build of Bay.".to_owned())
        }
    }

    #[cfg(unix)]
    fn run_within(
        &self,
        mut command: Command,
        deadline: Duration,
        mut on_line: impl FnMut(&str),
    ) -> InstallResult {
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                return InstallResult::refused(format!("Couldn't run the installer: {error}"));
            }
        };
        let errors = child.stderr.take().map(|mut errors| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = errors.read_to_end(&mut bytes);
                String::from_utf8_lossy(&bytes).into_owned()
            })
        });
        // Past the deadline it's told to stop, as a shell's kill does: it cleans up after itself.
        let pid = child.id() as libc::pid_t;
        let (finished, waiting) = channel::<()>();
        let watchdog = std::thread::spawn(move || {
            if waiting.recv_timeout(deadline) == Err(RecvTimeoutError::Timeout) {
                // SAFETY: the child isn't waited for until this thread is joined, so its pid is still its own.
                unsafe { libc::kill(pid, libc::SIGTERM) };
            }
        });
        let mut lines = Vec::new();
        if let Some(output) = child.stdout.take() {
            let mut output = BufReader::new(output);
            let mut bytes = Vec::new();
            while output.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
                let line = String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\n')
                    .to_owned();
                on_line(&line);
                lines.push(line);
                bytes.clear();
            }
        }
        let errors = errors.and_then(|e| e.join().ok()).unwrap_or_default();
        let _ = finished.send(());
        let _ = watchdog.join();
        let status = child.wait().ok().and_then(|s| s.code());
        let mut result = read_result(lines, status, &errors);
        result.installed_version = self.installed_version();
        result
    }
}

/// The release versions: 1.2.3, or 1.2.3-nightly.4.
pub fn is_version(version: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (numbers, tag) = match version.split_once('-') {
        Some((numbers, tag)) => (numbers, Some(tag)),
        None => (version, None),
    };
    let numbers: Vec<&str> = numbers.split('.').collect();
    let tagged = tag.is_none_or(|tag| {
        tag.split_once('.').is_some_and(|(name, number)| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase()) && digits(number)
        })
    });
    numbers.len() == 3 && numbers.iter().all(|n| digits(n)) && tagged
}

/// What the installer's lines and exit say.
#[cfg(unix)]
fn read_result(lines: Vec<String>, status: Option<i32>, stderr: &str) -> InstallResult {
    let last = |prefix: &str| {
        lines
            .iter()
            .filter_map(|line| line.strip_prefix(prefix))
            .next_back()
            .map(str::to_owned)
    };
    let bin_path = last("installed ");
    let mut error = last("error ");
    if status != Some(0) && error.is_none() {
        let said = stderr.lines().rfind(|line| !line.is_empty());
        error = Some(said.map_or_else(
            || match status {
                Some(code) => format!("The installer stopped (exit {code})."),
                None => "The installer stopped.".to_owned(),
            },
            str::to_owned,
        ));
    }
    InstallResult {
        ok: status == Some(0) && bin_path.is_some() && error.is_none(),
        bin_path,
        error,
        installed_version: None,
        lines,
    }
}

/// What the app shows of the command: installing (and its step), installed, or why it isn't (useCli).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InstallState {
    pub installing: bool,
    pub step: Option<String>,
    pub installed_version: Option<String>,
    pub bin_path: Option<String>,
    pub error: Option<String>,
}

impl InstallState {
    /// The state at launch: the version in place, and the path the last install saved (INSTALL_DOC) while that
    /// install is still there.
    pub fn restore(installed_version: Option<String>, document: Option<&str>) -> Self {
        let saved = document
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(|doc| doc["version"].as_u64() == Some(1));
        let bin_path = saved
            .as_ref()
            .and_then(|doc| doc["binPath"].as_str())
            .filter(|path| !path.is_empty() && installed_version.is_some())
            .map(str::to_owned);
        Self {
            installed_version,
            bin_path,
            ..Self::default()
        }
    }

    /// Starts an install; false while one runs already, which the second asker shares.
    pub fn start(&mut self) -> bool {
        if self.installing {
            return false;
        }
        self.installing = true;
        self.step = None;
        self.error = None;
        true
    }

    /// A line the installer printed: its steps show.
    pub fn line(&mut self, line: &str) {
        if let Some(step) = line
            .strip_prefix("step ")
            .and_then(|rest| rest.split_whitespace().next())
        {
            self.step = Some(step.to_owned());
        }
    }

    /// It finished: the document that keeps how it went (INSTALL_DOC).
    pub fn finish(&mut self, result: InstallResult) -> String {
        self.error = (!result.ok).then(|| {
            result
                .error
                .unwrap_or_else(|| "The installer stopped.".to_owned())
        });
        if result.bin_path.is_some() {
            self.bin_path = result.bin_path;
        }
        self.installed_version = result.installed_version;
        self.installing = false;
        self.step = None;
        let doc: Value = json!({ "version": 1, "binPath": self.bin_path, "error": self.error });
        doc.to_string()
    }

    /// The command's row in Settings (describeCliInstall).
    pub fn describe(&self) -> String {
        if self.installing {
            return match &self.step {
                Some(step) => format!("Installing ({step})…"),
                None => "Installing…".to_owned(),
            };
        }
        if let Some(error) = &self.error {
            return error.clone();
        }
        match (&self.installed_version, &self.bin_path) {
            (Some(_), Some(path)) => format!("Installed at {path}"),
            (Some(version), None) => format!("Version {version} is installed."),
            (None, _) => "Run Bay from your terminal with TypeScript or JavaScript.".to_owned(),
        }
    }

    /// Its button.
    pub fn button(&self) -> &'static str {
        if self.installing {
            "Installing…"
        } else if self.installed_version.is_some() {
            "Reinstall"
        } else {
            "Install"
        }
    }
}

/// The app bundle's Resources, from its executable (Contents/MacOS/bay).
pub fn bundle_resources(executable: &Path) -> Option<PathBuf> {
    Some(executable.parent()?.parent()?.join("Resources"))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    #[test]
    fn a_release_build_on_its_own_data_folder_is_not_a_test_instance() {
        assert!(!is_isolated(false, false, true));
        assert!(is_isolated(true, false, true));
        assert!(is_isolated(false, true, true));
        assert!(is_isolated(false, false, false));
    }

    #[test]
    fn launch_keeps_the_saved_install_path_while_the_install_is_there() {
        let doc = r#"{"version":1,"binPath":"/fixture/bin/bay","error":null}"#;
        let restored = InstallState::restore(Some("1.2.3".into()), Some(doc));
        assert_eq!(restored.describe(), "Installed at /fixture/bin/bay");
        assert_eq!(InstallState::restore(None, Some(doc)).bin_path, None);
        for doc in [
            "broken",
            r#"{"version":2,"binPath":"/old/bay"}"#,
            r#"{"version":1,"binPath":42}"#,
        ] {
            let restored = InstallState::restore(Some("1.2.3".into()), Some(doc));
            assert_eq!(restored.describe(), "Version 1.2.3 is installed.");
        }
    }

    #[cfg(unix)]
    const DIGEST_OF: &str = "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

    /// A bundle whose installer is `script`, installing into a home of its own.
    #[cfg(unix)]
    fn fixture(script: &str) -> (tempfile::TempDir, Installer) {
        let dir = tempfile::tempdir().unwrap();
        let resources = dir.path().join("Resources");
        std::fs::create_dir_all(&resources).unwrap();
        std::fs::write(resources.join(SCRIPT), script).unwrap();
        std::fs::write(
            resources.join(DIGEST),
            format!("{DIGEST_OF}  bay-cli.tar.gz\n"),
        )
        .unwrap();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
        let installer = Installer {
            resources,
            version: "1.2.3".to_owned(),
            data: dir.path().join("data"),
            isolated: true,
            environment: HashMap::from([
                ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
                ("HOME".to_owned(), at("home")),
                (HOME.to_owned(), at("cli")),
                (BIN_DIR.to_owned(), at("bin")),
            ]),
        };
        (dir, installer)
    }

    #[cfg(unix)]
    #[test]
    fn an_isolated_instance_installs_only_where_its_environment_says() {
        let (_dir, mut installer) = fixture("echo installed x");
        installer.environment.remove(BIN_DIR);
        let refused = installer.run(|_| panic!("the installer ran"));
        assert!(!refused.ok);
        assert_eq!(
            refused.error.as_deref(),
            Some("A test instance installs only with BAY_CLI_HOME and BAY_CLI_BIN_DIR set.")
        );
        installer.environment.remove(HOME);
        assert_eq!(installer.home(), None);
        installer.isolated = false;
        assert_eq!(installer.home(), Some(installer.data.join("CLI")));
    }

    #[cfg(unix)]
    #[test]
    fn the_installer_needs_a_release_version_and_the_bundles_own_digest() {
        let (_dir, mut installer) = fixture("echo ran");
        installer.version = "1.2.3-dev".to_owned();
        let error = installer.run(|_| panic!("ran")).error.unwrap();
        assert_eq!(
            error,
            "This build's version (1.2.3-dev) has no bay command release."
        );
        installer.version = "1.2.3-nightly.4".to_owned();
        std::fs::write(installer.resources.join(DIGEST), "123\n").unwrap();
        let error = installer.run(|_| panic!("ran")).error.unwrap();
        assert!(error.starts_with("This build has no verified bay command release."));
        std::fs::remove_file(installer.resources.join(SCRIPT)).unwrap();
        assert_eq!(
            installer.run(|_| panic!("ran")).error.as_deref(),
            Some("The installer isn't in this build of Bay.")
        );
        for bad in [
            "", "1.2", "1.2.3.4", "1.2.x", "1.2.3-", "1.2.3-a.", "v1.2.3",
        ] {
            assert!(!is_version(bad), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn its_lines_come_as_they_are_printed_and_its_result_says_where_it_is() {
        let (dir, installer) = fixture(
            r#"printf 'step resolve\nversion %s\n' "$2"; printf 'digest %s\n' "$4"
mkdir -p "$BAY_CLI_HOME/1.2.3"; ln -s 1.2.3 "$BAY_CLI_HOME/current"
echo oops >&2; printf 'installed %s/bay' "$BAY_CLI_BIN_DIR""#,
        );
        let mut heard = Vec::new();
        let result = installer.run(|line| heard.push(line.to_owned()));
        assert!(result.ok, "{result:?}");
        assert_eq!(heard, result.lines);
        assert_eq!(heard[..2], ["step resolve", "version 1.2.3"]);
        assert_eq!(heard[2], format!("digest {}", DIGEST_OF.to_lowercase()));
        assert_eq!(result.installed_version.as_deref(), Some("1.2.3"));
        let bin = dir.path().join("bin/bay");
        assert_eq!(result.bin_path.as_deref(), bin.to_str());
    }

    #[cfg(unix)]
    #[test]
    fn a_failure_says_the_installers_error_else_its_last_word() {
        let (_dir, installer) = fixture("echo 'error checksum mismatch'; echo noise >&2; exit 1");
        assert_eq!(
            installer.run(|_| {}).error.as_deref(),
            Some("checksum mismatch")
        );
        let (_dir, installer) = fixture("printf 'first\\nlast\\n\\n' >&2; exit 4");
        assert_eq!(installer.run(|_| {}).error.as_deref(), Some("last"));
        let (_dir, installer) = fixture("exit 4");
        assert_eq!(
            installer.run(|_| {}).error.as_deref(),
            Some("The installer stopped (exit 4).")
        );
        // A clean exit that names no command isn't an install.
        let (_dir, installer) = fixture("exit 0");
        assert!(!installer.run(|_| {}).ok);
    }

    #[cfg(unix)]
    #[test]
    fn past_its_deadline_the_installer_is_stopped_and_cleans_up() {
        let (dir, installer) = fixture(
            r#"trap 'echo cleaned > "$BAY_CLI_HOME.cleaned"; exit 130' TERM
echo step download; i=0; while [ $i -lt 200 ]; do sleep 0.05; i=$((i + 1)); done"#,
        );
        let command = installer.command().unwrap();
        let result = installer.run_within(command, Duration::from_millis(300), |_| {});
        assert!(!result.ok);
        assert!(dir.path().join("cli.cleaned").exists());
    }

    // The installer the app ships, on an archive made here: everything it writes is in the fixture's folders.
    #[cfg(unix)]
    #[test]
    fn the_bundled_installer_installs_into_the_homes_it_is_given() {
        let repo =
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo manifest directory"))
                .join("../../..");
        let script = std::fs::read_to_string(repo.join("apps/cli/install.sh")).unwrap();
        if cfg!(not(all(target_os = "macos", target_arch = "aarch64"))) {
            return;
        }
        let (dir, mut installer) = fixture(&script);
        let package = dir.path().join("bay-cli-1.2.3/bin");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(package.join("bay"), "#!/bin/sh\necho 1.2.3\n").unwrap();
        std::fs::set_permissions(package.join("bay"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let archive = dir.path().join("bay-cli-1.2.3-macos-arm64.tar.gz");
        let made = Command::new("/usr/bin/tar")
            .env("COPYFILE_DISABLE", "1")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(dir.path())
            .arg("bay-cli-1.2.3")
            .status()
            .unwrap();
        assert!(made.success());
        let sum = Command::new("/usr/bin/shasum")
            .args(["-a", "256"])
            .arg(&archive)
            .output()
            .unwrap();
        installer.environment.insert(
            "BAY_CLI_URL".to_owned(),
            format!("file://{}", archive.display()),
        );
        // A digest that isn't the archive's is refused.
        let refused = installer.run(|_| {});
        assert!(refused.error.unwrap().starts_with("checksum mismatch"));
        assert_eq!(installer.installed_version(), None);

        std::fs::write(installer.resources.join(DIGEST), &sum.stdout).unwrap();
        let mut steps = InstallState::default();
        assert!(steps.start());
        let result = installer.run(|line| steps.line(line));
        assert!(result.ok, "{result:?}");
        assert_eq!(steps.step.as_deref(), Some("link"));
        assert_eq!(installer.installed_version().as_deref(), Some("1.2.3"));
        let link = std::fs::read_link(dir.path().join("bin/bay")).unwrap();
        assert!(link.ends_with("cli/current/bin/bay"));
        assert!(
            !dir.path().join("home").exists(),
            "no shell profile is made"
        );
        // A command that isn't the installer's own stays.
        std::fs::remove_file(dir.path().join("bin/bay")).unwrap();
        symlink("/usr/bin/true", dir.path().join("bin/bay")).unwrap();
        let refused = installer.run(|_| {});
        assert!(refused.error.unwrap().contains("isn't this CLI's link"));
    }
}
