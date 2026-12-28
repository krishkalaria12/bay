//! Host services for the JavaScript helpers available to command snippets.

use std::path::Path;
use std::time::Duration;

use rquickjs::function::Async;
use rquickjs::{Ctx, Function};
use serde_json::{Value, json};
use url::{Url, quirks};

pub(super) fn install(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let globals = ctx.globals();
    globals.set(
        "__bayRuntime",
        Function::new(ctx.clone(), |op: String, raw: String| {
            envelope(synchronous(&op, &raw))
        })?,
    )?;
    globals.set(
        "__bayRuntimeAsync",
        Function::new(
            ctx.clone(),
            Async(|op: String, raw: String| async move { envelope(asynchronous(&op, &raw).await) }),
        )?,
    )?;
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    };
    let process = json!({
        "env": std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).collect::<std::collections::BTreeMap<_, _>>(),
        "platform": platform,
        "arch": match std::env::consts::ARCH { "aarch64" => "arm64", "x86_64" => "x64", other => other },
        "argv": std::env::args_os().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(),
        "pid": std::process::id(),
        "cwd": std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    });
    globals.set("__bayProcess", process.to_string())?;
    ctx.eval::<(), _>(include_str!("runtime.js"))
}

fn envelope(result: Result<Value, String>) -> String {
    match result {
        Ok(value) => json!({"ok": true, "value": value}).to_string(),
        Err(error) => json!({"ok": false, "error": error}).to_string(),
    }
}

fn argument(raw: &str) -> Result<Value, String> {
    serde_json::from_str(raw).map_err(|e| e.to_string())
}

fn text<'a>(value: &'a Value, name: &str) -> Result<&'a str, String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{name} must be a string"))
}

fn bytes(value: &Value) -> Result<Vec<u8>, String> {
    value
        .as_array()
        .ok_or("expected a byte array")?
        .iter()
        .map(|v| {
            v.as_u64()
                .filter(|v| *v <= 255)
                .map(|v| v as u8)
                .ok_or_else(|| "invalid byte".to_owned())
        })
        .collect()
}

fn synchronous(op: &str, raw: &str) -> Result<Value, String> {
    let arg = argument(raw)?;
    match op {
        "url" => {
            let input = text(&arg, "input")?;
            let mut url = if let Some(base) = arg.get("base").and_then(Value::as_str) {
                Url::parse(base).and_then(|base| base.join(input))
            } else {
                Url::parse(input)
            }
            .map_err(|e| format!("Invalid URL: {e}"))?;
            if let Some(field) = arg.get("field").and_then(Value::as_str) {
                let value = text(&arg, "value")?;
                match field {
                    "href" => {
                        quirks::set_href(&mut url, value).map_err(|e| e.to_string())?;
                    }
                    "protocol" => {
                        let _ = quirks::set_protocol(&mut url, value);
                    }
                    "username" => {
                        let _ = quirks::set_username(&mut url, value);
                    }
                    "password" => {
                        let _ = quirks::set_password(&mut url, value);
                    }
                    "host" => {
                        let _ = quirks::set_host(&mut url, value);
                    }
                    "hostname" => {
                        let _ = quirks::set_hostname(&mut url, value);
                    }
                    "port" => {
                        let _ = quirks::set_port(&mut url, value);
                    }
                    "pathname" => quirks::set_pathname(&mut url, value),
                    "search" => quirks::set_search(&mut url, value),
                    "hash" => quirks::set_hash(&mut url, value),
                    _ => return Err("unknown URL component".to_owned()),
                }
            }
            Ok(
                json!({"href": url.as_str(), "origin": quirks::origin(&url), "protocol": quirks::protocol(&url),
                "username": quirks::username(&url), "password": quirks::password(&url), "host": quirks::host(&url),
                "hostname": quirks::hostname(&url), "port": quirks::port(&url), "pathname": quirks::pathname(&url),
                "search": quirks::search(&url), "hash": quirks::hash(&url)}),
            )
        }
        "queryParse" => Ok(json!(
            url::form_urlencoded::parse(text(&arg, "input")?.as_bytes())
                .into_owned()
                .collect::<Vec<_>>()
        )),
        "queryString" => {
            let mut encoded = url::form_urlencoded::Serializer::new(String::new());
            for pair in arg.as_array().ok_or("expected query pairs")? {
                let pair = pair
                    .as_array()
                    .filter(|p| p.len() == 2)
                    .ok_or("expected name/value pair")?;
                encoded.append_pair(
                    pair[0].as_str().ok_or("expected query name")?,
                    pair[1].as_str().ok_or("expected query value")?,
                );
            }
            Ok(json!(encoded.finish()))
        }
        "encode" => Ok(json!(text(&arg, "text")?.as_bytes())),
        "decode" => {
            let data = bytes(&arg["bytes"])?;
            let decoded = if arg["fatal"] == true {
                std::str::from_utf8(&data)
                    .map_err(|_| "The encoded data was not valid UTF-8".to_owned())?
                    .to_owned()
            } else {
                String::from_utf8_lossy(&data).into_owned()
            };
            Ok(json!(if arg["ignoreBOM"] == true {
                decoded.as_str()
            } else {
                decoded.strip_prefix('\u{feff}').unwrap_or(&decoded)
            }))
        }
        "fileSize" => Ok(json!(
            std::fs::metadata(text(&arg, "path")?)
                .map_err(|e| e.to_string())?
                .len()
        )),
        "fileExists" => Ok(json!(Path::new(text(&arg, "path")?).is_file())),
        _ => Err(format!("unsupported runtime operation {op}")),
    }
}

async fn asynchronous(op: &str, raw: &str) -> Result<Value, String> {
    let arg = argument(raw)?;
    match op {
        "sleep" => {
            let milliseconds = arg["ms"].as_f64().unwrap_or(0.0);
            if milliseconds.is_finite() && milliseconds > 0.0 {
                tokio::time::sleep(Duration::from_secs_f64(
                    (milliseconds / 1000.0).min(2_147_483.647),
                ))
                .await;
            }
            Ok(Value::Null)
        }
        "fetch" => {
            let url = Url::parse(text(&arg, "url")?).map_err(|e| e.to_string())?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err("fetch supports http and https URLs".to_owned());
            }
            if !url.username().is_empty() || url.password().is_some() {
                return Err("fetch URLs cannot contain credentials".to_owned());
            }
            let redirect = arg["redirect"].as_str().unwrap_or("follow");
            let policy = match redirect {
                "follow" => reqwest::redirect::Policy::limited(20),
                "manual" | "error" => reqwest::redirect::Policy::none(),
                _ => return Err("invalid redirect option".to_owned()),
            };
            let client = reqwest::Client::builder()
                .redirect(policy)
                .build()
                .map_err(|e| e.to_string())?;
            let method = reqwest::Method::from_bytes(text(&arg, "method")?.as_bytes())
                .map_err(|e| e.to_string())?;
            let mut request = client.request(method, url.clone());
            for pair in arg["headers"].as_array().ok_or("invalid headers")? {
                let pair = pair
                    .as_array()
                    .filter(|p| p.len() == 2)
                    .ok_or("invalid header pair")?;
                request = request.header(
                    pair[0].as_str().ok_or("invalid header name")?,
                    pair[1].as_str().ok_or("invalid header value")?,
                );
            }
            if !arg["body"].is_null() {
                request = request.body(bytes(&arg["body"])?);
            }
            let response = request.send().await.map_err(|e| e.to_string())?;
            if redirect == "error"
                && matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308)
            {
                return Err("fetch encountered a redirect".to_owned());
            }
            let status = response.status();
            let final_url = response.url().to_string();
            let headers = response
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_owned(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect::<Vec<_>>();
            let body = response.bytes().await.map_err(|e| e.to_string())?;
            Ok(
                json!({"status": status.as_u16(), "statusText": status.canonical_reason().unwrap_or(""),
                "headers": headers, "url": final_url, "redirected": final_url != url.as_str(), "bytes": body.as_ref()}),
            )
        }
        "readFile" => Ok(json!(
            tokio::fs::read(text(&arg, "path")?)
                .await
                .map_err(|e| e.to_string())?
        )),
        "writeFile" => {
            let data = bytes(&arg["bytes"])?;
            tokio::fs::write(text(&arg, "path")?, &data)
                .await
                .map_err(|e| e.to_string())?;
            Ok(json!(data.len()))
        }
        _ => Err(format!("unsupported runtime operation {op}")),
    }
}

/// A separate signal listener can interrupt QuickJS even while a snippet occupies the executor's thread.
pub(super) struct Interrupt {
    pub flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub event: std::sync::Arc<tokio::sync::Notify>,
    finish: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Interrupt {
    pub fn new() -> Result<Self, String> {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        let flag = Arc::new(AtomicBool::new(false));
        let event = Arc::new(tokio::sync::Notify::new());
        let (finish, done) = tokio::sync::oneshot::channel();
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let signal_flag = flag.clone();
        let signal_event = event.clone();
        let thread = std::thread::Builder::new()
            .name("bay-exec-interrupt".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready.send(Err(error.to_string()));
                        return;
                    }
                };
                runtime.block_on(async move {
                    let mut signal = match crate::signals::Interrupt::new() {
                        Ok(signal) => signal,
                        Err(error) => {
                            let _ = ready.send(Err(error.to_string()));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(()));
                    tokio::select! {
                        _ = done => {},
                        _ = signal.wait() => {
                            signal_flag.store(true, Ordering::SeqCst);
                            signal_event.notify_one();
                        }
                    }
                });
            })
            .map_err(|e| e.to_string())?;
        let mut interrupt = Self {
            flag,
            event,
            finish: Some(finish),
            thread: Some(thread),
        };
        if let Err(error) = started.recv().map_err(|e| e.to_string())? {
            interrupt.stop();
            return Err(error);
        }
        Ok(interrupt)
    }

    fn stop(&mut self) {
        if let Some(finish) = self.finish.take() {
            let _ = finish.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        self.stop();
    }
}
