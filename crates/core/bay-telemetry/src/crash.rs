//! Reduce Apple's incident reports to typed numeric facts. Never retain free-form
//! exception messages, paths, register contents, thread names or symbol strings.
use serde_json::{Value, json};
use std::collections::HashSet;

pub const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 24;
const MAX_FRAMES: usize = 17;

/// Stable grouping for a release, using only the inspected frames and fixed labels.
pub fn signature(kind: &str, frames: &[Value]) -> String {
    let mut hash = 0xcbf29ce484222325_u64;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
        }
    };
    feed(kind.as_bytes());
    for frame in frames.iter().take(8) {
        feed(frame["image_uuid"].as_str().unwrap_or_default().as_bytes());
        feed(&frame["offset"].as_u64().unwrap_or_default().to_le_bytes());
    }
    format!("{hash:016x}")
}

#[derive(Default)]
pub struct PanicBudget(HashSet<String>);
impl PanicBudget {
    pub fn accept(&mut self, key: String) -> bool {
        self.0.len() < 25 && self.0.insert(key)
    }
}

pub fn exception(source: &'static str, frames: &[Value]) -> Value {
    let frames = &frames[..frames.len().min(64)];
    json!({
        "$exception_level":"fatal", "source":source,
        "$exception_list":json!([{"type":source,"value":source,"mechanism":"unhandled"}]).to_string(),
        "frames":json!(frames).to_string(),"signature":signature(source,frames)
    })
}

fn process(path: &str, bundle: &str) -> Option<(&'static str, &'static str)> {
    const APP: &str = "/Bay.app/Contents/";
    const DEV: &str = "/Bay GPUI.app/Contents/";
    if path.split('/').any(|part| part == "..") {
        return None;
    }
    if bundle == "in.krishkalaria.bay" && path.ends_with("/Bay.app/Contents/MacOS/Bay") {
        return Some(("browser", APP));
    }
    if bundle == "in.krishkalaria.bay.gpui" && path.ends_with("/Bay GPUI.app/Contents/MacOS/bay") {
        return Some(("browser", DEV));
    }
    if !matches!(
        bundle,
        "in.krishkalaria.bay.helper"
            | "in.krishkalaria.bay.helper.renderer"
            | "in.krishkalaria.bay.framework.AlertNotificationService"
    ) {
        return None;
    }
    let app = [APP, DEV]
        .into_iter()
        .find(|a| path.contains(&format!("{a}Frameworks/Chromium Framework.framework/")))?;
    let (_, name) = path.rsplit_once("/Helpers/")?;
    let (helper, executable) = name.split_once(".app/Contents/MacOS/")?;
    if helper != executable || !helper.starts_with("Chromium Helper") || helper.contains('/') {
        return None;
    }
    let kind = if helper.ends_with("Renderer)") {
        "renderer"
    } else if helper.ends_with("GPU)") {
        "gpu"
    } else if helper.ends_with("Network)") {
        "network"
    } else {
        "other"
    };
    Some((kind, app))
}

fn identifier(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    (s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        }))
    .then(|| s.to_ascii_uppercase())
}

fn version(v: &Value) -> Option<&str> {
    v.as_str().filter(|v| {
        !v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    })
}

pub fn parse_ips(bytes: &[u8], minutes_ago: u64) -> Option<Value> {
    if bytes.len() > MAX_REPORT_BYTES {
        return None;
    }
    // .ips consists of a one-line metadata object and a JSON incident body.
    let mut records = serde_json::Deserializer::from_slice(bytes).into_iter::<Value>();
    let header = records.next()?.ok()?;
    let report = records.next()?.ok()?;
    let bundle = report["bundleInfo"]["CFBundleIdentifier"]
        .as_str()
        .or_else(|| header["bundleID"].as_str())?;
    if header["bundleID"].as_str().is_some_and(|id| id != bundle) {
        return None;
    }
    let path = report["procPath"].as_str()?;
    let (kind, app) = process(path, bundle)?;
    let root = path.split_once(app)?.0;
    let prefix = format!("{root}{app}");
    let images = report["usedImages"].as_array()?;
    let mut bundled = Vec::new();
    let mut known = std::collections::BTreeMap::new();
    for (i, image) in images.iter().enumerate() {
        let Some(path) = image["path"].as_str().and_then(|p| p.strip_prefix(&prefix)) else {
            continue;
        };
        if path.split('/').any(|s| s == "..") {
            continue;
        }
        let name = match path {
            "MacOS/Bay" | "MacOS/bay" => "browser",
            p if p.starts_with("Frameworks/Chromium Framework.framework/") => "engine",
            _ => continue,
        };
        let Some(uuid) = identifier(&image["uuid"]) else {
            continue;
        };
        bundled.push(json!({"image_uuid":uuid,"name":name}));
        known.insert(i, uuid);
        if bundled.len() == MAX_IMAGES {
            break;
        }
    }
    let thread = report["faultingThread"].as_u64()?;
    let crashed = report["threads"]
        .as_array()?
        .get(usize::try_from(thread).ok()?)?;
    let frames: Vec<Value> = crashed["frames"]
        .as_array()?
        .iter()
        .filter_map(|frame| {
            let index = usize::try_from(frame["imageIndex"].as_u64()?).ok()?;
            let uuid = known.get(&index)?;
            let offset = frame["imageOffset"].as_u64()?;
            (offset < images[index]["size"].as_u64().unwrap_or(u32::MAX.into()))
                .then(|| json!({"image_uuid":uuid,"offset":offset}))
        })
        .take(MAX_FRAMES)
        .collect();
    let mut properties = exception("macos", &frames);
    properties["crash_process"] = json!(kind);
    properties["crash_thread"] = json!(thread);
    properties["crashed_minutes_ago"] = json!(minutes_ago);
    properties["images"] = json!(bundled).to_string().into();
    let ex = &report["exception"];
    for (name, v, choices) in [
        (
            "crash_type",
            &ex["type"],
            &[
                "EXC_BAD_ACCESS",
                "EXC_BAD_INSTRUCTION",
                "EXC_BREAKPOINT",
                "EXC_CRASH",
                "EXC_GUARD",
                "EXC_RESOURCE",
                "EXC_ARITHMETIC",
                "EXC_CORPSE_NOTIFY",
                "EXC_SOFTWARE",
            ][..],
        ),
        (
            "crash_signal",
            &ex["signal"],
            &[
                "SIGABRT", "SIGBUS", "SIGKILL", "SIGSEGV", "SIGILL", "SIGTRAP", "SIGFPE", "SIGSYS",
                "SIGTERM",
            ],
        ),
        (
            "crash_namespace",
            &report["termination"]["namespace"],
            &[
                "SIGNAL",
                "CODESIGNING",
                "DYLD",
                "WATCHDOG",
                "RUNNINGBOARD",
                "RESOURCE",
                "GUARD",
                "FRONTBOARD",
                "EXC",
            ],
        ),
    ] {
        if let Some(s) = v.as_str().filter(|s| choices.contains(s)) {
            properties[name] = json!(s);
        }
    }
    if let Some(code) = report["termination"]["code"].as_i64() {
        properties["crash_code"] = json!(code);
    }
    if let Some(uptime) = report["uptime"].as_u64() {
        properties["crash_uptime"] = json!(uptime);
    }
    if ex["type"] == "EXC_BAD_ACCESS"
        && let Some(address) = ex["rawCodes"][1].as_u64()
    {
        properties["crash_near_null"] = json!(address < 4096);
    }
    for (field, key) in [
        ("crashed_version", "CFBundleShortVersionString"),
        ("crashed_build", "CFBundleVersion"),
    ] {
        if let Some(v) = version(&report["bundleInfo"][key]) {
            properties[field] = json!(v);
        }
    }
    properties["signature"] = json!(signature(
        properties["crash_type"].as_str().unwrap_or(kind),
        &frames
    ));
    Some(properties)
}

/// The saved queue is untrusted. Parse, check and re-encode nested attributes
/// so a forged diagnostic cannot hide arbitrary strings in a JSON blob.
pub fn validated(key: &str, text: &str) -> Option<String> {
    if text.len() > 8192 {
        return None;
    }
    match key {
        "signature" => {
            return (text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| text.to_ascii_lowercase());
        }
        "crashed_version" | "crashed_build" => return version(&json!(text)).map(str::to_owned),
        "crash_type" | "crash_signal" | "crash_namespace" => {
            return (!text.is_empty()
                && text.len() <= 40
                && text
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
            .then(|| text.to_owned());
        }
        "frames" | "images" | "samples" | "$exception_list" => {}
        _ => return None,
    }
    let items: Vec<Value> = serde_json::from_str(text).ok()?;
    if key == "$exception_list" {
        if items.len() != 1 {
            return None;
        }
        let kind = items[0]["type"].as_str()?;
        return (matches!(kind, "panic" | "macos")
            && items[0] == json!({"type":kind,"value":kind,"mechanism":"unhandled"}))
        .then(|| json!(items).to_string());
    }
    if items.len() > if key == "images" { MAX_IMAGES } else { 64 } {
        return None;
    }
    for item in &items {
        if item.as_object()?.len() != 2 {
            return None;
        }
        identifier(&item["image_uuid"])?;
        if key == "images" {
            if !matches!(item["name"].as_str()?, "browser" | "engine" | "third party") {
                return None;
            }
        } else if item["offset"].as_u64()? > u64::from(u32::MAX) {
            return None;
        }
    }
    Some(json!(items).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Value {
        json!({
            "procPath":"/Users/name/Bay.app/Contents/MacOS/Bay",
            "bundleInfo":{"CFBundleIdentifier":"in.krishkalaria.bay","CFBundleVersion":"123"},
            "exception":{"signal":"SIGSEGV","type":"EXC_BAD_ACCESS","rawCodes":[1,20],"message":"https://private.example"},
            "faultingThread":0,
            "threads":[{"frames":[{"imageIndex":1,"imageOffset":1},{"imageIndex":0,"imageOffset":20,"symbol":"secret"}]}],
            "usedImages":[{"path":"/Users/name/Bay.app/Contents/MacOS/Bay","uuid":"3b44f994-1f59-4685-a8cb-51339fb49781"},{"path":"/Users/name/secret.dylib","uuid":"3b44f994-1f59-4685-a8cb-51339fb49782"}]
        })
    }
    fn parse(body: Value) -> Option<Value> {
        parse_ips(format!("{{}}\n{body}").as_bytes(), 3)
    }
    #[test]
    fn keeps_only_bundled_frames() {
        let report = parse(fixture()).unwrap();
        assert_eq!(report["crash_near_null"], true);
        assert_eq!(report["crashed_build"], "123");
        assert_eq!(
            report["frames"],
            r#"[{"image_uuid":"3B44F994-1F59-4685-A8CB-51339FB49781","offset":20}]"#
        );
        for secret in ["Users", "secret", "private.example"] {
            assert!(!report.to_string().contains(secret));
        }
    }
    #[test]
    fn requires_both_path_and_bundle() {
        let mut v = fixture();
        v["procPath"] = json!("/Applications/Other.app/Contents/MacOS/Bay");
        assert!(parse(v).is_none());
        let mut v = fixture();
        v["bundleInfo"]["CFBundleIdentifier"] = json!("com.example.other");
        assert!(parse(v).is_none());
        assert!(parse_ips(&vec![0; MAX_REPORT_BYTES + 1], 0).is_none());
    }
    #[test]
    fn rejects_extra_frame_fields() {
        let f = json!({"image_uuid":"3B44F994-1F59-4685-A8CB-51339FB49781","offset":20});
        assert!(validated("frames", &json!([f]).to_string()).is_some());
        let mut f = f;
        f["path"] = json!("/Users/secret");
        assert!(validated("frames", &json!([f]).to_string()).is_none());
        assert!(
            validated(
                "$exception_list",
                r#"[{"type":"panic","value":"secret","mechanism":"unhandled"}]"#
            )
            .is_none()
        );
    }
    #[test]
    fn panic_budget_is_bounded_and_deduplicated() {
        let mut b = PanicBudget::default();
        for i in 0..26 {
            assert_eq!(b.accept(i.to_string()), i < 25);
            assert!(!b.accept(i.to_string()));
        }
    }
}
