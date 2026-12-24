//! Whose code a program on the control socket runs, from its signature.
//!
//! Bay lets a program in without asking when it carries Bay's own team and the hardened runtime, wherever it is
//! installed: that is the `bay` command as released. A build without a team (a development build) has no such
//! proof and goes by where the program is instead (`server::is_bundled_bay_cli`).

/// A running program's signature, checked against Apple's certificates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeIdentity {
    /// The team that signed it. None when Apple's certificates don't back the signature.
    pub team: Option<String>,
    pub identifier: Option<String>,
    /// The code's own hash, in hex.
    pub hash: Option<String>,
    /// Whether the hardened runtime protects it from code put into it.
    pub hardened: bool,
}

impl CodeIdentity {
    /// Whether this is code of the team that made `own`.
    pub fn is_ours(&self, own: &Self) -> bool {
        self.hardened && own.team.is_some() && self.team == own.team
    }

    /// What a standing approval of this program is kept under: its maker and name, which an update keeps, or exactly
    /// this code at this path when nobody vouches for it.
    pub fn approval_key(&self, path: &str) -> Option<String> {
        if let (Some(team), Some(identifier)) = (&self.team, &self.identifier) {
            return Some(format!("team:{team}:{identifier}"));
        }
        self.hash.as_ref().map(|hash| format!("code:{hash}:{path}"))
    }
}

#[cfg(target_os = "macos")]
pub use macos::{own, peer};

#[cfg(target_os = "macos")]
mod macos {
    use std::os::fd::AsRawFd;
    use std::ptr;
    use std::sync::OnceLock;

    use core_foundation::base::{CFType, TCFType};
    use core_foundation::data::CFData;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use security_framework::os::macos::code_signing::{
        Flags, GuestAttributes, SecCode, SecRequirement,
    };

    use super::CodeIdentity;

    /// `kSecCSSigningInformation`: the team and the certificates besides the identifier and hash.
    const SIGNING_INFORMATION: u32 = 1 << 1;
    /// `kSecCodeSignatureRuntime`.
    const HARDENED_RUNTIME: i64 = 0x1_0000;
    /// `LOCAL_PEERTOKEN`: the peer's audit token, which a reused process id can't stand in for.
    const LOCAL_PEERTOKEN: libc::c_int = 0x006;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecCodeCopySigningInformation(
            code: *const libc::c_void,
            flags: u32,
            information: *mut CFDictionaryRef,
        ) -> i32;
        static kSecCodeInfoTeamIdentifier: CFStringRef;
        static kSecCodeInfoIdentifier: CFStringRef;
        static kSecCodeInfoUnique: CFStringRef;
        static kSecCodeInfoFlags: CFStringRef;
    }

    /// Bay's own signature.
    pub fn own() -> &'static CodeIdentity {
        static OWN: OnceLock<CodeIdentity> = OnceLock::new();
        OWN.get_or_init(|| {
            SecCode::for_self(Flags::NONE)
                .ok()
                .and_then(|code| read(&code))
                .unwrap_or_default()
        })
    }

    /// The signature of the program at the other end. None when it can't be read, or the program was changed.
    pub fn peer(stream: &std::os::unix::net::UnixStream) -> Option<CodeIdentity> {
        let mut token = [0u8; 32];
        let mut len = token.len() as libc::socklen_t;
        // SAFETY: `LOCAL_PEERTOKEN` writes an `audit_token_t` (32 bytes) into `token`, which holds `len` bytes.
        let read_token = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_LOCAL,
                LOCAL_PEERTOKEN,
                token.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if read_token != 0 || len as usize != token.len() {
            return None;
        }
        let token = CFData::from_buffer(&token);
        let mut attributes = GuestAttributes::new();
        attributes.set_audit_token(token.as_concrete_TypeRef());
        let code = SecCode::copy_guest_with_attribues(None, &attributes, Flags::NONE).ok()?;
        read(&code)
    }

    fn read(code: &SecCode) -> Option<CodeIdentity> {
        let mut information: CFDictionaryRef = ptr::null();
        // SAFETY: `code` is a live SecCode, and on success the call hands over one dictionary to release.
        let information = unsafe {
            let status = SecCodeCopySigningInformation(
                code.as_CFTypeRef(),
                SIGNING_INFORMATION,
                &mut information,
            );
            if status != 0 || information.is_null() {
                return None;
            }
            CFDictionary::<CFString, CFType>::wrap_under_create_rule(information)
        };
        let value = |key: CFStringRef| {
            // SAFETY: `key` is one of Security's constant strings.
            let key = unsafe { CFString::wrap_under_get_rule(key) };
            information.find(&key).map(|value| value.clone())
        };
        let text = |key| Some(value(key)?.downcast::<CFString>()?.to_string());
        // SAFETY: Security's constant strings, valid for the life of the process.
        let (team, identifier, unique, flags) = unsafe {
            (
                kSecCodeInfoTeamIdentifier,
                kSecCodeInfoIdentifier,
                kSecCodeInfoUnique,
                kSecCodeInfoFlags,
            )
        };
        Some(CodeIdentity {
            team: text(team).filter(|team| signed_by(code, team)),
            identifier: text(identifier),
            hash: value(unique)
                .and_then(|hash| hash.downcast::<CFData>())
                .map(|hash| hash.bytes().iter().map(|b| format!("{b:02x}")).collect()),
            hardened: value(flags)
                .and_then(|flags| flags.downcast::<CFNumber>()?.to_i64())
                .is_some_and(|flags| flags & HARDENED_RUNTIME != 0),
        })
    }

    /// Whether the running code is intact and Apple's certificates say this team signed it.
    fn signed_by(code: &SecCode, team: &str) -> bool {
        team.bytes().all(|b| b.is_ascii_alphanumeric())
            && format!("anchor apple generic and certificate leaf[subject.OU] = \"{team}\"")
                .parse::<SecRequirement>()
                .is_ok_and(|rule| code.check_validity(Flags::NONE, &rule).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed(team: Option<&str>, hardened: bool) -> CodeIdentity {
        CodeIdentity {
            team: team.map(str::to_owned),
            identifier: Some("bay".to_owned()),
            hash: Some("c0de".to_owned()),
            hardened,
        }
    }

    #[test]
    fn only_hardened_code_of_bays_own_team_is_let_in_without_asking() {
        let own = signed(Some("TEAM"), true);
        assert!(signed(Some("TEAM"), true).is_ours(&own));
        assert!(!signed(Some("TEAM"), false).is_ours(&own));
        assert!(!signed(Some("OTHER"), true).is_ours(&own));
        assert!(!signed(None, true).is_ours(&own));
        // A build without a team vouches for nobody.
        assert!(!signed(None, true).is_ours(&signed(None, true)));
    }

    #[test]
    fn an_approval_follows_the_maker_or_else_the_exact_code() {
        let path = "/usr/local/bin/tool";
        let team = signed(Some("TEAM"), false).approval_key(path);
        assert_eq!(team.as_deref(), Some("team:TEAM:bay"));
        let code = signed(None, false).approval_key(path);
        assert_eq!(code.as_deref(), Some("code:c0de:/usr/local/bin/tool"));
        assert_eq!(CodeIdentity::default().approval_key(path), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_program_on_the_socket_is_read_from_its_own_signature() {
        use std::os::unix::net::UnixStream;

        // Both ends are this test, which the linker signs without a team.
        let (_ours, theirs) = UnixStream::pair().unwrap();
        let peer = peer(&theirs).expect("a signature");
        assert_eq!(peer.hash, own().hash);
        assert!(peer.hash.is_some());
        assert_eq!(peer.team, None);
        assert!(!peer.is_ours(own()));
    }
}
