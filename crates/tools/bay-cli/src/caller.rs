//! Fast (<1 ms) process-ancestry caller attribution for Bay's floating Control Pill.
//!
//! Walks ancestor processes once to identify known coding agents or the outermost `.app` bundle
//! hosting the terminal/editor. Attribution is strictly display-only.

#[cfg(any(target_os = "macos", target_os = "linux", test))]
use std::path::Path;

use serde::{Deserialize, Serialize};

#[cfg(any(target_os = "macos", target_os = "linux"))]
const MAX_ANCESTOR_HOPS: usize = 16;

#[cfg(any(target_os = "macos", target_os = "linux", test))]
const KNOWN_AGENTS: &[(&str, &str)] = &[
    ("claude-code", "Claude Code"),
    ("claude", "Claude Code"),
    ("codex", "Codex"),
    ("cursor-agent", "Cursor Agent"),
    ("cursor", "Cursor"),
    ("gemini", "Gemini CLI"),
    ("opencode", "OpenCode"),
    ("aider", "Aider"),
    ("amp", "Amp"),
    ("goose", "Goose"),
    ("crush", "Crush"),
    ("droid", "Droid"),
    ("qwen", "Qwen Code"),
    ("copilot", "Copilot CLI"),
    ("kiro", "Kiro"),
    ("cline", "Cline"),
];

#[cfg(any(target_os = "macos", target_os = "linux", test))]
const SCRIPT_INTERPRETERS: &[&str] =
    &["node", "nodejs", "bun", "deno", "python", "python3", "ruby"];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallerPayload {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
}

/// Detects the calling coding agent or parent `.app` bundle from the current process ancestry.
pub fn detect_caller() -> CallerPayload {
    #[cfg(target_os = "macos")]
    {
        macos::detect()
    }
    #[cfg(target_os = "linux")]
    {
        linux::detect()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        CallerPayload {
            name: "The bay command".to_owned(),
            app: None,
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn match_agent(exe: &str, argv: &[String]) -> Option<&'static str> {
    if let Some(stem) = file_stem_lower(exe)
        && let Some(label) = lookup_agent(&stem)
    {
        return Some(label);
    }
    if let Some(arg0) = argv.first()
        && let Some(stem) = file_stem_lower(arg0)
        && let Some(label) = lookup_agent(&stem)
    {
        return Some(label);
    }
    let is_interpreter = file_stem_lower(exe).is_some_and(|s| {
        SCRIPT_INTERPRETERS
            .iter()
            .any(|&interp| s == interp || s.starts_with("python"))
    });
    if is_interpreter {
        for arg in argv.iter().skip(1).take(3) {
            if arg.starts_with('-') {
                continue;
            }
            if let Some(stem) = file_stem_lower(arg)
                && let Some(label) = lookup_agent(&stem)
            {
                return Some(label);
            }
            for segment in Path::new(arg).components() {
                if let Some(text) = segment.as_os_str().to_str()
                    && let Some(label) = lookup_agent(&text.to_ascii_lowercase())
                {
                    return Some(label);
                }
            }
            break;
        }
    }
    None
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn lookup_agent(stem: &str) -> Option<&'static str> {
    KNOWN_AGENTS
        .iter()
        .find(|(id, _)| *id == stem)
        .map(|(_, label)| *label)
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn file_stem_lower(path: &str) -> Option<String> {
    let name = Path::new(path).file_name()?.to_str()?;
    let stem = name
        .strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".js"))
        .or_else(|| name.strip_suffix(".mjs"))
        .or_else(|| name.strip_suffix(".cjs"))
        .or_else(|| name.strip_suffix(".ts"))
        .unwrap_or(name);
    (!stem.is_empty()).then(|| stem.to_ascii_lowercase())
}

#[cfg(target_os = "macos")]
fn outermost_app_bundle(path: &str) -> Option<(String, String)> {
    let mut built = String::new();
    for part in path.split('/').skip(1) {
        if part.is_empty() {
            continue;
        }
        built.push('/');
        built.push_str(part);
        if let Some(name) = part.strip_suffix(".app")
            && !name.is_empty()
        {
            return Some((name.to_owned(), built));
        }
    }
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    const PROC_PIDTBSDINFO: libc::c_int = 3;

    #[repr(C)]
    struct ProcBsdInfo {
        pbi_flags: u32,
        pbi_status: u32,
        pbi_xstatus: u32,
        pbi_pid: u32,
        pbi_ppid: u32,
        _rest: [u8; 116],
    }

    unsafe extern "C" {
        fn proc_pidinfo(
            pid: libc::c_int,
            flavor: libc::c_int,
            arg: u64,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
        fn proc_pidpath(
            pid: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: u32,
        ) -> libc::c_int;
    }

    pub(super) fn detect() -> CallerPayload {
        let mut pid = std::process::id();
        let mut app_match: Option<(String, String)> = None;

        for _ in 0..MAX_ANCESTOR_HOPS {
            let Some(ppid) = parent_pid(pid) else {
                break;
            };
            if ppid <= 1 || ppid == pid {
                break;
            }
            pid = ppid;
            let exe = pid_path(pid).unwrap_or_default();
            let argv = pid_args(pid);
            if let Some(agent) = match_agent(&exe, &argv) {
                let app = app_match
                    .or_else(|| outermost_app_bundle(&exe))
                    .map(|(_, bundle)| bundle);
                return CallerPayload {
                    name: agent.to_owned(),
                    app,
                };
            }
            if app_match.is_none()
                && let Some(found) = outermost_app_bundle(&exe)
            {
                app_match = Some(found);
            }
        }

        if let Some((name, bundle)) = app_match {
            CallerPayload {
                name,
                app: Some(bundle),
            }
        } else {
            CallerPayload {
                name: "The bay command".to_owned(),
                app: None,
            }
        }
    }

    fn parent_pid(pid: u32) -> Option<u32> {
        let mut info = std::mem::MaybeUninit::<ProcBsdInfo>::zeroed();
        // SAFETY: `info` has size `size_of::<ProcBsdInfo>()` matching `PROC_PIDTBSDINFO`.
        let rc = unsafe {
            proc_pidinfo(
                pid as libc::c_int,
                PROC_PIDTBSDINFO,
                0,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<ProcBsdInfo>() as libc::c_int,
            )
        };
        if rc <= 0 {
            return None;
        }
        // SAFETY: `proc_pidinfo` initialized `ProcBsdInfo`.
        let info = unsafe { info.assume_init() };
        Some(info.pbi_ppid)
    }

    fn pid_path(pid: u32) -> Option<String> {
        let mut buf = [0u8; 4096];
        // SAFETY: `buf` is a writable stack buffer of length `buf.len()`.
        let len = unsafe {
            proc_pidpath(
                pid as libc::c_int,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
            )
        };
        if len <= 0 {
            return None;
        }
        std::str::from_utf8(&buf[..len as usize])
            .ok()
            .map(str::to_owned)
    }

    fn pid_args(pid: u32) -> Vec<String> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        let mut buf = vec![0u8; 8192];
        let mut size = buf.len();
        // SAFETY: `mib` has 3 valid entries and `buf` is writable for `size` bytes.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buf.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 || size < 4 {
            return Vec::new();
        }
        let data = &buf[..size];
        let argc = i32::from_ne_bytes([data[0], data[1], data[2], data[3]]).clamp(0, 6) as usize;
        let mut pos = 4;
        // Skip exec_path (NUL-terminated) and any trailing NUL padding before argv[0].
        while pos < data.len() && data[pos] != 0 {
            pos += 1;
        }
        while pos < data.len() && data[pos] == 0 {
            pos += 1;
        }
        let mut args = Vec::with_capacity(argc);
        for _ in 0..argc {
            if pos >= data.len() {
                break;
            }
            let start = pos;
            while pos < data.len() && data[pos] != 0 {
                pos += 1;
            }
            if let Ok(text) = std::str::from_utf8(&data[start..pos]) {
                args.push(text.to_owned());
            }
            pos += 1;
        }
        args
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    pub(super) fn detect() -> CallerPayload {
        let mut pid = std::process::id();
        for _ in 0..MAX_ANCESTOR_HOPS {
            let Some(ppid) = parent_pid(pid) else {
                break;
            };
            if ppid <= 1 || ppid == pid {
                break;
            }
            pid = ppid;
            let exe = std::fs::read_link(format!("/proc/{pid}/exe"))
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let argv = std::fs::read(format!("/proc/{pid}/cmdline"))
                .ok()
                .map(|raw| {
                    raw.split(|&b| b == 0)
                        .take(4)
                        .filter(|s| !s.is_empty())
                        .map(|s| String::from_utf8_lossy(s).into_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if let Some(agent) = match_agent(&exe, &argv) {
                return CallerPayload {
                    name: agent.to_owned(),
                    app: None,
                };
            }
        }
        CallerPayload {
            name: "The bay command".to_owned(),
            app: None,
        }
    }

    fn parent_pid(pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let after_comm = stat.rsplit_once(')')?.1;
        after_comm.split_whitespace().nth(1)?.parse::<u32>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_known_agents_directly_and_through_interpreters() {
        assert_eq!(
            match_agent("/usr/local/bin/claude", &[]),
            Some("Claude Code")
        );
        assert_eq!(
            match_agent(
                "/opt/homebrew/bin/node",
                &[
                    "node".to_owned(),
                    "/usr/local/lib/node_modules/@openai/codex/bin/codex.js".to_owned()
                ]
            ),
            Some("Codex")
        );
        assert_eq!(match_agent("/bin/zsh", &["-zsh".to_owned()]), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn extracts_outermost_app_bundle() {
        assert_eq!(
            outermost_app_bundle(
                "/Applications/Visual Studio Code.app/Contents/Frameworks/Code Helper.app/Contents/MacOS/Code Helper"
            ),
            Some((
                "Visual Studio Code".to_owned(),
                "/Applications/Visual Studio Code.app".to_owned()
            ))
        );
    }
}
