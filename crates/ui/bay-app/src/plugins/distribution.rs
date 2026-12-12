//! The CLI and Settings share staging, native review, and the activation path.
//! Keep disk and signature work off the UI thread. Fetch only after metadata
//! validation, with no cookies or redirect to a different endpoint.
use super::*;
use crate::prompts::{ConfirmOptions, when_confirmed};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use bay_plugins::release;
use bay_runtime::{
    plugin_catalog as catalog,
    plugin_install::{self, Prepared},
};
use std::path::Path;

const MAX_DOWNLOAD: usize = 5 * 1024 * 1024;

async fn download(url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let url = catalog::https(url)?;
    if limit == 0 || limit > MAX_DOWNLOAD {
        return Err("Release exceeds the 5 MiB desktop download limit".into());
    }
    let (tx, rx) = oneshot::channel();
    let spec = json!({"url":url,"method":"GET","anonymous":true,"redirects":false,"binary":true,"maxResponseBytes":limit});
    crate::platform::net::request(&spec.to_string(), move |reply| {
        let _ = tx.send(reply);
    });
    let reply = rx.await.ok().flatten().ok_or("Plugin download failed")?;
    let response: Value = serde_json::from_str(&reply).map_err(|_| "Invalid download response")?;
    if response["status"] != 200 || response.get("error").is_some() {
        return Err("Plugin download failed. Check the network and release address.".into());
    }
    STANDARD
        .decode(
            response["bodyBase64"]
                .as_str()
                .ok_or("Missing release body")?,
        )
        .ok()
        .filter(|bytes| bytes.len() <= limit)
        .ok_or_else(|| "Invalid release body".into())
}

enum Input {
    Folder {
        path: PathBuf,
        update: Option<bool>,
        dev: bool,
    },
    Catalog {
        id: String,
        update: bool,
        path: Option<PathBuf>,
        url: Option<String>,
        bay: String,
    },
}

async fn stage(
    input: Input,
    root: PathBuf,
    approvals: PathBuf,
    cx: &mut AsyncApp,
) -> Result<Prepared, String> {
    let (release, bytes, update) = match input {
        Input::Folder { path, update, dev } => {
            return cx
                .background_executor()
                .spawn(async move {
                    let prepared = if dev {
                        plugin_install::prepare_development(&root, &approvals, &path)
                    } else {
                        plugin_install::prepare(&root, &approvals, &path)
                    }
                    .map_err(|e| e.0)?;
                    if let Some(update) = update
                        && update != prepared.baseline().is_some()
                    {
                        return Err(if update {
                            "Install the plugin before updating it"
                        } else {
                            "Already installed. Use Update instead."
                        }
                        .into());
                    }
                    Ok(prepared)
                })
                .await;
        }
        Input::Catalog {
            id,
            update,
            path,
            url,
            bay,
        } => {
            let item = catalog::entry(&id)?;
            let (verified, payload) = if let Some(path) = path {
                cx.background_executor()
                    .spawn(async move { catalog::from_disk(&id, &path, &bay) })
                    .await?
            } else if let Some(url) = url {
                let metadata = download(&url, release::MAX_METADATA).await?;
                let verified = catalog::verify(&id, &metadata, &bay)?;
                let meta = verified.metadata();
                let bytes = download(&meta.url, meta.size).await?;
                (verified, bytes)
            } else {
                let verified = catalog::verify(&id, item.metadata, &bay)?;
                (verified, item.payload.to_vec())
            };
            (verified, payload, update)
        }
    };
    cx.background_executor()
        .spawn(async move { catalog::prepare(&root, &approvals, &release, &bytes, update) })
        .await
}

fn submit(input: Input, cx: &mut App) -> Answer {
    if halted() {
        return Err(HALTED.into());
    }
    writable()?;
    let (root, approvals) = root()
        .zip(approvals())
        .ok_or("Missing plugin data folder")?;
    cx.spawn(async move |cx| {
        let result = stage(input, root, approvals, cx).await;
        cx.update(|cx| match result {
            Ok(prepared) => add::review(prepared, cx),
            Err(e) => add::error(&e, cx),
        });
    })
    .detach();
    Ok(json!({"queued":true}))
}

pub(super) fn folder(path: &Path, cx: &mut App) {
    if let Err(e) = submit(
        Input::Folder {
            path: path.to_owned(),
            update: None,
            dev: false,
        },
        cx,
    ) {
        add::error(&e, cx);
    }
}

fn version() -> Result<String, String> {
    crate::platform::about::version().ok_or_else(|| "Could not determine this Bay version".into())
}

fn remove(id: &str, cx: &mut App) -> Answer {
    let manifest = manifest_of(id)?;
    let options = ConfirmOptions::new(
        "Remove this plugin?",
        &format!(
            "Remove {} ({id}) and its settings, secrets and stored data?",
            manifest.name
        ),
        "Remove Plugin",
    )
    .destructive();
    when_confirmed(add::parent(options, cx), cx, move |cx| {
        if manifest_of(&manifest.id).as_ref() == Ok(&manifest) {
            delete(&manifest.id, cx);
        } else {
            add::error(
                "The plugin changed. Review the installed version and retry.",
                cx,
            );
        }
    });
    Ok(json!({"queued":true}))
}

pub(crate) fn request(op: &str, args: &Value, cx: &mut App) -> Answer {
    if op == "catalog" {
        let bay = version()?;
        return catalog::CATALOG.iter().map(|item|{
            let verified=catalog::verify(item.id,item.metadata,&bay)?;
            let m=verified.metadata();
            Ok(json!({"id":item.id,"name":item.name,"description":item.description,"publisher":m.publisher,"version":m.version,"sha256":m.package_sha256,"installed":manifest_of(item.id).ok().map(|m|m.version)}))
        }).collect::<Result<Vec<_>,String>>().map(Value::Array);
    }
    if !loaded() {
        return Err("Bay is still loading plugins".into());
    }
    let id = args["id"].as_str();
    if op == "remove" {
        return remove(id.ok_or("Missing plugin id")?, cx);
    }
    let path = args["path"].as_str().map(PathBuf::from);
    let update = op == "update";
    let input = match (op, id) {
        ("install" | "update", Some(id)) => {
            catalog::entry(id)?;
            Input::Catalog {
                id: id.into(),
                update,
                path,
                url: args["url"].as_str().map(str::to_owned),
                bay: version()?,
            }
        }
        ("dev" | "install" | "update", None) => Input::Folder {
            path: path.ok_or("Missing plugin folder")?,
            update: (op != "dev").then_some(update),
            dev: op == "dev",
        },
        _ => return Err("Invalid plugin request".into()),
    };
    submit(input, cx)
}

pub(crate) fn select(id: &str, update: bool, cx: &mut App) {
    if let Err(e) = request(
        if update { "update" } else { "install" },
        &json!({"id":id}),
        cx,
    ) {
        add::error(&e, cx);
    }
}

pub(crate) fn versions() -> &'static BTreeMap<&'static str, String> {
    static VERSIONS: std::sync::OnceLock<BTreeMap<&'static str, String>> =
        std::sync::OnceLock::new();
    VERSIONS.get_or_init(|| {
        let Ok(bay) = version() else {
            return BTreeMap::new();
        };
        catalog::CATALOG
            .iter()
            .filter_map(|e| {
                let item = catalog::verify(e.id, e.metadata, &bay).ok()?;
                Some((e.id, item.metadata().version.clone()))
            })
            .collect()
    })
}
