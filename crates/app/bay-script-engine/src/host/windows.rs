//! Windows must create the process inside its sandbox. Both supervisors use
//! this launcher, and both child entry points verify the policy before any JS.
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, PipeReader, PipeWriter};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, HANDLE_FLAG_INHERIT, LocalFree, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Globalization::lstrlenW;
use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, GetAppContainerFolderPath,
};
use windows_sys::Win32::Security::{
    FreeSid, GetTokenInformation, PSID, SECURITY_CAPABILITIES, TOKEN_GROUPS, TOKEN_QUERY,
    TokenCapabilities, TokenIsAppContainer,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess,
    GetProcessMitigationPolicy, INFINITE, InitializeProcThreadAttributeList, OpenProcessToken,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ProcessChildProcessPolicy,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;

pub enum Mode {
    Plugin,
    Scratch,
}

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Reject direct invocation of the internal flags outside the sandbox.
pub(super) fn verify() -> io::Result<()> {
    let mut token = null_mut();
    let mut container = 0u32;
    let mut capabilities = TOKEN_GROUPS::default();
    let mut policy = 0u32;
    let mut len = 0;
    // SAFETY: the process pseudo-handle is borrowed. OpenProcessToken gives us
    // one owned handle. Each output matches the queried class and buffer size.
    unsafe {
        let process = GetCurrentProcess();
        check(OpenProcessToken(process, TOKEN_QUERY, &mut token))?;
        let token = OwnedHandle::from_raw_handle(token);
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&raw mut container).cast(),
            size_of_val(&container) as u32,
            &mut len,
        ))?;
        // An empty list fits in TOKEN_GROUPS. A larger result fails closed.
        check(GetTokenInformation(
            token.as_raw_handle(),
            TokenCapabilities,
            (&raw mut capabilities).cast(),
            size_of_val(&capabilities) as u32,
            &mut len,
        ))?;
        check(GetProcessMitigationPolicy(
            process,
            ProcessChildProcessPolicy,
            (&raw mut policy).cast(),
            size_of_val(&policy),
        ))?;
    }
    // PROCESS_MITIGATION_CHILD_PROCESS_POLICY must have only NoChildProcessCreation.
    if container == 0 || capabilities.GroupCount != 0 || policy != 1 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

struct Profile(Vec<u16>);
struct Sid(PSID);

impl Profile {
    fn create() -> io::Result<(Self, Sid)> {
        // Never reuse a profile across plugins, workers or generations. Its
        // private files and registry keys would otherwise form a shared store.
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| io::Error::other("plugin sandbox entropy"))?;
        let name: Vec<u16> = format!("Bay.Plugin.{:032x}\0", u128::from_le_bytes(nonce))
            .encode_utf16()
            .collect();
        let mut sid = null_mut();
        // SAFETY: all strings are terminated, and there are zero capabilities.
        let hr = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        if hr < 0 {
            return Err(io::Error::other(format!(
                "could not create plugin sandbox ({hr:#x})"
            )));
        }
        Ok((Self(name), Sid(sid)))
    }
}

impl Sid {
    fn folder(&self) -> io::Result<PathBuf> {
        let mut string = null_mut();
        let mut folder = null_mut();
        // SAFETY: the SID is live, the APIs return terminated UTF-16, and
        // each allocation is freed by its corresponding allocator.
        unsafe {
            check(ConvertSidToStringSidW(self.0, &mut string))?;
            let hr = GetAppContainerFolderPath(string, &mut folder);
            LocalFree(string.cast());
            if hr < 0 {
                return Err(io::Error::other(format!(
                    "could not locate plugin sandbox ({hr:#x})"
                )));
            }
            let path = OsString::from_wide(std::slice::from_raw_parts(
                folder,
                lstrlenW(folder) as usize,
            ));
            CoTaskMemFree(folder.cast());
            Ok(path.into())
        }
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: only profiles created successfully by this launch are owned.
        unsafe {
            if DeleteAppContainerProfile(self.0.as_ptr()) < 0 {
                // Windows recommends a second call after partial deletion.
                DeleteAppContainerProfile(self.0.as_ptr());
            }
        }
    }
}

impl Drop for Sid {
    fn drop(&mut self) {
        // SAFETY: CreateAppContainerProfile transfers ownership to the caller.
        unsafe { FreeSid(self.0) };
    }
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: the documented null-buffer size query fails and sets bytes.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: aligned storage covers the returned size and never resizes.
        check(unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
        })?;
        Ok(Self(storage))
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: only initialized lists reach Drop, before freeing the buffer.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

/// Dropping the supervisor must also terminate a host blocked on protocol I/O.
pub struct Child {
    process: OwnedHandle,
    pid: u32,
    _profile: Profile,
}

impl Child {
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Give the CLI's blocking pool a separate wait handle so cancellation
    /// still drops the child immediately, even during the final wait.
    pub fn waiter(
        &self,
    ) -> io::Result<impl FnOnce() -> io::Result<ExitStatus> + Send + 'static + use<>> {
        let handle = self.process.try_clone()?;
        Ok(move || {
            let mut code = 0;
            // SAFETY: the cloned handle remains live through both calls.
            unsafe {
                if WaitForSingleObject(handle.as_raw_handle(), INFINITE) != WAIT_OBJECT_0 {
                    return Err(io::Error::last_os_error());
                }
                check(GetExitCodeProcess(handle.as_raw_handle(), &mut code))?;
            }
            Ok(ExitStatus::from_raw(code))
        })
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        // SAFETY: owned process handle, never a recycled PID. Wait for the
        // asynchronous termination before deleting this child's profile.
        unsafe {
            let process = self.process.as_raw_handle();
            TerminateProcess(process, 1);
            WaitForSingleObject(process, INFINITE);
        }
    }
}

/// The pipes keep their own types: `ChildStdin` waits for asynchronous writes, which
/// never complete on these synchronous handles.
pub fn spawn(exe: &Path, mode: Mode) -> io::Result<(Child, PipeWriter, PipeReader)> {
    let flag = match mode {
        Mode::Plugin => "--internal-plugin-host",
        Mode::Scratch => "--internal-plugin-test-host",
    };
    launch(exe, flag)
}

fn wide(path: &Path) -> io::Result<Vec<u16>> {
    let mut value: Vec<_> = path.as_os_str().encode_wide().collect();
    if !path.is_absolute() || value.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    value.push(0);
    Ok(value)
}

fn launch(exe: &Path, args: &str) -> io::Result<(Child, PipeWriter, PipeReader)> {
    let (profile, sid) = Profile::create()?;
    let dir = sid.folder()?;
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: sid.0,
        ..Default::default()
    };
    let policy = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
    let (stdin, writer) = io::pipe()?;
    let (reader, stdout) = io::pipe()?;
    let stderr = File::options().write(true).open("NUL")?;
    let handles = [
        stdin.as_raw_handle(),
        stdout.as_raw_handle(),
        stderr.as_raw_handle(),
    ];
    let mut attributes = Attributes::new(3)?;
    let list = attributes.0.as_mut_ptr().cast();
    // SAFETY: all values and the SID remain live until the list is deleted.
    // The handle list excludes even unrelated inheritable handles in the parent.
    unsafe {
        for handle in handles {
            check(SetHandleInformation(
                handle,
                HANDLE_FLAG_INHERIT,
                HANDLE_FLAG_INHERIT,
            ))?;
        }
        for (key, value, bytes) in [
            (
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
                (&raw const capabilities).cast(),
                size_of_val(&capabilities),
            ),
            (
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                (&raw const policy).cast(),
                size_of_val(&policy),
            ),
            (
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.as_ptr().cast(),
                size_of_val(&handles),
            ),
        ] {
            check(UpdateProcThreadAttribute(
                list,
                0,
                key as usize,
                value,
                bytes,
                null_mut(),
                null(),
            ))?;
        }
    }
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: handles[0],
            hStdOutput: handles[1],
            hStdError: handles[2],
            ..Default::default()
        },
        lpAttributeList: list,
    };
    let (process, pid) = match create_process(exe, &dir, args, &startup) {
        Err(error) if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            // Unpackaged builds may not grant AppContainers execute access.
            // Leave the original ACLs untouched and retry with identical policy
            // from the new profile, which is private to this single child.
            let private = dir.join("bay.exe");
            io::copy(&mut File::open(exe)?, &mut File::create_new(&private)?)?;
            create_process(&private, &dir, args, &startup)?
        }
        result => result?,
    };
    let child = Child {
        process,
        pid,
        _profile: profile,
    };
    Ok((child, writer, reader))
}

// CreateProcessW needs LOCALAPPDATA to resolve the AppContainer profile.
// Pass only that entry. A null block would inherit the entire parent environment.
fn environment(local_app_data: &Path) -> io::Result<Vec<u16>> {
    let mut block: Vec<u16> = "LOCALAPPDATA=".encode_utf16().collect();
    block.extend(wide(local_app_data)?);
    block.push(0); // End of the block after the entry's own terminator.
    Ok(block)
}

fn create_process(
    exe: &Path,
    dir: &Path,
    args: &str,
    startup: &STARTUPINFOEXW,
) -> io::Result<(OwnedHandle, u32)> {
    let exe = wide(exe)?;
    let dir = wide(dir)?;
    let local_app_data = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| io::Error::other("plugin sandbox requires LOCALAPPDATA"))?;
    let environment = environment(Path::new(&local_app_data))?;
    // Pass an absolute application path, a fixed argv[0], and internal switches only.
    let mut command: Vec<u16> = format!("bay.exe {args}\0").encode_utf16().collect();
    let mut info = PROCESS_INFORMATION::default();
    // A hidden console needs a helper process, which the child process restriction
    // forbids: with CREATE_NO_WINDOW the host dies before main. Give it no console.
    // SAFETY: strings are terminated, the command line is writable, the
    // environment is double-NUL terminated, and all pointers outlive the call.
    let process = unsafe {
        check(CreateProcessW(
            exe.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | DETACHED_PROCESS,
            environment.as_ptr().cast(),
            dir.as_ptr(),
            std::ptr::from_ref(startup).cast(),
            &mut info,
        ))?;
        drop(OwnedHandle::from_raw_handle(info.hThread));
        OwnedHandle::from_raw_handle(info.hProcess)
    };
    Ok((process, info.dwProcessId))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::process::Command;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{
        CompareObjectHandles, DUPLICATE_SAME_ACCESS, DuplicateHandle,
    };

    /// Whether the child holds `file` under the same handle value. Ask from here: in an
    /// app container, any call with an invalid handle ends the process.
    fn inherited(child: &Child, file: &File) -> bool {
        let handle = file.as_raw_handle();
        let mut copy = null_mut();
        // SAFETY: both processes and the file are live, and the copy is owned once made.
        unsafe {
            if DuplicateHandle(
                child.process.as_raw_handle(),
                handle,
                GetCurrentProcess(),
                &mut copy,
                0,
                0,
                DUPLICATE_SAME_ACCESS,
            ) == 0
            {
                return false;
            }
            let copy = OwnedHandle::from_raw_handle(copy);
            CompareObjectHandles(copy.as_raw_handle(), handle) != 0
        }
    }

    #[test]
    fn launch_environment_only_supplies_local_app_data() {
        let path = Path::new(r"C:\Users\Zoë Doe\AppData\Local");
        assert_eq!(
            String::from_utf16(&environment(path).unwrap()).unwrap(),
            "LOCALAPPDATA=C:\\Users\\Zoë Doe\\AppData\\Local\0\0"
        );
        assert!(environment(Path::new("relative")).is_err());
        assert!(environment(Path::new("C:\\Local\0EXTRA=1")).is_err());
    }

    #[test]
    fn refuses_an_ordinary_process() {
        assert!(verify().is_err());
    }

    #[test]
    fn isolated_host() {
        // Only the launcher above supplies this argv[0] to the test binary.
        if std::env::args_os().next().as_deref() != Some(std::ffi::OsStr::new("bay.exe")) {
            return;
        }
        verify().unwrap();
        let mut line = String::new();
        io::stdin().read_line(&mut line).unwrap();
        let (dir, address, scratch): (PathBuf, SocketAddr, bool) =
            serde_json::from_str(&line).unwrap();

        assert!(std::fs::read(dir.join("secret")).is_err());
        assert!(std::fs::write(dir.join("created"), "x").is_err());
        assert!(TcpStream::connect_timeout(&address, Duration::from_secs(1)).is_err());
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .arg("--list")
                .spawn()
                .is_err()
        );

        // SAFETY: this is the sole test in a dedicated Windows child, which
        // verifies its process token without closing any test harness handles.
        unsafe {
            if scratch {
                super::super::serve_scratch().unwrap();
            } else {
                super::super::serve().unwrap();
            }
        }
    }

    #[test]
    fn isolates_both_hosts_and_preserves_bridge() {
        for scratch in [false, true] {
            let fixture = tempfile::tempdir().unwrap();
            let dir = fixture.path();
            let secret = File::create(dir.join("secret")).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            // SAFETY: secret owns the live handle until after process creation.
            check(unsafe {
                SetHandleInformation(
                    secret.as_raw_handle(),
                    HANDLE_FLAG_INHERIT,
                    HANDLE_FLAG_INHERIT,
                )
            })
            .unwrap();
            let (child, mut input, mut output) = launch(
                &std::env::current_exe().unwrap(),
                "--exact host::windows::tests::isolated_host --nocapture",
            )
            .unwrap();
            assert!(!inherited(&child, &secret));
            drop(secret);
            writeln!(
                input,
                "{}",
                serde_json::json!([dir, listener.local_addr().unwrap(), scratch])
            )
            .unwrap();
            input
                .write_all(
                    br#"{"kind":"start","source":"console.log((await bay.settings.get()).marker)"}
{"ok":{"marker":"approved"}}
"#,
                )
                .unwrap();
            drop(input);
            let mut stdout = String::new();
            output.read_to_string(&mut stdout).unwrap();
            let status = child.waiter().unwrap()().unwrap();
            assert!(status.success(), "{status}: {stdout}");
            assert!(!dir.join("created").exists());
            assert!(stdout.contains(r#""call":"settings.get""#), "{stdout}");
            assert!(stdout.contains(r#""logs":["approved"]"#), "{stdout}");
        }
    }
}
