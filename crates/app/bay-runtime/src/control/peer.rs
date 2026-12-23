//! Peer identity classification and approval doorbell for the native control socket.
//!
//! Bay's own `bay` command is admitted automatically while terminal control is on.
//! Unknown external binaries ring the doorbell so Bay asks the user once, deduplicating
//! concurrent connections from the same process. Shells, interpreters, debuggers, and
//! network relays can only receive `AllowOnce` so they never become a permanent backdoor.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

use super::code::CodeIdentity;

pub const MAX_WAITING_CONNECTIONS: usize = 16;
pub const ASK_DEADLINE_SECS: f64 = 60.0;
pub const QUIET_COOLDOWN_SECS: f64 = 30.0;
pub const TEMP_ALLOW_SECS: f64 = 30.0 * 60.0;

/// Programs that execute or forward arbitrary code/streams and therefore may only get `AllowOnce`.
const RELAYS_AND_INTERPRETERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "cmd",
    "cmd.exe",
    "powershell",
    "powershell.exe",
    "pwsh",
    "node",
    "nodejs",
    "bun",
    "deno",
    "python",
    "python2",
    "python3",
    "ruby",
    "perl",
    "php",
    "lua",
    "tclsh",
    "awk",
    "nc",
    "ncat",
    "netcat",
    "socat",
    "ssh",
    "curl",
    "wget",
    "lldb",
    "gdb",
    "strace",
    "dtrace",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerClass {
    /// Bay's own `bay` command (admitted automatically when control is on).
    BayCommand,
    /// A regular compiled native binary or app bundle (may receive Once / 30 min / Always).
    NativeApp,
    /// A shell, script interpreter, debugger, or socket relay (restricted to `AllowOnce`).
    RelayOrInterpreter,
    /// Executable could not be resolved (restricted to `AllowOnce`).
    Unknown,
}

impl PeerClass {
    pub const fn allows_persistent_grant(self) -> bool {
        matches!(self, Self::NativeApp)
    }
}

/// OS-verified peer identity for an inbound local socket connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerIdentity {
    pub pid: u32,
    pub uid: Option<u32>,
    pub executable: Option<PathBuf>,
    pub name: String,
    pub class: PeerClass,
    /// Its signature, where the system can check one.
    pub code: Option<CodeIdentity>,
}

impl PeerIdentity {
    pub fn from_process(
        pid: u32,
        uid: Option<u32>,
        executable: Option<PathBuf>,
        bay_command: bool,
    ) -> Self {
        let stem = executable
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Unknown program")
            .to_owned();
        let class = if bay_command {
            PeerClass::BayCommand
        } else if executable.is_none() {
            PeerClass::Unknown
        } else if is_relay_or_interpreter(&stem) {
            PeerClass::RelayOrInterpreter
        } else {
            PeerClass::NativeApp
        };
        Self {
            pid,
            uid,
            executable,
            name: stem,
            class,
            code: None,
        }
    }

    /// Stable approval key for persistent grants (`NativeApp` only).
    pub fn approval_key(&self) -> Option<String> {
        let path = self.path()?;
        self.code
            .as_ref()
            .and_then(|code| code.approval_key(path))
            .or_else(|| Some(path.to_owned()))
    }

    fn path(&self) -> Option<&str> {
        self.executable.as_ref()?.to_str()
    }
}

pub fn is_relay_or_interpreter(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    let base = lower.strip_suffix(".exe").unwrap_or(&lower);
    if RELAYS_AND_INTERPRETERS.contains(&base) {
        return true;
    }
    // Catch versioned interpreters like `python3.13`, `ruby3.2`, `node22`.
    for prefix in ["python", "ruby", "perl", "php", "lua", "node"] {
        if let Some(rest) = base.strip_prefix(prefix)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    AllowOnce,
    AllowFor30Min,
    AlwaysAllow,
    Deny,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredApproval {
    pub key: String,
    pub name: String,
    pub expires_at: Option<f64>,
}

impl StoredApproval {
    pub fn is_valid(&self, now: f64) -> bool {
        self.expires_at.is_none_or(|until| until > now)
    }
}

/// Prompt details handed to the UI when an external peer rings the doorbell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoorbellQuestion {
    pub ask_id: u64,
    pub name: String,
    pub executable: Option<String>,
    pub allow_persistent: bool,
}

/// Result of ringing the doorbell for an inbound connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DoorbellStatus {
    /// Connection is immediately admitted (Bay's own command or existing valid grant).
    Admitted,
    /// A new prompt should be shown to the user.
    Ask(DoorbellQuestion),
    /// Joined an existing in-flight prompt for the same process.
    Joined(u64),
    /// Refused immediately (queue full or quiet cooldown after denial).
    Refused(&'static str),
}

#[derive(Debug)]
struct PendingAsk {
    id: u64,
    pid: u32,
    key: Option<String>,
    peer: PeerIdentity,
    deadline: f64,
    connections: BTreeSet<u64>,
}

/// Resolved connection outcome when an ask is answered or expires.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedConnections {
    pub ask_id: u64,
    pub allowed: bool,
    pub connections: Vec<u64>,
}

/// Pure, deterministic doorbell state machine for external control socket peers.
#[derive(Debug, Default)]
pub struct Doorbell {
    next_id: u64,
    asks: BTreeMap<u64, PendingAsk>,
    waiting: HashMap<u64, u64>,
    quiet: HashMap<String, f64>,
    approvals: HashMap<String, StoredApproval>,
}

impl Doorbell {
    pub fn with_approvals(approvals: Vec<StoredApproval>) -> Self {
        let mut map = HashMap::new();
        for item in approvals {
            map.insert(item.key.clone(), item);
        }
        Self {
            approvals: map,
            ..Self::default()
        }
    }

    pub fn approvals(&self, now: f64) -> Vec<StoredApproval> {
        self.approvals
            .values()
            .filter(|a| a.is_valid(now))
            .cloned()
            .collect()
    }

    pub fn waiting_count(&self) -> usize {
        self.waiting.len()
    }

    /// Evaluates whether `connection_id` from `peer` is admitted, joins an open ask, opens a new
    /// prompt, or is refused.
    pub fn check_or_ring(
        &mut self,
        connection_id: u64,
        peer: &PeerIdentity,
        now: f64,
    ) -> DoorbellStatus {
        self.prune_expired_maps(now);
        if peer.class == PeerClass::BayCommand {
            return DoorbellStatus::Admitted;
        }
        let key = peer.approval_key();
        if peer.class.allows_persistent_grant()
            && let Some(key) = key.as_deref()
            && self
                .approvals
                .get(key)
                .is_some_and(|grant| grant.is_valid(now))
        {
            return DoorbellStatus::Admitted;
        }
        if let Some(key) = key.as_deref()
            && self.quiet.get(key).is_some_and(|until| *until > now)
        {
            return DoorbellStatus::Refused("Control access was recently denied for this program.");
        }
        if self.waiting.len() >= MAX_WAITING_CONNECTIONS {
            return DoorbellStatus::Refused("Too many programs are waiting for approval.");
        }
        if let Some(existing) = self
            .asks
            .values_mut()
            .find(|ask| ask.pid == peer.pid && ask.key == key && ask.peer.class == peer.class)
        {
            existing.connections.insert(connection_id);
            self.waiting.insert(connection_id, existing.id);
            return DoorbellStatus::Joined(existing.id);
        }
        self.next_id += 1;
        let id = self.next_id;
        let question = DoorbellQuestion {
            ask_id: id,
            name: peer.name.clone(),
            executable: peer.path().map(str::to_owned),
            allow_persistent: peer.class.allows_persistent_grant(),
        };
        let mut connections = BTreeSet::new();
        connections.insert(connection_id);
        self.waiting.insert(connection_id, id);
        self.asks.insert(
            id,
            PendingAsk {
                id,
                pid: peer.pid,
                key,
                peer: peer.clone(),
                deadline: now + ASK_DEADLINE_SECS,
                connections,
            },
        );
        DoorbellStatus::Ask(question)
    }

    /// Removes a waiting connection that disconnected before the user answered.
    pub fn leave(&mut self, connection_id: u64) {
        if let Some(ask_id) = self.waiting.remove(&connection_id)
            && let Some(ask) = self.asks.get_mut(&ask_id)
        {
            ask.connections.remove(&connection_id);
            if ask.connections.is_empty() {
                self.asks.remove(&ask_id);
            }
        }
    }

    /// Applies the user's decision for `ask_id`, returning all waiting connections to unblock.
    pub fn answer(
        &mut self,
        ask_id: u64,
        decision: ApprovalDecision,
        now: f64,
    ) -> Option<ResolvedConnections> {
        let ask = self.asks.remove(&ask_id)?;
        let connections: Vec<u64> = ask.connections.into_iter().collect();
        for conn in &connections {
            self.waiting.remove(conn);
        }
        let allowed = match decision {
            ApprovalDecision::AllowOnce => true,
            ApprovalDecision::AllowFor30Min => {
                if ask.peer.class.allows_persistent_grant()
                    && let Some(key) = ask.key
                {
                    self.approvals.insert(
                        key.clone(),
                        StoredApproval {
                            key,
                            name: ask.peer.name,
                            expires_at: Some(now + TEMP_ALLOW_SECS),
                        },
                    );
                }
                true
            }
            ApprovalDecision::AlwaysAllow => {
                if ask.peer.class.allows_persistent_grant()
                    && let Some(key) = ask.key
                {
                    self.approvals.insert(
                        key.clone(),
                        StoredApproval {
                            key,
                            name: ask.peer.name,
                            expires_at: None,
                        },
                    );
                }
                true
            }
            ApprovalDecision::Deny => {
                if let Some(key) = ask.key {
                    self.quiet.insert(key, now + QUIET_COOLDOWN_SECS);
                }
                false
            }
        };
        Some(ResolvedConnections {
            ask_id,
            allowed,
            connections,
        })
    }

    /// Expires prompts past their deadline as denied.
    pub fn expire(&mut self, now: f64) -> Vec<ResolvedConnections> {
        self.prune_expired_maps(now);
        let expired: Vec<u64> = self
            .asks
            .values()
            .filter(|ask| ask.deadline <= now)
            .map(|ask| ask.id)
            .collect();
        expired
            .into_iter()
            .filter_map(|id| self.answer(id, ApprovalDecision::Deny, now))
            .collect()
    }

    /// Revokes a stored approval by its key.
    pub fn revoke(&mut self, key: &str) -> bool {
        self.approvals.remove(key).is_some()
    }

    /// Clears all pending asks (for example when terminal control is turned off).
    pub fn clear_pending(&mut self) -> Vec<ResolvedConnections> {
        let asks = std::mem::take(&mut self.asks);
        self.waiting.clear();
        asks.into_values()
            .map(|ask| ResolvedConnections {
                ask_id: ask.id,
                allowed: false,
                connections: ask.connections.into_iter().collect(),
            })
            .collect()
    }

    fn prune_expired_maps(&mut self, now: f64) {
        self.quiet.retain(|_, until| *until > now);
        self.approvals.retain(|_, grant| grant.is_valid(now));
    }
}
