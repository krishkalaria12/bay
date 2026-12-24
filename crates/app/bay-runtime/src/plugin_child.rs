//! Trusted local tools, owned by one approved plugin generation. The allowlist controls
//! launch, not the executable's own authority. No shell expansion, inherited environment or cwd.
#[cfg(unix)]
#[path = "plugin_child/unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "plugin_child/windows.rs"]
mod platform;

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use bay_plugins::{
    capabilities::{CapabilityKind, Scope},
    lock,
    manifest::Manifest,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::plugin_resources::caught;

type Answer = Result<Value, String>;
const CHUNK: usize = 16 * 1024;
const LIMIT: usize = 4;

#[derive(Default)]
pub struct Processes(Mutex<Registry>);

#[derive(Default)]
struct Registry {
    stopped: bool,
    next: u64,
    tools: BTreeMap<u64, Option<Arc<Tool>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Launch {
    path: String,
    #[serde(default)]
    args: Vec<String>,
    pty: Option<Size>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Size {
    cols: u16,
    rows: u16,
}

impl Size {
    fn checked(self) -> Result<Self, String> {
        if !(1..=1000).contains(&self.cols) || !(1..=1000).contains(&self.rows) {
            return Err("Invalid terminal dimensions".into());
        }
        Ok(self)
    }
}

fn approved(manifest: &Manifest, path: &str) -> bool {
    manifest.capabilities.iter().flatten().any(|c| {
        c.kind == CapabilityKind::Processes
            && matches!(&c.scope, Scope::Executable {path:p,trusted:true} if p == path)
    })
}

impl Processes {
    pub fn count(&self) -> usize {
        lock(&self.0).tools.len()
    }
    pub(crate) fn diagnostics(&self) -> Vec<String> {
        lock(&self.0)
            .tools
            .iter()
            .map(|(id, tool)| {
                let Some(tool) = tool else {
                    return format!("Program #{id} · launching");
                };
                let mode = if tool.terminal.is_some() {
                    "terminal"
                } else {
                    "pipes"
                };
                let status = if lock(&tool.exit).is_some() {
                    "exited"
                } else {
                    "open"
                };
                format!("Program #{id} · PID {} · {mode} · {status}", tool.pid)
            })
            .collect()
    }
    pub fn stop(&self) {
        let mut state = lock(&self.0);
        state.stopped = true;
        for tool in std::mem::take(&mut state.tools).into_values().flatten() {
            tool.tree.kill();
        }
    }

    // Reserve before spawning. Never hold the registry across a potentially
    // slow executable lookup, a pipe operation or a wait. A panic in between
    // must still reach commit, which frees the slot.
    fn launch(&self, prepare: impl FnOnce() -> Result<Tool, String>) -> Answer {
        let id = {
            let mut state = lock(&self.0);
            if state.stopped || state.tools.len() >= LIMIT {
                return Err("Tool limit reached or plugin stopped".into());
            }
            state.next += 1;
            let id = state.next;
            state.tools.insert(id, None);
            id
        };
        self.commit(id, caught(prepare))
    }

    // The slot reservation alone never authorizes execution. Only publish
    // a launch after its readers, cancellation handles and reaper are ready.
    // stop() serializes with this single write (Unix) or resume (Windows).
    fn commit(&self, id: u64, prepared: Result<Tool, String>) -> Answer {
        let mut state = lock(&self.0);
        if let Ok(tool) = prepared
            && !state.stopped
            && let Some(slot @ None) = state.tools.get_mut(&id)
            && tool.tree.release().is_ok()
        {
            *slot = Some(Arc::new(tool));
            return Ok(json!({"id":id}));
        }
        state.tools.remove(&id);
        Err("Cannot start trusted tool".into())
    }

    pub fn call(&self, manifest: &Manifest, method: &str, args: Value) -> Answer {
        if method == "process.spawn" {
            let launch: Launch = serde_json::from_value(args).map_err(|_| "Invalid tool launch")?;
            if !approved(manifest, &launch.path) || !Path::new(&launch.path).is_absolute() {
                return Err("Trusted executable permission required".into());
            }
            if launch.args.len() > 128
                || launch.args.iter().map(String::len).sum::<usize>() > 32 * 1024
            {
                return Err("Too many tool arguments".into());
            }
            if let Some(size) = launch.pty {
                size.checked()?;
            }
            self.launch(|| Tool::prepare(launch).map_err(|e| e.to_string()))
        } else {
            let id = args["id"].as_u64().ok_or("Missing tool handle")?;
            let tool = lock(&self.0)
                .tools
                .get(&id)
                .and_then(Clone::clone)
                .ok_or("Unknown tool handle")?;
            if !approved(manifest, &tool.path) {
                return Err("Tool grant revoked".into());
            }
            match method {
                "process.read" => {
                    let output = lock(&tool.output);
                    return match output.recv_timeout(Duration::from_millis(20)) {
                        Ok((stream, data)) => {
                            Ok(json!({"stream":stream,"data":STANDARD.encode(data)}))
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => Ok(Value::Null),
                        Err(mpsc::RecvTimeoutError::Disconnected) => {
                            lock(&self.0).tools.remove(&id);
                            Ok(json!({"exit":*lock(&tool.exit)}))
                        }
                    };
                }
                "process.write" => {
                    let data = args["data"].as_str().ok_or("Expected base64 input")?;
                    if data.len() > CHUNK.div_ceil(3) * 4 {
                        return Err("Tool input exceeds 16 KiB".into());
                    }
                    let bytes = STANDARD.decode(data).map_err(|_| "Invalid base64 input")?;
                    if bytes.len() > CHUNK {
                        return Err("Tool input exceeds 16 KiB".into());
                    }
                    lock(&tool.input)
                        .as_ref()
                        .ok_or("Tool input closed")?
                        .try_send(bytes)
                        .map_err(|_| "Tool input full or closed")?;
                }
                "process.closeStdin" => {
                    if tool.terminal.is_some() {
                        return Err("A terminal cannot half-close stdin".into());
                    }
                    lock(&tool.input).take();
                }
                "process.kill" => {
                    tool.tree.kill();
                    lock(&self.0).tools.remove(&id);
                }
                "process.resize" => {
                    let size: Size =
                        serde_json::from_value(json!({"cols":args["cols"],"rows":args["rows"]}))
                            .map_err(|_| "Invalid terminal size")?;
                    tool.terminal
                        .as_ref()
                        .ok_or("Tool has no terminal")?
                        .resize(size.checked()?)
                        .map_err(|_| "Terminal resize failed")?;
                }
                _ => return Err("Unsupported tool operation".into()),
            }
            Ok(Value::Bool(true))
        }
    }
}

impl Drop for Processes {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Tool {
    pid: u32,
    path: String,
    tree: Arc<platform::Tree>,
    terminal: Option<platform::Terminal>,
    input: Mutex<Option<mpsc::SyncSender<Vec<u8>>>>,
    output: Mutex<mpsc::Receiver<(&'static str, Vec<u8>)>>,
    exit: Arc<Mutex<Option<i32>>>,
}

impl Drop for Tool {
    fn drop(&mut self) {
        self.tree.kill();
    }
}

struct Pipes {
    input: Box<dyn Write + Send>,
    output: Box<dyn Read + Send>,
    error: Option<Box<dyn Read + Send>>,
    terminal: Option<platform::Terminal>,
}

impl Pipes {
    fn take(child: &mut std::process::Child) -> Self {
        Self {
            input: Box::new(child.stdin.take().unwrap()),
            output: Box::new(child.stdout.take().unwrap()),
            error: Some(Box::new(child.stderr.take().unwrap())),
            terminal: None,
        }
    }
}

impl Tool {
    fn prepare(launch: Launch) -> std::io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let mut command = Command::new(&launch.path);
        command
            .args(launch.args)
            .env_clear()
            .current_dir(dir.path());
        let (mut child, tree, pipes) = platform::spawn(command, launch.pty)?;
        let (send, recv) = mpsc::sync_channel::<Vec<u8>>(4);
        let (events, output) = mpsc::sync_channel(8);
        let tool = Self {
            pid: child.id(),
            path: launch.path,
            tree: Arc::new(tree),
            terminal: pipes.terminal,
            input: Mutex::new(Some(send)),
            output: Mutex::new(output),
            exit: Arc::default(),
        };
        let tree = tool.tree.clone();
        let status = tool.exit.clone();
        let guard = events.clone();
        // Keep the channel open through wait. Readers drain all bytes before exit.
        let child_slot = Arc::new(Mutex::new(Some(child)));
        let slot = child_slot.clone();
        if let Err(e) = thread::Builder::new()
            .name("plugin-tool-wait".into())
            .spawn(move || {
                let mut child = lock(&slot).take().unwrap();
                *lock(&status) = tree.wait(&mut child);
                drop(guard);
                drop(dir);
            })
        {
            tool.tree.kill();
            child = lock(&child_slot).take().unwrap();
            let _ = child.wait();
            return Err(e);
        }
        thread::Builder::new()
            .name("plugin-tool-input".into())
            .spawn(move || {
                let mut input = pipes.input;
                for data in recv {
                    if input.write_all(&data).is_err() {
                        break;
                    }
                }
            })?;
        for (name, stream) in [("stdout", Some(pipes.output)), ("stderr", pipes.error)] {
            let Some(mut stream) = stream else { continue };
            let tx = events.clone();
            thread::Builder::new()
                .name("plugin-tool-output".into())
                .spawn(move || {
                    let mut buf = [0; CHUNK];
                    loop {
                        match stream.read(&mut buf) {
                            Ok(0) => break,
                            Ok(n) => {
                                if tx.send((name, buf[..n].to_vec())).is_err() {
                                    break;
                                }
                            }
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(_) => break,
                        }
                    }
                })?;
        }
        Ok(tool)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::plugin_resources::tests::{assert_exits, poison};
    use std::time::Instant;

    fn manifest() -> Manifest {
        bay_plugins::manifest::check(&json!({
            "manifestVersion":2,"apiVersion":1,"id":"local-tool","name":"Local tool","version":"1.0.0",
            "capabilities":[{"kind":"processes","scope":{"type":"executable","trusted":true,"path":"/bin/sh"}}],
        }).to_string()).unwrap()
    }

    fn launch(p: &Processes, script: &str) -> Value {
        p.call(
            &manifest(),
            "process.spawn",
            json!({"path":"/bin/sh","args":["-c",script]}),
        )
        .unwrap()
    }

    fn read(p: &Processes, id: &Value) -> Value {
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let event = p.call(&manifest(), "process.read", id.clone()).unwrap();
            if !event.is_null() {
                return event;
            }
            assert!(Instant::now() < deadline, "Timed out waiting for tool");
        }
    }

    #[test]
    fn streams_binary_input_and_both_outputs_before_exit() {
        let p = Processes::default();
        let id = launch(&p, "/bin/cat; printf err >&2; exit 27");
        let rows = p.diagnostics();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].contains("PID ") && rows[0].contains("pipes"));
        assert!(!rows[0].contains("/bin") && !rows[0].contains("printf"));
        p.call(
            &manifest(),
            "process.write",
            json!({"id":id["id"],"data":STANDARD.encode([0,255,254])}),
        )
        .unwrap();
        p.call(&manifest(), "process.closeStdin", id.clone())
            .unwrap();
        let mut output = [read(&p, &id), read(&p, &id)];
        output.sort_by_key(|e| e["stream"].as_str().unwrap().to_owned());
        assert_eq!(
            output[0],
            json!({"stream":"stderr","data":STANDARD.encode(b"err")})
        );
        assert_eq!(
            output[1],
            json!({"stream":"stdout","data":STANDARD.encode([0,255,254])})
        );
        assert_eq!(read(&p, &id), json!({"exit":27}));
        assert_eq!(p.count(), 0);
        assert!(p.diagnostics().is_empty());
        assert!(p.call(&manifest(), "process.read", id).is_err());
    }

    #[test]
    fn denies_missing_grant_invalid_size_stale_handles_and_excess_capacity() {
        let p = Processes::default();
        for path in ["/bin/cat", "sh", "/bin/../bin/sh"] {
            assert!(
                p.call(&manifest(), "process.spawn", json!({"path":path}))
                    .is_err()
            );
        }
        assert!(
            p.call(
                &manifest(),
                "process.spawn",
                json!({"path":"/bin/sh","pty":{"cols":0,"rows":70}})
            )
            .is_err()
        );
        let ids: Vec<_> = (0..LIMIT).map(|_| launch(&p, "read x")).collect();
        assert!(
            p.call(&manifest(), "process.spawn", json!({"path":"/bin/sh"}))
                .is_err()
        );
        assert!(
            p.call(
                &manifest(),
                "process.write",
                json!({"id":ids[0]["id"],"data":STANDARD.encode(vec![0;CHUNK+1])})
            )
            .is_err()
        );
        p.call(&manifest(), "process.kill", ids[0].clone()).unwrap();
        assert!(p.call(&manifest(), "process.kill", ids[0].clone()).is_err());
        p.stop();
        assert_eq!(p.count(), 0);
        assert!(
            p.call(&manifest(), "process.spawn", json!({"path":"/bin/sh"}))
                .is_err()
        );
    }

    #[test]
    fn stop_kills_descendants_and_closes_their_pipes() {
        let p = Processes::default();
        let id = launch(&p, "/bin/sleep 30 & echo $!; wait");
        let event = read(&p, &id);
        let pid = String::from_utf8(STANDARD.decode(event["data"].as_str().unwrap()).unwrap())
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        let tool = p.0.lock().unwrap().tools[&id["id"].as_u64().unwrap()]
            .clone()
            .unwrap();
        // SAFETY: signal zero only tests PID existence.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        p.stop();
        assert!(matches!(
            tool.output
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
    }

    #[test]
    fn panics_under_every_lock_leave_tools_usable_and_stoppable() {
        let p = Processes::default();
        let id = launch(&p, "/bin/cat; exec /bin/sleep 30");
        let tool = lock(&p.0).tools[&1].clone().unwrap();
        poison(&p.0);
        poison(&tool.input);
        poison(&tool.output);
        poison(&tool.exit);
        poison(&tool.tree.leader);
        assert_eq!(p.count(), 1);
        assert!(p.diagnostics()[0].ends_with("open"));
        let data = STANDARD.encode(b"still here");
        p.call(
            &manifest(),
            "process.write",
            json!({"id":id["id"],"data":data}),
        )
        .unwrap();
        assert_eq!(read(&p, &id), json!({"stream":"stdout","data":data}));
        let other = launch(&p, "exit 5");
        assert_eq!(read(&p, &other), json!({"exit":5}));
        assert_eq!(p.count(), 1);
        p.stop();
        assert_eq!(p.count(), 0);
        assert_exits(tool.pid);
        assert!(
            p.call(&manifest(), "process.spawn", json!({"path":"/bin/sh"}))
                .is_err()
        );
    }

    #[test]
    fn a_panic_while_launching_frees_the_slot() {
        let p = Processes::default();
        for _ in 0..=LIMIT {
            let error = p.launch(|| panic!("while launching")).unwrap_err();
            assert_eq!(error, "Cannot start trusted tool");
        }
        assert_eq!(p.count(), 0);
        let id = launch(&p, "exit 6");
        assert_eq!(read(&p, &id), json!({"exit":6}));
    }

    #[test]
    fn completed_leader_cannot_leave_descendants_holding_output_open() {
        let p = Processes::default();
        let id = launch(&p, "/bin/sleep 30 & exit 3");
        assert_eq!(read(&p, &id), json!({"exit":3}));
    }

    #[test]
    fn backpressure_does_not_block_stop() {
        let p = Processes::default();
        let id = launch(
            &p,
            "while :; do printf 1234567890123456789012345678901234567890; done",
        );
        let output = read(&p, &id);
        assert_eq!(output["stream"], "stdout");
        // This tool never reads stdin. Both its input pipe and bounded write
        // queue must eventually fill even if its output stream is stalled.
        let chunk = json!({"id":id["id"],"data":STANDARD.encode([0;CHUNK])});
        assert!((0..128).any(|_| p.call(&manifest(), "process.write", chunk.clone()).is_err()));
        p.stop();
        assert_eq!(p.count(), 0);
    }

    #[test]
    fn stopping_during_preparation_never_executes_the_program() {
        for pty in [None, Some(Size { cols: 80, rows: 24 })] {
            let processes = Processes::default();
            processes.0.lock().unwrap().tools.insert(1, None);
            let tool = Tool::prepare(Launch {
                path: "/bin/sh".into(),
                args: vec!["-c".into(), "echo started".into()],
                pty,
            })
            .unwrap();
            let exit = tool.exit.clone();
            assert!(matches!(
                tool.output
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            processes.stop();
            assert!(processes.commit(1, Ok(tool)).is_err());
            assert_eq!(processes.count(), 0);
            assert!(exit.lock().unwrap().is_none());
        }
    }

    #[test]
    fn watchdog_preserves_literal_arguments() {
        let p = Processes::default();
        let literal = "spaces \" quotes \n $HOME $() * ; #";
        let id = p
            .call(
                &manifest(),
                "process.spawn",
                json!({"path":"/bin/sh",
            "args":["-c",r#"printf '%s' "$1""#,"test",literal]}),
            )
            .unwrap();
        assert_eq!(read(&p, &id)["data"], STANDARD.encode(literal));
        assert_eq!(read(&p, &id), json!({"exit":0}));
    }

    #[test]
    fn abrupt_parent_death_closes_descendant_fds() {
        use std::{
            ffi::CString,
            fs::OpenOptions,
            os::unix::{fs::OpenOptionsExt, process::ExitStatusExt},
        };

        const FIFO: &str = "BAY_TEST_TOOL_WATCHDOG_FIFO";
        if let Some(path) = std::env::var_os(FIFO) {
            // Only the re-executed test helper enters here. Ignore terminal
            // hangup so the PTY case also depends on the actual watchdog.
            let p = Processes::default();
            let id=p.call(&manifest(),"process.spawn",json!({"path":"/bin/sh",
                "args":["-c",r#"trap '' HUP; exec 4>"$1"; /bin/sleep 8 & printf x >&4; echo ready; wait"#,"test",path.to_str().unwrap()],
                "pty":std::env::var_os("BAY_TEST_TOOL_WATCHDOG_PTY").map(|_| json!({"cols":80,"rows":24}))
            })).unwrap();
            assert_eq!(read(&p, &id)["stream"], "stdout");
            // SAFETY: only signal this isolated helper, skipping destructors.
            unsafe {
                libc::raise(libc::SIGKILL);
            }
            unreachable!();
        }
        for pty in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("liveness");
            let name = CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: name is a NUL-terminated path in a fresh directory.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            let mut reader = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&path)
                .unwrap();
            let mut helper = Command::new(std::env::current_exe().unwrap());
            helper
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(FIFO, &path);
            if pty {
                helper.env("BAY_TEST_TOOL_WATCHDOG_PTY", "1");
            }
            assert_eq!(helper.status().unwrap().signal(), Some(libc::SIGKILL));
            let mut byte = [0];
            reader.read_exact(&mut byte).unwrap();
            assert_eq!(byte, [b'x']);
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                match reader.read(&mut byte) {
                    Ok(0) => break,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    other => {
                        panic!("Descendants still hold their FIFO after parent death: {other:?}")
                    }
                }
            }
        }
    }

    #[test]
    fn terminal_resize_changes_the_childs_window_size() {
        let p = Processes::default();
        let id=p.call(&manifest(),"process.spawn",json!({"path":"/bin/sh","args":["-c","read x; /bin/stty size"],"pty":{"cols":80,"rows":25}})).unwrap();
        p.call(
            &manifest(),
            "process.resize",
            json!({"id":id["id"],"cols":101,"rows":41}),
        )
        .unwrap();
        p.call(
            &manifest(),
            "process.write",
            json!({"id":id["id"],"data":STANDARD.encode(b"ok\n")}),
        )
        .unwrap();
        let mut text = Vec::new();
        loop {
            let event = read(&p, &id);
            if let Some(data) = event["data"].as_str() {
                text.extend(STANDARD.decode(data).unwrap());
            } else {
                assert_eq!(event, json!({"exit":0}));
                break;
            }
        }
        assert!(String::from_utf8_lossy(&text).contains("41 101"));
    }
}
