//! The only handles the child needs are its protocol pipes and null stderr.
//! Never run QuickJS if descriptor cleanup or seccomp installation fails.

use std::io;

/// # Safety
/// Call only in the dedicated child before starting threads. The caller gives
/// up all descriptors above stderr and must supply trusted standard streams.
pub(super) unsafe fn enter() -> io::Result<()> {
    // SAFETY: the caller transfers ownership of the inherited descriptors.
    unsafe { native::install() }
}

#[cfg(not(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod native {
    use std::io;

    pub(super) unsafe fn install() -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod native {
    use std::io;
    use std::mem::offset_of;

    // linux/audit.h: 64-bit, little-endian, native ELF machine.
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000_0000 | libc::EM_X86_64 as u32;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc000_0000 | libc::EM_AARCH64 as u32;

    fn filter() -> Vec<libc::sock_filter> {
        const LOAD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
        const EQ: u32 = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
        const SET: u32 = libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K;
        const RET: u32 = libc::BPF_RET | libc::BPF_K;
        const ARGS: u32 = offset_of!(libc::seccomp_data, args) as u32;
        let op = |code: u32, jt, jf, k| libc::sock_filter {
            code: code as u16,
            jt,
            jf,
            k,
        };
        let allow = op(RET, 0, 0, libc::SECCOMP_RET_ALLOW);
        let deny = op(RET, 0, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32);

        // Check the ABI before interpreting syscall numbers. Compare the whole
        // number, including the x32 bit which shares x86-64's audit arch.
        let mut program = vec![
            op(LOAD, 0, 0, offset_of!(libc::seccomp_data, arch) as u32),
            op(EQ, 1, 0, ARCH),
            op(RET, 0, 0, libc::SECCOMP_RET_KILL_PROCESS),
            op(LOAD, 0, 0, offset_of!(libc::seccomp_data, nr) as u32),
        ];
        for syscall in [
            // No descriptors can be created or received after close_range.
            libc::SYS_read,
            libc::SYS_write,
            libc::SYS_writev,
            libc::SYS_close,
            // Allocator, clocks, randomness and runtime cleanup.
            libc::SYS_brk,
            libc::SYS_munmap,
            libc::SYS_mremap,
            libc::SYS_madvise,
            libc::SYS_clock_gettime,
            libc::SYS_gettimeofday,
            libc::SYS_getrandom,
            libc::SYS_futex,
            libc::SYS_rt_sigreturn,
            libc::SYS_rt_sigprocmask,
            libc::SYS_sigaltstack,
            libc::SYS_exit,
            libc::SYS_exit_group,
        ] {
            program.extend([op(EQ, 0, 1, syscall as u32), allow]);
        }

        // QuickJS has no JIT. Only anonymous mappings and non-executable
        // protections are needed. The low word comes first on both ABIs.
        program.extend([
            op(EQ, 2, 0, libc::SYS_mmap as u32),
            op(EQ, 3, 0, libc::SYS_mprotect as u32),
            deny,
            op(LOAD, 0, 0, ARGS + 3 * 8),
            op(SET, 0, 2, libc::MAP_ANONYMOUS as u32),
            op(LOAD, 0, 0, ARGS + 2 * 8),
            op(SET, 0, 1, libc::PROT_EXEC as u32),
            deny,
            allow,
        ]);
        program
    }

    pub(super) unsafe fn install() -> io::Result<()> {
        let mut instructions = filter();
        let program = libc::sock_fprog {
            len: instructions.len().try_into().map_err(io::Error::other)?,
            filter: instructions.as_mut_ptr(),
        };
        // SAFETY: all non-stdio descriptors belong to this child. The kernel
        // copies the filter while the program and instructions are still live.
        unsafe {
            if libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1usize, 0usize, 0usize, 0usize) != 0
            {
                return Err(io::Error::last_os_error());
            }
            match libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                libc::SECCOMP_FILTER_FLAG_TSYNC,
                &raw const program,
            ) {
                0 => Ok(()),
                -1 => Err(io::Error::last_os_error()),
                // TSYNC can also return the positive TID it couldn't confine.
                _ => Err(io::Error::other(
                    "could not sandbox all plugin host threads",
                )),
            }
        }
    }
}

#[cfg(all(
    test,
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::{TcpListener, TcpStream};
    use std::os::fd::IntoRawFd;
    use std::process::{Command, Stdio};

    #[test]
    fn isolated_host() {
        let Ok(address) = std::env::var("BAY_LINUX_SANDBOX_FIXTURE") else {
            return;
        };
        let fd = std::fs::File::open("secret").unwrap().into_raw_fd();
        assert!(fd > 2);
        // SAFETY: the dedicated fixture owns no other handles. The descriptor
        // above was relinquished to the sandbox and close is allowed by policy.
        unsafe {
            if std::env::var_os("SCRATCH").is_some() {
                super::super::serve_scratch().unwrap();
            } else {
                super::super::serve().unwrap();
            }
            assert_eq!(libc::close(fd), -1);
        }
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EBADF));
        for error in [
            std::fs::read("secret").unwrap_err(),
            std::fs::write("created", "x").unwrap_err(),
            TcpStream::connect(address).unwrap_err(),
            TcpListener::bind("127.0.0.1:0").unwrap_err(),
            Command::new("/bin/true").status().unwrap_err(),
        ] {
            assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{error}");
        }
        // Exercise execve directly too. Command::spawn can fail earlier, while
        // creating a pipe or a process. An empty path cannot launch anything.
        let empty = [std::ptr::null()];
        // SAFETY: all three arguments are valid null-terminated sequences.
        let result = unsafe { libc::execve(c"".as_ptr(), empty.as_ptr(), empty.as_ptr()) };
        assert_eq!(result, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));

        check_memory_policy();

        // A second attempt must fail closed when the first filter blocks setup.
        // SAFETY: still running exclusively in the fixture.
        assert!(unsafe { enter() }.is_err());
    }

    fn check_memory_policy() {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
        // SAFETY: request a fresh anonymous mapping and change protections
        // only on that mapping. No Rust references point into it.
        unsafe {
            let page = libc::mmap(std::ptr::null_mut(), 4096, libc::PROT_NONE, flags, -1, 0);
            assert_ne!(page, libc::MAP_FAILED);
            assert_eq!(
                libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_WRITE),
                0
            );
            assert_eq!(libc::mprotect(page, 4096, libc::PROT_EXEC), -1);
            assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
            assert_eq!(libc::munmap(page, 4096), 0);
            for (prot, flags) in [
                (libc::PROT_EXEC, flags),
                (libc::PROT_READ, libc::MAP_PRIVATE),
            ] {
                let denied = libc::mmap(std::ptr::null_mut(), 4096, prot, flags, -1, 0);
                assert_eq!(denied, libc::MAP_FAILED);
                assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM));
            }
        }
    }

    #[test]
    fn denies_ambient_authority_and_preserves_bridge() {
        for scratch in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("secret"), "fixture").unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "host::sandbox_linux::tests::isolated_host",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .env_clear()
                .env(
                    "BAY_LINUX_SANDBOX_FIXTURE",
                    listener.local_addr().unwrap().to_string(),
                )
                .envs(scratch.then_some(("SCRATCH", "1")))
                .current_dir(dir.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(
                    br#"{"kind":"start","source":"new ArrayBuffer(1024 * 1024); console.log((await bay.settings.get()).marker)"}
{"ok":{"marker":"approved"}}
"#,
                )
                .unwrap();
            let output = child.wait_with_output().unwrap();
            assert!(!dir.path().join("created").exists());
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(
                output.status.success(),
                "{stdout} {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(stdout.contains(r#""call":"settings.get""#), "{stdout}");
            assert!(stdout.contains(r#""logs":["approved"]"#), "{stdout}");
            assert_eq!(stdout.contains(r#""elapsedMs":"#), scratch, "{stdout}");
        }
    }
}
