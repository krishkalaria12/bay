//! A report uses the same anonymous, redirect-free platform transport as
//! diagnostics. The Chromium host allows 5 MiB per request, also R2's minimum
//! non-final part size. File bytes stay immutable between retries.
use super::File;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bay_telemetry::{
    feedback::{Created, Report},
    keys,
};
use gpui::BackgroundExecutor;
use serde_json::{Value, json};
use std::time::Duration;

const PART: usize = 5 * 1024 * 1024;

pub struct Submission {
    pub report: Report,
    pub files: Vec<File>,
    created: Option<Created>,
    next_file: usize,
    next_part: usize,
    pub retries: u32,
    pub epoch: u64,
}

fn endpoint() -> Result<String, &'static str> {
    let collector = crate::telemetry::endpoint().ok_or("unsupported")?;
    let url = url::Url::parse(&collector)
        .and_then(|url| url.join("/api/feedback"))
        .map_err(|_| "unsupported")?;
    Ok(url.to_string())
}

async fn request(
    mut args: Value,
    token: Option<&str>,
    executor: &BackgroundExecutor,
    epoch: u64,
    retries: &mut u32,
) -> Result<String, &'static str> {
    let mut headers = vec![["X-Bay-Key".to_owned(), keys::DESKTOP.to_owned()]];
    if let Some(token) = token {
        headers.push(["Authorization".into(), format!("Bearer {token}")]);
    }
    if args.get("body").is_some() {
        headers.push(["Content-Type".into(), "application/json".into()]);
    }
    args["headers"] = json!(headers);
    args["redirects"] = json!(false);
    args["anonymous"] = json!(true);
    args["maxResponseBytes"] = json!(65536);
    let wire = args.to_string();
    drop(args);
    let mut retried = false;
    loop {
        if epoch != crate::telemetry::choice_epoch() {
            return Err("rejected");
        }
        let (tx, rx) = futures::channel::oneshot::channel();
        crate::platform::net::request(&wire, move |response| {
            let _ = tx.send(response);
        });
        let response = rx
            .await
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .ok_or("offline")?;
        if !retried && token.is_some() && response["status"] == 429 {
            let seconds = response["headers"]["retry-after"]
                .as_str()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(10)
                .clamp(1, 60);
            executor.timer(Duration::from_secs(seconds)).await;
            *retries += 1;
            retried = true;
            continue;
        }
        return match response["status"].as_u64().unwrap_or_default() {
            200..=299 => Ok(response["body"].as_str().unwrap_or_default().into()),
            0 => Err("offline"),
            410 => Err("expired"),
            429 => Err("rate_limited"),
            507 => Err("storage"),
            500..=599 => Err("server"),
            _ => Err("rejected"),
        };
    }
}

impl Submission {
    pub fn new(report: Report, files: Vec<File>, epoch: u64) -> Self {
        Self {
            report,
            files,
            epoch,
            created: None,
            next_file: 0,
            next_part: 0,
            retries: 0,
        }
    }

    /// Resume at the first unacknowledged part. Completion itself is idempotent.
    pub async fn submit(&mut self, executor: &BackgroundExecutor) -> Result<String, &'static str> {
        let url = endpoint()?;
        if self.created.is_none() {
            let body = serde_json::to_string(&self.report).map_err(|_| "rejected")?;
            let response = request(
                json!({"method":"POST","url":url,"body":body}),
                None,
                executor,
                self.epoch,
                &mut self.retries,
            )
            .await?;
            let created: Created = serde_json::from_str(&response).map_err(|_| "server")?;
            if !created
                .id
                .strip_prefix("FB-")
                .is_some_and(|id| id.len() == 16 && id.bytes().all(|v| v.is_ascii_hexdigit()))
            {
                return Err("server");
            }
            self.created = Some(created);
        }
        let created = self.created.as_ref().ok_or("server")?;
        let base = format!("{url}/{}", created.id);
        for file in &self.files[self.next_file..] {
            let name = &file.meta.name;
            let path = format!("/api/feedback/{}/files/{name}", created.id);
            if created.upload_urls.get(name) != Some(&path) {
                return Err("server");
            }
            let parts = file.data.len().div_ceil(PART);
            for index in self.next_part..parts {
                let data = file.data.clone();
                let mut target = format!("{base}/files/{name}");
                if parts > 1 {
                    target.push_str(&format!("?part={}", index + 1));
                    executor.timer(Duration::from_secs(1)).await;
                }
                let body = executor
                    .spawn(async move {
                        STANDARD.encode(&data[index * PART..data.len().min((index + 1) * PART)])
                    })
                    .await;
                request(
                    json!({"method":"PUT","url":target,"bodyBase64":body}),
                    Some(&created.upload_token),
                    executor,
                    self.epoch,
                    &mut self.retries,
                )
                .await?;
                self.next_part += 1;
            }
            self.next_file += 1;
            self.next_part = 0;
        }
        request(
            json!({"method":"POST","url":format!("{base}/complete")}),
            Some(&created.upload_token),
            executor,
            self.epoch,
            &mut self.retries,
        )
        .await?;
        Ok(created.id.clone())
    }
}
