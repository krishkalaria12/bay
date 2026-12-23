//! `bay events`: stream real-time typed lifecycle events from Bay's native control socket
//! with automatic reconnect across Bay restarts.

use std::time::Duration;

use clap::Args;
use serde_json::{Value, json};

use crate::control_client::{ControlClient, sanitize_terminal_text};
use crate::output::{complain, fail, say};
use crate::signals::interrupted;

pub const EVENTS_DESCRIPTION: &str =
    "Stream real-time typed lifecycle events directly from Bay over its native control socket.

Query strings and fragments are stripped from URLs by default (--full-urls opts in).
Private/incognito windows never emit events. Automatically reconnects across Bay restarts.";

#[derive(Args)]
pub struct EventsArgs {
    /// filter to specific event names or wildcards (e.g. `tab.*`, `space.switched`); repeatable
    #[arg(short = 'e', long = "event")]
    pub events: Vec<String>,
    /// include URL query strings and fragments (stripped by default)
    #[arg(long = "full-urls")]
    pub full_urls: bool,
    /// exit after printing the first matching event
    #[arg(long)]
    pub once: bool,
    /// list all available event types and exit
    #[arg(long)]
    pub list: bool,
    /// print each event as compact NDJSON
    #[arg(long)]
    pub json: bool,
    /// do not reconnect if Bay disconnects
    #[arg(long = "no-reconnect")]
    pub no_reconnect: bool,
    /// Bay's data folder
    #[arg(long = "data-dir")]
    pub data_dir: Option<String>,
}

pub async fn run_events(args: EventsArgs) -> i32 {
    if args.list {
        let mut client =
            match ControlClient::connect(args.data_dir.as_deref(), Duration::from_secs(5)).await {
                Ok(c) => c,
                Err(err) => return fail(err.exit_code(), &format!("bay events: {err}")).status,
            };
        let reply = match client
            .call("events.list", json!({}), Duration::from_secs(5))
            .await
        {
            Ok(v) => v,
            Err(err) => return fail(err.exit_code(), &format!("bay events: {err}")).status,
        };
        if args.json {
            say(&serde_json::to_string_pretty(&reply).unwrap_or_else(|_| "{}".into()));
        } else if let Some(list) = reply.get("events").and_then(Value::as_array) {
            for item in list {
                if let Some(name) = item.as_str() {
                    say(name);
                }
            }
        }
        return 0;
    }

    let ctrl_c = interrupted();
    tokio::pin!(ctrl_c);
    let mut backoff_ms = 250u64;
    let mut announced_wait = false;

    loop {
        let connect_fut = ControlClient::connect(args.data_dir.as_deref(), Duration::from_secs(5));
        let mut client = tokio::select! {
            biased;
            _ = &mut ctrl_c => return 130,
            res = connect_fut => match res {
                Ok(c) => {
                    backoff_ms = 250;
                    announced_wait = false;
                    c
                }
                Err(err) => {
                    if args.no_reconnect {
                        return fail(err.exit_code(), &format!("bay events: {err}")).status;
                    }
                    if !announced_wait {
                        complain(&format!("bay events: waiting for Bay ({err})..."));
                        announced_wait = true;
                    }
                    tokio::select! {
                        biased;
                        _ = &mut ctrl_c => return 130,
                        _ = tokio::time::sleep(Duration::from_millis(backoff_ms)) => {}
                    }
                    backoff_ms = (backoff_ms * 2).min(4_000);
                    continue;
                }
            }
        };

        let sub = client
            .call(
                "events.subscribe",
                json!({
                    "events": args.events,
                    "fullUrls": args.full_urls,
                }),
                Duration::from_secs(5),
            )
            .await;
        if let Err(err) = sub {
            return fail(err.exit_code(), &format!("bay events: {err}")).status;
        }

        loop {
            tokio::select! {
                biased;
                _ = &mut ctrl_c => return 130,
                frame = client.next_event() => match frame {
                    Ok(Some(Value::Null)) => continue,
                    Ok(Some(ev)) => {
                        if args.json {
                            say(&ev.to_string());
                        } else {
                            say(&format_event_line(&ev));
                        }
                        if args.once {
                            return 0;
                        }
                    }
                    Ok(None) | Err(_) => {
                        if args.no_reconnect {
                            return 0;
                        }
                        complain("bay events: Bay disconnected; reconnecting...");
                        break;
                    }
                }
            }
        }
    }
}

pub fn format_event_line(ev: &Value) -> String {
    let name = ev.get("event").and_then(Value::as_str).unwrap_or("unknown");
    let ts = ev.get("ts").and_then(Value::as_u64).unwrap_or(0);
    let payload = ev.get("payload").unwrap_or(&Value::Null);
    let summary = sanitize_terminal_text(&payload.to_string());
    format!("[{ts}] {name} {summary}")
}
