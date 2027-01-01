//! An explicit report sends only the supplied text and named files. Files are
//! read once, with a hard cap, so their contents cannot change during upload.
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::Duration,
};

use bay_cli::output::{fail, say};
use bay_telemetry::{
    MAX_DOC, STATE_DOC,
    feedback::{Attachment, Created, Report},
    keys,
};
use reqwest::{Client, Response, redirect::Policy};
use url::Url;

fn install_id(dir: &Path) -> Option<String> {
    let path = dir.join(STATE_DOC);
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut state = String::new();
    file.take(MAX_DOC as u64 + 1)
        .read_to_string(&mut state)
        .ok()?;
    if state.len() > MAX_DOC {
        return None;
    }
    let mut client = bay_telemetry::Client::read(Some(&state), None);
    client.expire_watch(chrono::Utc::now().timestamp_millis() as f64, 0.);
    client.saved.install_id
}

fn endpoint(isolated: bool) -> Option<Url> {
    let value = bay_telemetry::collector(
        cfg!(debug_assertions),
        isolated,
        std::env::var("BAY_TEST_TELEMETRY_ENDPOINT").ok().as_deref(),
    )?;
    Url::parse(&value).ok()
}

#[derive(clap::Args)]
pub struct Args {
    /// short summary (up to 67 characters)
    #[arg(long)]
    title: String,
    /// type of report
    #[arg(long, default_value="bug",value_parser=["bug","slow","idea","other"])]
    kind: String,
    /// attach a file (up to 10 MB each, repeat up to 8 times)
    #[arg(long = "attach", value_name = "FILE")]
    files: Vec<PathBuf>,
    /// what happened (up to 4,000 characters)
    description: String,
}

fn prepare(args: Args) -> Result<(Report, Vec<Vec<u8>>), String> {
    let mut report = Report {
        title: args.title,
        description: args.description,
        kind: args.kind,
        contact: None,
        install_id: None,
        watch: false,
        attachments: vec![],
    };
    report.validate()?;
    if args.files.len() > 8 {
        return Err("Attach up to 8 files.".into());
    }
    let mut contents = Vec::new();
    for (i, path) in args.files.into_iter().enumerate() {
        if !path.is_file() {
            return Err("Each attachment must be a regular file.".into());
        }
        let file = File::open(path).map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(10_000_001)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        // Local names can contain personal information. Use a neutral upload name.
        report.attachments.push(Attachment {
            name: format!("attachment-{}.bin", i + 1),
            kind: "other".into(),
            bytes: bytes.len() as u64,
        });
        report.validate()?;
        contents.push(bytes);
    }
    Ok((report, contents))
}

async fn send(request: reqwest::RequestBuilder) -> Result<Response, String> {
    let response = request
        .header("X-Bay-Key", keys::CLI)
        .send()
        .await
        .map_err(|_| "Cannot reach Bay's feedback service.")?;
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(format!("Feedback service returned {}.", response.status()))
    }
}

async fn submit(args: Args) -> Result<String, String> {
    let (mut report, contents) = prepare(args)?;
    let root = bay_cli::endpoint::data_root(None);
    let isolated = bay_cli::endpoint::explicit_data_root(None).is_some();
    let mut url = endpoint(isolated)
        .ok_or("Debug and isolated copies require a loopback BAY_TEST_TELEMETRY_ENDPOINT.")?;
    url.set_path("/api/feedback");
    report.install_id = install_id(&bay_cli::browsing::documents_root(&root));
    let mut builder = Client::builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(60));
    if isolated {
        builder = builder.no_proxy();
    }
    let client = builder
        .build()
        .map_err(|_| "Could not start the feedback client.")?;
    let created: Created = send(client.post(url.clone()).json(&report))
        .await?
        .json()
        .await
        .map_err(|_| "Invalid feedback response.")?;
    if !created.id.starts_with("FB-")
        || !created
            .id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err("Invalid report reference.".into());
    }
    for (file, bytes) in report.attachments.iter().zip(contents) {
        let path = format!("/api/feedback/{}/files/{}", created.id, file.name);
        if created.upload_urls.get(&file.name) != Some(&path) {
            return Err("Invalid upload path.".into());
        }
        url.set_path(&path);
        send(
            client
                .put(url.clone())
                .bearer_auth(&created.upload_token)
                .body(bytes),
        )
        .await?;
    }
    url.set_path(&format!("/api/feedback/{}/complete", created.id));
    let complete = || send(client.post(url.clone()).bearer_auth(&created.upload_token));
    if complete().await.is_err() {
        complete().await?;
    }
    Ok(format!("{} · {}", created.id, created.name))
}

pub async fn run(args: Args) -> i32 {
    match submit(args).await {
        Ok(receipt) => {
            say(&receipt);
            0
        }
        Err(error) => fail(1, &format!("bay feedback: {error}")).status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_include_a_local_path_in_the_submission() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("secret.txt");
        std::fs::write(&path, b"test").unwrap();
        let args = || Args {
            kind: "bug".into(),
            title: "Title".into(),
            description: "Example".into(),
            files: vec![path.clone()],
        };
        let (report, contents) = prepare(args()).unwrap();
        assert_eq!(contents[0], b"test");
        assert_eq!(report.attachments[0].bytes, 4);
        assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
        File::create(&path).unwrap().set_len(10_000_001).unwrap();
        assert!(prepare(args()).is_err());
    }
}
