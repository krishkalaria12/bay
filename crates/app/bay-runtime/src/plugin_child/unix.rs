use super::{Pipes, Size};
use bay_plugins::lock;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// Keep the leader unreaped until its group is dead. This prevents a late kill
/// from targeting a new process that happened to reuse the same PID.
pub(super) struct Tree {
    pub(super) leader: Mutex<Option<libc::pid_t>>,
    // This parent is the only writer. Even SIGKILL closes its descriptor.
    liveness: io::PipeWriter,
}

impl Tree {
    pub(super) fn release(&self) -> io::Result<()> {
        // This is the only byte ever sent on a fresh, empty pipe.
        (&self.liveness).write_all(b"\n")
    }

    pub(super) fn kill(&self) {
        let mut group = lock(&self.leader);
        if let Some(pid) = group.take() {
            // SAFETY: spawn sets up a dedicated child process group or session.
            unsafe {
                libc::killpg(pid, libc::SIGKILL);
            }
        }
    }

    pub(super) fn wait(&self, child: &mut Child) -> Option<i32> {
        loop {
            // SAFETY: waitid initializes info. WNOWAIT keeps the PID reserved until wait.
            let result = unsafe {
                let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::uninit();
                libc::waitid(
                    libc::P_PID,
                    child.id(),
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if result == 0 {
                break;
            }
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if error.raw_os_error() == Some(libc::ECHILD) {
                lock(&self.leader).take();
                return None;
            }
            break;
        }
        self.kill();
        child.wait().ok()?.code()
    }
}

pub(super) struct Terminal(File);

impl Terminal {
    pub(super) fn resize(&self, size: Size) -> io::Result<()> {
        let window = libc::winsize {
            ws_row: size.rows,
            ws_col: size.cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: the file is the live PTY master and window is a winsize.
        if unsafe { libc::ioctl(self.0.as_raw_fd(), libc::TIOCSWINSZ, &window) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

fn terminal(command: &mut Command, size: Size) -> io::Result<Pipes> {
    let mut master = -1;
    let mut slave = -1;
    // SAFETY: openpty returns two owned descriptors on success. Optional
    // attributes are omitted; set dimensions before starting the child.
    let (master, slave) = unsafe {
        if libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }
        (File::from_raw_fd(master), File::from_raw_fd(slave))
    };
    for fd in [&master, &slave] {
        // SAFETY: the file owns a valid descriptor.
        if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    command
        .stdin(slave.try_clone()?)
        .stdout(slave.try_clone()?)
        .stderr(slave);
    // SAFETY: no allocation or locks between fork and exec. The slave has
    // already been installed as stdin by std::process.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let terminal = Terminal(master);
    terminal.resize(size)?;
    Ok(Pipes {
        input: Box::new(terminal.0.try_clone()?),
        output: Box::new(terminal.0.try_clone()?),
        error: None,
        terminal: Some(terminal),
    })
}

// The watcher runs in the new group, with no tool streams. On parent EOF it
// signals its *own* group, whose number cannot be recycled while it is a member.
// No path or argument is interpolated into the script. The exact executable
// replaces the group leader so its exit status and descriptors are preserved.
const WATCH: &str = r#"
    IFS= read -r go <&3 || exit 1
    (read -r line; kill -KILL 0) <&3 3<&- >/dev/null 2>&1 &
    exec 3<&-
    exec "$@"
"#;

pub(super) fn spawn(tool: Command, size: Option<Size>) -> io::Result<(Child, Tree, Pipes)> {
    let (reader, writer) = io::pipe()?;
    let mut command = Command::new("/bin/sh");
    command
        .env_clear()
        .current_dir(tool.get_current_dir().unwrap())
        .args(["-c", WATCH, "bay-tool"])
        .arg(tool.get_program())
        .args(tool.get_args());
    // SAFETY: this descriptor belongs to the closure and the change applies
    // only to the child. Its write end remains close-on-exec.
    unsafe {
        command.pre_exec(move || {
            let fd = reader.as_raw_fd();
            // Stdio has already been mapped. The shell closes descriptor 3 in
            // both branches before executing any trusted tool code.
            if libc::dup2(fd, 3) == -1 || libc::fcntl(3, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let pipes = if let Some(size) = size {
        Some(terminal(&mut command, size)?)
    } else {
        command
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        None
    };
    let mut child = command.spawn()?;
    let pipes = pipes.unwrap_or_else(|| Pipes::take(&mut child));
    let tree = Tree {
        leader: Mutex::new(Some(child.id() as libc::pid_t)),
        liveness: writer,
    };
    Ok((child, tree, pipes))
}
