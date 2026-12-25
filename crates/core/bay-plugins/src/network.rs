//! The desktop checks the complete request before starting an isolated network helper.
//! Only a checked HTTP request carries redirect authority, scoped to its own manifest.
use crate::{
    capabilities::{CapabilityKind as Kind, Scope},
    manifest::Manifest,
    protocol,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Url;

pub const CHUNK: usize = 32 * 1024;
pub const MAX_FRAME: u64 = 256 * 1024;
pub const MAX_RESPONSE: u64 = 16 * 1024 * 1024;
/// Maximum concurrent streams multiplexed over one plugin generation's network helper.
pub const MAX_STREAMS: usize = 16;
/// Maximum concurrent bidirectional sockets (WebSocket, TCP, local) per generation.
pub const MAX_SOCKETS: usize = 4;
/// Per-stream event credits granted before the parent replenishes them.
pub const STREAM_WINDOW: usize = 16;
/// Parent replenishes credits once this many non-terminal events have been read.
pub const CREDIT_REPLENISH: usize = STREAM_WINDOW / 2;
/// Per-stream bounded in-flight write queue between parent and helper.
pub const WRITE_QUEUE: usize = 4;

#[derive(Serialize, Deserialize)]
pub enum Open {
    Fetch {
        url: String,
        method: String,
        headers: Vec<(String, String)>,
        data: Option<String>,
        hosts: Vec<String>,
    },
    WebSocket(String),
    Tcp(String),
    Local(String),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Open {
        id: u64,
        open: Open,
    },
    Write {
        id: u64,
        data: String,
        #[serde(default)]
        text: bool,
    },
    Credit {
        id: u64,
        n: usize,
    },
    Close {
        id: u64,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BrokerEvent {
    Event { id: u64, payload: Value },
    WriteAck { id: u64 },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fetch {
    url: String,
    method: Option<String>,
    headers: Option<Value>,
    data: Option<String>,
}

pub fn decode(data: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(data)
        .ok()
        .filter(|b| b.len() <= CHUNK)
        .ok_or_else(|| "Invalid or oversized base64 chunk".into())
}

impl Open {
    pub fn check(manifest: &Manifest, method: &str, args: Value) -> Result<Self, String> {
        let caps = manifest
            .capabilities
            .as_ref()
            .filter(|_| manifest.manifest_version == 2)
            .ok_or("Network access denied")?;
        let endpoint = |field: &str| {
            args.as_object()
                .filter(|o| o.len() == 1)
                .and_then(|o| o.get(field))
                .and_then(Value::as_str)
                .ok_or("Invalid network endpoint")
        };
        let named = |kind, name: &str| {
            caps.iter()
                .any(|c| c.kind == kind && matches!(&c.scope, Scope::Named{name:n} if n==name))
        };
        match method {
            "network.fetch" => {
                let req: Fetch =
                    serde_json::from_value(args).map_err(|_| "Invalid fetch request")?;
                let hosts: Vec<_> = caps
                    .iter()
                    .filter_map(|c| match &c.scope {
                        Scope::Origin { origin } if c.kind == Kind::Network => Some(origin.clone()),
                        _ => None,
                    })
                    .collect();
                if !protocol::host_allowed(&hosts, &req.url) {
                    return Err("Fetch origin denied".into());
                }
                let init = protocol::fetch_init(&json!({
                    "method":req.method.as_deref().unwrap_or("GET"),
                    "headers":req.headers.unwrap_or_else(||json!({})),
                    "body":req.data
                }))
                .ok_or("Invalid fetch options")?;
                if init
                    .headers
                    .iter()
                    .any(|(k, _)| protocol::forbidden_header(k))
                    || (init.body.is_some() && matches!(init.method.as_str(), "HEAD" | "GET"))
                {
                    return Err("Fetch options denied".into());
                }
                if let Some(data) = &init.body {
                    decode(data)?;
                }
                Ok(Self::Fetch {
                    url: req.url,
                    method: init.method,
                    headers: init.headers,
                    data: init.body,
                    hosts,
                })
            }
            "network.websocket" => {
                let raw = endpoint("url")?;
                let u = Url::parse(raw).map_err(|_| "Invalid WebSocket URL")?;
                let origin = u.origin().ascii_serialization();
                if !matches!(u.scheme(), "ws" | "wss")
                    || u.fragment().is_some()
                    || !u.username().is_empty()
                    || u.password().is_some()
                    || raw.len() > 8192
                    || raw.contains(['\\', '\r', '\n', '\t'])
                    || !named(Kind::WebSocket, &origin)
                {
                    return Err("WebSocket origin denied".into());
                }
                Ok(Self::WebSocket(u.to_string()))
            }
            "network.tcp" => {
                let addr = endpoint("address")?;
                if !named(Kind::Tcp, addr)
                    || !addr.rsplit_once(':').is_some_and(|(host, port)| {
                        !host.is_empty() && port.parse::<u16>().is_ok_and(|n| n > 0)
                    })
                {
                    return Err("TCP endpoint denied".into());
                }
                Ok(Self::Tcp(addr.to_owned()))
            }
            "network.local" => {
                let path = endpoint("path")?;
                if !named(Kind::LocalSocket, path) || !std::path::Path::new(path).is_absolute() {
                    return Err("Local socket denied".into());
                }
                Ok(Self::Local(path.to_owned()))
            }
            _ => Err("Unknown network operation".into()),
        }
    }
}
