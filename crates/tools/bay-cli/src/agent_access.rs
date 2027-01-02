//! A coding agent's own access to Bay: `bay mcp serve --agent codex` asks over the bay command's connection
//! (`Bay.requestAgentAccess`), Bay asks the person, and an allowed agent then connects with its own token.
//!
//! Mirrors apps/cli/src/agentAccess.ts.

use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::cdp::Cdp;
use crate::endpoint::Endpoint;
use crate::redact::add_secret;

pub const AGENT_NAMES: [(&str, &str); 4] = [
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("cursor", "Cursor"),
    ("vscode", "VS Code"),
];

pub fn is_valid_agent_id(agent: &str) -> bool {
    let bytes = agent.as_bytes();

    if bytes.is_empty() || bytes.len() > 40 {
        return false;
    }

    let first = bytes[0];

    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }

    bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub fn agent_name(agent: &str) -> &str {
    AGENT_NAMES
        .iter()
        .find(|(id, _)| *id == agent)
        .map(|(_, name)| *name)
        .unwrap_or(agent)
}

#[derive(Debug, Clone)]
pub struct AgentAccessError(pub String);

impl std::fmt::Display for AgentAccessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for AgentAccessError {}

pub struct AccessOptions<'a> {
    pub wait_ms: u64,
    pub poll_ms: u64,
    pub notice: Option<&'a mut (dyn FnMut(&str) + Send)>,
}

impl Default for AccessOptions<'_> {
    fn default() -> Self {
        Self {
            wait_ms: 120_000,
            poll_ms: 1_500,
            notice: None,
        }
    }
}

/// What `request_agent_access` needs of a CDP connection, so tests can mock replies.
pub trait AgentAccessCdp: Send + Sync {
    fn request_access(
        &self,
        agent: &str,
        name: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>>;
}

impl AgentAccessCdp for Cdp {
    fn request_access(
        &self,
        agent: &str,
        name: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>> {
        let agent = agent.to_owned();
        let name = name.to_owned();

        Box::pin(async move {
            self.call(
                "Bay.requestAgentAccess",
                &json!({"agent": agent, "name": name}),
                None,
                15_000,
            )
            .await
            .map_err(|error| error.message())
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
enum AccessAnswer {
    Granted { token: String },
    Pending,
    Denied,
}

/// The agent's token once the person allows it; an `AgentAccessError` if they don't, or don't answer in time.
pub async fn request_agent_access(
    cdp: &dyn AgentAccessCdp,
    agent: &str,
    mut options: AccessOptions<'_>,
) -> Result<String, AgentAccessError> {
    static TOKEN_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{40,}$").expect("the token regex compiles"));
    let name = agent_name(agent);
    let deadline = Instant::now() + Duration::from_millis(options.wait_ms);
    let mut noticed = false;

    loop {
        let reply = cdp.request_access(agent, name).await.map_err(|error| {
            if error.contains("isn't allowed") {
                AgentAccessError(
                    "this Bay can't give coding agents their own access; update Bay".to_owned(),
                )
            } else {
                AgentAccessError(error)
            }
        })?;

        let answer = serde_json::from_value::<AccessAnswer>(reply).map_err(|_| {
            AgentAccessError(
                "this Bay can't give coding agents their own access; update Bay".to_owned(),
            )
        })?;

        match answer {
            AccessAnswer::Granted { token } => {
                if !TOKEN_RE.is_match(&token) {
                    return Err(AgentAccessError(
                        "this Bay can't give coding agents their own access; update Bay".to_owned(),
                    ));
                }

                add_secret(&token);
                return Ok(token);
            }
            AccessAnswer::Denied => {
                return Err(AgentAccessError(format!(
                    "{name} wasn't allowed to use Bay"
                )));
            }
            AccessAnswer::Pending => {
                if Instant::now() >= deadline {
                    return Err(AgentAccessError(format!(
                        "nobody answered in Bay; allow {name} there, then try again"
                    )));
                }

                if !noticed {
                    noticed = true;

                    if let Some(notice) = options.notice.as_deref_mut() {
                        notice(&format!("waiting for you to allow {name} in Bay"));
                    }
                }

                tokio::time::sleep(Duration::from_millis(options.poll_ms)).await;
            }
        }
    }
}

/// The endpoint with the agent's token in place of the bay command's.
pub fn with_token(endpoint: &Endpoint, token: &str) -> Result<Endpoint, AgentAccessError> {
    let swap = |raw: &str| -> Result<String, AgentAccessError> {
        let mut parsed = Url::parse(raw).map_err(|error| AgentAccessError(error.to_string()))?;
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();

        if !pairs.iter().any(|(k, _)| k == "token") {
            return Err(AgentAccessError(
                "--agent needs Bay's own control, not --ws or --port".to_owned(),
            ));
        }

        {
            let mut query = parsed.query_pairs_mut();
            query.clear();

            for (key, value) in pairs {
                if key == "token" {
                    query.append_pair("token", token);
                } else {
                    query.append_pair(&key, &value);
                }
            }
        }

        Ok(parsed.into())
    };

    let ws = swap(&endpoint.ws)?;
    let active = match endpoint.active.as_deref() {
        Some(active) => Some(swap(active)?),
        None => None,
    };

    Ok(Endpoint {
        ws,
        source: endpoint.source.clone(),
        explicit: endpoint.explicit,
        active,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    fn sample_token() -> String {
        "a".repeat(43)
    }

    struct FakeBay {
        answers: Mutex<VecDeque<Value>>,
        asked: Mutex<Vec<(String, String)>>,
        failure: Option<String>,
    }

    impl FakeBay {
        fn new(answers: Vec<Value>, failure: Option<&str>) -> Self {
            Self {
                answers: Mutex::new(answers.into()),
                asked: Mutex::new(Vec::new()),
                failure: failure.map(str::to_owned),
            }
        }
    }

    impl AgentAccessCdp for FakeBay {
        fn request_access(
            &self,
            agent: &str,
            name: &str,
        ) -> Pin<Box<dyn Future<Output = Result<Value, String>> + Send + '_>> {
            let agent = agent.to_owned();
            let name = name.to_owned();

            Box::pin(async move {
                if let Some(failure) = &self.failure {
                    return Err(failure.clone());
                }

                self.asked.lock().unwrap().push((agent, name));

                Ok(self
                    .answers
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or_else(|| json!({"state": "pending"})))
            })
        }
    }

    #[tokio::test]
    async fn waits_while_bay_asks_then_takes_token() {
        let token = sample_token();
        let bay = FakeBay::new(
            vec![
                json!({"state": "pending"}),
                json!({"state": "pending"}),
                json!({"state": "granted", "token": token}),
            ],
            None,
        );
        let mut notices = Vec::new();
        let mut notice = |message: &str| notices.push(message.to_owned());

        let got = request_agent_access(
            &bay,
            "claude-code",
            AccessOptions {
                wait_ms: 5_000,
                poll_ms: 1,
                notice: Some(&mut notice),
            },
        )
        .await
        .unwrap();

        assert_eq!(got, sample_token());
        assert_eq!(
            *bay.asked.lock().unwrap(),
            vec![
                ("claude-code".to_owned(), "Claude Code".to_owned()),
                ("claude-code".to_owned(), "Claude Code".to_owned()),
                ("claude-code".to_owned(), "Claude Code".to_owned()),
            ]
        );
        assert_eq!(notices, vec!["waiting for you to allow Claude Code in Bay"]);
    }

    #[tokio::test]
    async fn errors_on_denial_timeout_short_token_and_old_bay() {
        let denied = FakeBay::new(vec![json!({"state": "denied"})], None);
        let err = request_agent_access(
            &denied,
            "codex",
            AccessOptions {
                wait_ms: 1_000,
                poll_ms: 1,
                notice: None,
            },
        )
        .await
        .unwrap_err();
        assert!(err.0.contains("Codex wasn't allowed"));

        let timed_out = FakeBay::new(Vec::new(), None);
        let err = request_agent_access(
            &timed_out,
            "my-agent",
            AccessOptions {
                wait_ms: 5,
                poll_ms: 1,
                notice: None,
            },
        )
        .await
        .unwrap_err();
        assert!(err.0.contains("allow my-agent there"));

        let short = FakeBay::new(vec![json!({"state": "granted", "token": "short"})], None);
        assert!(
            request_agent_access(&short, "codex", AccessOptions::default())
                .await
                .is_err()
        );

        let old = FakeBay::new(
            Vec::new(),
            Some("bay: Bay.requestAgentAccess isn't allowed for the bay command"),
        );
        let err = request_agent_access(&old, "codex", AccessOptions::default())
            .await
            .unwrap_err();
        assert!(err.0.contains("update Bay"));
    }

    #[test]
    fn swaps_token_only_for_bay_control() {
        let token = sample_token();
        let endpoint = Endpoint {
            ws: "ws://127.0.0.1:9/devtools/browser/x?token=root".to_owned(),
            source: "f".to_owned(),
            explicit: false,
            active: Some("http://127.0.0.1:9/bay/active?token=root".to_owned()),
        };

        let swapped = with_token(&endpoint, &token).unwrap();
        assert_eq!(
            swapped.ws,
            format!("ws://127.0.0.1:9/devtools/browser/x?token={token}")
        );
        assert_eq!(
            swapped.active.as_deref(),
            Some(format!("http://127.0.0.1:9/bay/active?token={token}").as_str())
        );

        let no_token = Endpoint {
            ws: "ws://127.0.0.1:9/devtools/browser/x".to_owned(),
            active: None,
            ..endpoint
        };
        assert!(
            with_token(&no_token, &token)
                .unwrap_err()
                .0
                .contains("--agent needs")
        );
        assert_eq!(agent_name("vscode"), "VS Code");
        assert_eq!(agent_name("other"), "other");
    }
}
