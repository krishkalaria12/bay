//! The Easel sharing host. The runtime owns publication ordering; network requests run without blocking the UI.

use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bay_runtime::easel::sharing::{self as model, EaselShares, ShareHost};
use bay_secrets::Secrets;
use bay_state::DataDir;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, Global};
use serde_json::{Value, json};

#[derive(Default)]
struct Sharing(model::SharingRequests);
impl Global for Sharing {}

struct Request {
    spec: String,
    answer: Sender<Option<String>>,
}

struct Host {
    data: DataDir,
    secrets: Secrets,
    origin: Option<String>,
    main: UnboundedSender<Request>,
}

fn data() -> Option<DataDir> {
    std::env::var_os("BAY_DATA_DIR").map(DataDir::new)
}

/// Background tests require a loopback server, even when web sharing is explicitly enabled.
fn origin() -> Option<String> {
    let chosen = std::env::var("BAY_EASEL_SHARING_ORIGIN").ok();
    if std::env::var_os("BAY_BACKGROUND").is_some() {
        return chosen.filter(|s| bay_sync_engine::is_local_relay(s));
    }
    Some("https://baybrowser.in".to_owned())
}

fn account(id: &str) -> String {
    format!("easel-share:{id}")
}

impl ShareHost for Host {
    fn enabled(&self) -> bool {
        std::env::var("BAY_EASEL_WEB_SHARING").as_deref() == Ok("true") && self.origin.is_some()
    }

    fn identity(&mut self) -> Result<(String, String), String> {
        let bytes = bay_sync::random_bytes::<48>();
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok((hex[..32].to_owned(), hex[32..].to_owned()))
    }

    fn read_key(&mut self, id: &str) -> Result<Option<String>, String> {
        Ok(self.secrets.account(&account(id)))
    }

    fn write_key(&mut self, id: &str, key: &str) -> Result<bool, String> {
        Ok(self.secrets.set_account(&account(id), Some(key)))
    }

    fn delete_key(&mut self, id: &str) -> Result<(), String> {
        self.secrets
            .set_account(&account(id), None)
            .then_some(())
            .ok_or_else(|| "Couldn't remove the sharing key.".into())
    }

    fn save_records(&mut self, json: &str) -> Result<(), String> {
        self.data
            .write(model::RECORDS, json)
            .map_err(|e| e.to_string())
    }

    fn request(
        &mut self,
        id: &str,
        key: &str,
        method: &str,
        body: Option<&str>,
    ) -> Result<u16, String> {
        let origin = self
            .origin
            .as_ref()
            .ok_or("Easel web sharing is disabled.")?;
        let spec = json!({"url":format!("{}/api/easels/{id}", origin.trim_end_matches('/')), "method":method,
            "headers":[["Authorization", format!("Bearer {key}")], ["Content-Type", "application/json"]], "body":body});
        let (answer, receiver) = channel();
        self.main
            .unbounded_send(Request {
                spec: spec.to_string(),
                answer,
            })
            .map_err(|_| "Bay is closing.".to_owned())?;
        let reply = receiver
            .recv_timeout(Duration::from_secs(35))
            .ok()
            .flatten()
            .ok_or("The website didn't answer. Try again.")?;
        let reply: Value =
            serde_json::from_str(&reply).map_err(|_| "The website didn't answer.")?;
        reply["status"]
            .as_u64()
            .and_then(|s| u16::try_from(s).ok())
            .ok_or_else(|| "The website didn't answer. Try again.".into())
    }

    fn now(&mut self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0., |d| d.as_secs_f64() * 1000.)
    }
}

fn run(
    id: String,
    snapshot: Option<String>,
    window: String,
    cx: &mut App,
    done: impl FnOnce(bool, &mut App) + 'static,
) {
    let Some(data) = data() else {
        return done(false, cx);
    };
    let publishing = snapshot.is_some();
    let exists = crate::library::state(cx).is_some_and(|s| s.data.easels.contains_key(&id));
    if let Err(message) = cx.default_global::<Sharing>().0.begin(publishing, exists) {
        crate::toast::show(
            cx,
            &window,
            crate::toast::Toast::plain("Couldn't Share Easel").message(message),
        );
        return done(false, cx);
    }
    let (main, mut requests) = unbounded::<Request>();
    cx.spawn(async move |_| {
        while let Some(request) = requests.next().await {
            bay_engine::macos::shell::request(&request.spec, move |reply| {
                let _ = request.answer.send(reply);
            });
        }
    })
    .detach();
    let host = Host {
        data,
        secrets: Secrets::for_process(),
        origin: origin(),
        main,
    };
    let worker = cx.background_executor().spawn(async move {
        let mut host = host;
        let saved = host.data.read(model::RECORDS).map_err(|e| e.to_string())?;
        let mut shares = EaselShares::load(saved.as_deref());
        match snapshot {
            Some(snapshot) => shares.publish(&mut host, &id, || Ok(snapshot)).map(Some),
            None => shares.stop(&mut host, &id).map(|()| None),
        }
    });
    cx.spawn(async move |cx| {
        let result: Result<Option<String>, String> = worker.await;
        cx.update(|cx| {
            cx.default_global::<Sharing>().0.complete();
            if let Ok(Some(link)) = &result {
                crate::site::copy_text(link, cx);
            }
            let toast = match &result {
                Ok(_) => crate::toast::Toast::plain(if publishing {
                    "Share Link Copied"
                } else {
                    "Stopped Sharing Easel"
                }),
                Err(message) => {
                    crate::toast::Toast::plain("Couldn't Share Easel").message(message.clone())
                }
            };
            crate::toast::show(cx, &window, toast);
            done(result.is_ok(), cx);
        });
    })
    .detach();
}

pub fn publish(id: &str, snapshot: String, window: &str, cx: &mut App) {
    run(
        id.to_owned(),
        Some(snapshot),
        window.to_owned(),
        cx,
        |_, _| {},
    );
}

/// Deletion waits for a successful server deletion. Failures retain the Easel, publication and management key.
pub fn before_delete(
    id: &str,
    window: &str,
    cx: &mut App,
    done: impl FnOnce(bool, &mut App) + 'static,
) {
    if let Err(message) = cx.default_global::<Sharing>().0.before_delete() {
        crate::toast::show(
            cx,
            window,
            crate::toast::Toast::plain("Couldn't Delete Easel").message(message),
        );
        return done(false, cx);
    }
    let saved = data().map(|d| d.read(model::RECORDS)).transpose();
    match saved {
        Ok(saved) => match model::parse_records(saved.flatten().as_deref()) {
            Ok(records) if !records.contains_key(id) => done(true, cx),
            Ok(_) => run(id.to_owned(), None, window.to_owned(), cx, done),
            Err(message) => {
                crate::toast::show(
                    cx,
                    window,
                    crate::toast::Toast::plain("Couldn't Delete Easel").message(message),
                );
                done(false, cx);
            }
        },
        Err(e) => {
            crate::toast::show(
                cx,
                window,
                crate::toast::Toast::plain("Couldn't Delete Easel").message(e.to_string()),
            );
            done(false, cx);
        }
    }
}
