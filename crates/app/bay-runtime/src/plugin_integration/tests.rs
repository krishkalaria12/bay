use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use bay_plugins::files::check_package;
use ed25519_dalek::{Signature, VerifyingKey};
use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/plugins/page-integration")
}
fn registration() -> Value {
    json!({"origin":"https://example.com","world":"ISOLATED","extension":"extension/manifest.json"})
}

#[test]
fn staged_assets_are_inert_until_published_and_data_identity_is_stable() {
    let path = fixture();
    let package = check_package(&path).unwrap();
    let base = tempfile::tempdir().unwrap();
    let prepare = |profile| {
        stage(
            &path,
            &package,
            base.path(),
            profile,
            registration(),
            || true,
        )
        .unwrap()
    };
    let mut integration = prepare("work");
    assert!(!integration.path().exists());
    integration.publish().unwrap();
    assert!(integration.publish().is_err());
    let read = |file| fs::read_to_string(integration.path().join(file)).unwrap();
    let manifest: Value = serde_json::from_str(&read("manifest.json")).unwrap();
    assert_eq!(manifest["permissions"], json!(["scripting"]));
    assert_eq!(manifest["incognito"], "not_allowed");
    assert_eq!(manifest["content_scripts"][0]["js"], json!(["gate.js"]));
    assert!(manifest.get("externally_connectable").is_none());
    assert!(!read("gate.js").contains("127.0.0.1"));
    assert_eq!(
        read("asset0.js"),
        fs::read_to_string(path.join("extension/highlight.js")).unwrap()
    );
    let first = read("worker.js");
    let mut rollback = prepare("work");
    assert_eq!(integration.path(), rollback.path());
    assert_ne!(integration.path(), prepare("home").path());
    rollback.publish().unwrap();
    assert_ne!(first, read("worker.js"));
}

#[test]
fn direct_assets_need_separate_exact_grants() {
    let path = fixture();
    let package = check_package(&path).unwrap();
    let base = tempfile::tempdir().unwrap();
    let prepare = |args| stage(&path, &package, base.path(), "", args, || true);
    let args = json!({"origin":"https://example.com","world":"ISOLATED","script":"extension/highlight.js","style":"extension/highlight.css"});
    assert!(prepare(args.clone()).is_ok());
    for (key, value) in [
        ("origin", "https://example.com:8443"),
        ("origin", "https://*.example.com"),
        ("world", "MAIN"),
        ("script", "main.js"),
        ("style", "../outside.css"),
        ("extension", "extension/manifest.json"),
        ("extra", "true"),
    ] {
        let mut request = args.clone();
        request[key] = json!(value);
        assert!(prepare(request).is_err(), "{key} {value}");
    }
}

#[test]
fn refuses_mutated_bytes_and_manifest_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("plugin");
    fs::create_dir_all(source.join("extension")).unwrap();
    for file in [
        "manifest.json",
        "main.js",
        "extension/manifest.json",
        "extension/highlight.css",
        "extension/highlight.js",
    ] {
        fs::copy(fixture().join(file), source.join(file)).unwrap();
    }
    let prepare = |pkg: &Package| stage(&source, pkg, tmp.path(), "", registration(), || true);
    let package = check_package(&source).unwrap();
    fs::write(source.join("extension/highlight.js"), "changed").unwrap();
    assert!(prepare(&package).is_err());
    let file = source.join("extension/manifest.json");
    let original: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    for (pointer, value) in [
        ("/permissions", json!(["tabs"])),
        ("/background", json!({"service_worker":"highlight.js"})),
        ("/content_scripts/0/world", json!("MAIN")),
        ("/content_scripts/0/matches", json!(["<all_urls>"])),
        ("/content_scripts/0/js", json!(["../main.js"])),
    ] {
        let mut ext = original.clone();
        if let Some(field) = ext.pointer_mut(pointer) {
            *field = value;
        } else {
            ext[&pointer[1..]] = value;
        }
        fs::write(&file, ext.to_string()).unwrap();
        assert!(
            prepare(&check_package(&source).unwrap()).is_err(),
            "{pointer}"
        );
    }
}

#[test]
fn lease_requires_armed_extension_and_live_grant_and_signs_only_fresh_challenges() {
    let allowed = Arc::new(AtomicBool::new(true));
    let flag = allowed.clone();
    let lease = lease::Lease::new(move || flag.load(Ordering::Acquire)).unwrap();
    let url = url::Url::parse(lease.config["url"].as_str().unwrap()).unwrap();
    let id = "abcdefghijklmnopabcdefghijklmnop";
    let origin = format!("chrome-extension://{id}");
    let nonce = "0123456789abcdef0123456789abcdef";
    let request = |origin: &str, nonce: &str| {
        let mut socket = TcpStream::connect(("127.0.0.1", url.port().unwrap())).ok()?;
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(1)))
            .unwrap();
        write!(
            socket,
            "POST {}{nonce} HTTP/1.1\r\nOrigin: {origin}\r\n\r\n",
            url.path()
        )
        .ok()?;
        let mut response = String::new();
        socket.read_to_string(&mut response).ok()?;
        let body = response.split_once("\r\n\r\n")?.1;
        Signature::from_slice(&STANDARD.decode(body).ok()?).ok()
    };
    assert!(request(&origin, nonce).is_none());
    assert!(!lease.arm("invalid"));
    assert!(lease.arm(id));
    assert!(!lease.arm(id));
    assert!(request("https://example.com", nonce).is_none());
    assert!(request(&origin, "arbitrary").is_none());
    let signature = request(&origin, nonce).unwrap();
    let public = STANDARD
        .decode(lease.config["key"].as_str().unwrap())
        .unwrap();
    let key = VerifyingKey::from_bytes(public.first_chunk().unwrap()).unwrap();
    key.verify_strict(nonce.as_bytes(), &signature).unwrap();
    assert!(key.verify_strict(b"other", &signature).is_err());
    allowed.store(false, Ordering::Release);
    assert!(request(&origin, nonce).is_none());
    drop(lease);
    assert!(request(&origin, nonce).is_none());
}
