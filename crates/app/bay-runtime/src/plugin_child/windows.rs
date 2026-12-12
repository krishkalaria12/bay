//! The process must be assigned to our kill-on-close job before its first
//! instruction. If a nested job is not allowed, fail without running the tool.
use super::{Pipes, Size};
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::{Diagnostics::ToolHelp::*, JobObjects::*, Threading::*};

pub(super) struct Tree {
    job: OwnedHandle,
    primary: OwnedHandle,
}

impl Tree {
    pub(super) fn release(&self) -> io::Result<()> {
        // SAFETY: the child was created suspended and assigned to our job.
        // The open primary thread handle pins its identity until release.
        if unsafe { ResumeThread(self.primary.as_raw_handle()) } != 1 {
            return Err(io::Error::other("Could not resume tool thread"));
        }
        Ok(())
    }

    pub(super) fn kill(&self) {
        // SAFETY: this handle belongs to a private job created below.
        unsafe {
            TerminateJobObject(self.job.as_raw_handle(), 1);
        }
    }

    pub(super) fn wait(&self, child: &mut Child) -> Option<i32> {
        let status = child.wait();
        self.kill();
        status.ok()?.code()
    }
}

pub(super) enum Terminal {}
impl Terminal {
    pub(super) fn resize(&self, _: Size) -> io::Result<()> {
        match *self {}
    }
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: only fresh handles from Create*/OpenThread reach this function.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn assign(child: &Child, job: &OwnedHandle) -> io::Result<OwnedHandle> {
    // std::process retains the process handle, but closes the primary thread
    // handle. A newly created suspended process has exactly one thread.
    // SAFETY: owned handles stay live, and the snapshot writes into an
    // initialized THREADENTRY32 with the ABI-required size.
    unsafe {
        if AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) == 0 {
            return Err(io::Error::last_os_error());
        }
        let snapshot = owned(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0))?;
        let mut info = THREADENTRY32 {
            dwSize: size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut ok = Thread32First(snapshot.as_raw_handle(), &mut info);
        while ok != 0 {
            if info.th32OwnerProcessID == child.id() {
                let thread = owned(OpenThread(
                    THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION,
                    0,
                    info.th32ThreadID,
                ))?;
                if GetProcessIdOfThread(thread.as_raw_handle()) != child.id() {
                    return Err(io::Error::last_os_error());
                }
                return Ok(thread);
            }
            ok = Thread32Next(snapshot.as_raw_handle(), &mut info);
        }
    }
    Err(io::Error::other("Missing tool thread"))
}

pub(super) fn spawn(mut command: Command, size: Option<Size>) -> io::Result<(Child, Tree, Pipes)> {
    if size.is_some() {
        return Err(io::Error::other("ConPTY unavailable"));
    }
    // Never implicitly launch cmd.exe for script files.
    if !std::path::Path::new(command.get_program())
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err(io::Error::other("Expected an executable"));
    }
    // SAFETY: unnamed, non-inheritable job. The limit structure matches
    // JobObjectExtendedLimitInformation and lives through the call.
    let job = unsafe {
        let job = owned(CreateJobObjectW(std::ptr::null(), std::ptr::null()))?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        job
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW)
        .spawn()?;
    let primary = match assign(&child, &job) {
        Ok(primary) => primary,
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };
    let pipes = Pipes::take(&mut child);
    Ok((child, Tree { job, primary }, pipes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspended_child_is_resumed_inside_its_job() {
        let path = std::env::var_os("ComSpec").expect("Windows command interpreter");
        let mut command = Command::new(path);
        command.args(["/d", "/c", "exit 27"]);
        let (mut child, tree, _pipes) = spawn(command, None).unwrap();
        tree.release().unwrap();
        assert_eq!(tree.wait(&mut child), Some(27));
    }

    #[test]
    fn stopping_before_release_terminates_the_suspended_child() {
        let path = std::env::var_os("ComSpec").expect("Windows command interpreter");
        let mut command = Command::new(path);
        command.args(["/d", "/c", "exit 27"]);
        let (mut child, tree, _pipes) = spawn(command, None).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        tree.kill();
        assert_eq!(tree.wait(&mut child), Some(1));
    }

    #[test]
    fn job_termination_unblocks_a_child_waiting_on_input() {
        let path = std::env::var_os("ComSpec").expect("Windows command interpreter");
        let mut command = Command::new(path);
        command.args(["/d", "/c", "set /p line="]);
        let (mut child, tree, _pipes) = spawn(command, None).unwrap();
        tree.release().unwrap();
        tree.kill();
        assert_eq!(tree.wait(&mut child), Some(1));
    }
}
