//! Reduce Apple's incident reports to typed numeric facts. Never retain free-form
//! exception messages, paths, register contents, thread names or symbol strings.
use crate::ids;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};

pub const MAX_REPORT_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGES: usize = 24;
const MAX_FRAMES: usize = 17;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IpsReport {
    proc_path: String,
    used_images: Vec<IpsImage>,
    faulting_thread: u64,
    threads: Vec<IpsThread>,
    #[serde(default)]
    bundle_info: Value,
    #[serde(default)]
    exception: Value,
    #[serde(default)]
    termination: Value,
    uptime: Option<Value>,
}

#[derive(Deserialize, Default)]
struct IpsImage {
    path: Option<String>,
    uuid: Option<String>,
    size: Option<u64>,
}

#[derive(Deserialize)]
struct IpsThread {
    frames: Option<Vec<IpsFrame>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct IpsFrame {
    image_index: Option<u64>,
    image_offset: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    image_uuid: String,
    offset: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    image_uuid: String,
    name: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExceptionEntry {
    mechanism: String,
    #[serde(rename = "type")]
    kind: String,
    value: String,
}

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
        "$exception_level": "fatal", "source": source,
        "$exception_list": json!([{"type": source, "value": source, "mechanism": "unhandled"}]).to_string(),
        "frames": json!(frames).to_string(), "signature": signature(source, frames)
    })
}

fn process(path: &str, bundle: &str) -> Option<(&'static str, &'static str)> {
    const APP: &str = "/Bay.app/Contents/";
    const DEV: &str = "/Bay GPUI.app/Contents/";
    if path.split('/').any(|p| p == "..") {
        return None;
    }
    match bundle {
        "in.krishkalaria.bay" if path.ends_with("/Bay.app/Contents/MacOS/Bay") => {
            return Some(("browser", APP));
        }
        "in.krishkalaria.bay.gpui" if path.ends_with("/Bay GPUI.app/Contents/MacOS/bay") => {
            return Some(("browser", DEV));
        }
        "in.krishkalaria.bay.helper"
        | "in.krishkalaria.bay.helper.renderer"
        | "in.krishkalaria.bay.framework.AlertNotificationService" => {}
        _ => return None,
    }
    let app = [APP, DEV]
        .into_iter()
        .find(|a| path.contains(&format!("{a}Frameworks/Chromium Framework.framework/")))?;
    let (helper, exe) = path
        .rsplit_once("/Helpers/")?
        .1
        .split_once(".app/Contents/MacOS/")?;
    if helper != exe || !helper.starts_with("Chromium Helper") || helper.contains('/') {
        return None;
    }
    let kind = [
        ("Renderer)", "renderer"),
        ("GPU)", "gpu"),
        ("Network)", "network"),
    ]
    .into_iter()
    .find_map(|(s, k)| helper.ends_with(s).then_some(k))
    .unwrap_or("other");
    Some((kind, app))
}

fn valid_version(v: &str) -> Option<&str> {
    (!v.is_empty() && v.len() <= 32 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
        .then_some(v)
}

pub fn parse_ips(bytes: &[u8], minutes_ago: u64) -> Option<Value> {
    if bytes.len() > MAX_REPORT_BYTES {
        return None;
    }
    // .ips consists of a one-line metadata object and a JSON incident body.
    let mut stream = serde_json::Deserializer::from_slice(bytes).into_iter::<Value>();
    let header = stream.next()?.ok()?;
    let report: IpsReport = serde_json::from_value(stream.next()?.ok()?).ok()?;
    let hdr_bundle = header["bundleID"].as_str();
    let bundle = report.bundle_info["CFBundleIdentifier"]
        .as_str()
        .or(hdr_bundle)?;
    if hdr_bundle.is_some_and(|id| id != bundle) {
        return None;
    }
    let (kind, app) = process(&report.proc_path, bundle)?;
    let prefix = format!("{}{app}", report.proc_path.split_once(app)?.0);
    let (mut bundled, mut known) = (Vec::new(), BTreeMap::new());
    for (i, img) in report.used_images.iter().enumerate() {
        let Some(rel) = img.path.as_deref().and_then(|p| p.strip_prefix(&prefix)) else {
            continue;
        };
        if rel.split('/').any(|s| s == "..") {
            continue;
        }
        let name = match rel {
            "MacOS/Bay" | "MacOS/bay" => "browser",
            p if p.starts_with("Frameworks/Chromium Framework.framework/") => "engine",
            _ => continue,
        };
        let Some(uuid) = img
            .uuid
            .as_deref()
            .filter(|s| ids::valid(s))
            .map(str::to_ascii_uppercase)
        else {
            continue;
        };
        bundled.push(Image {
            image_uuid: uuid.clone(),
            name: name.to_owned(),
        });
        known.insert(i, uuid);
        if bundled.len() == MAX_IMAGES {
            break;
        }
    }
    let crashed = report
        .threads
        .get(usize::try_from(report.faulting_thread).ok()?)?;
    let frames: Vec<Value> = crashed
        .frames
        .as_ref()?
        .iter()
        .filter_map(|f| {
            let idx = usize::try_from(f.image_index?).ok()?;
            let (uuid, offset) = (known.get(&idx)?, f.image_offset?);
            (offset < report.used_images[idx].size.unwrap_or(u32::MAX.into()))
                .then(|| json!({"image_uuid": uuid, "offset": offset}))
        })
        .take(MAX_FRAMES)
        .collect();
    let mut props = exception("macos", &frames);
    props["crash_process"] = json!(kind);
    props["crash_thread"] = json!(report.faulting_thread);
    props["crashed_minutes_ago"] = json!(minutes_ago);
    props["images"] = serde_json::to_string(&bundled).ok()?.into();
    for (name, val, choices) in [
        (
            "crash_type",
            &report.exception["type"],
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
            &report.exception["signal"],
            &[
                "SIGABRT", "SIGBUS", "SIGKILL", "SIGSEGV", "SIGILL", "SIGTRAP", "SIGFPE", "SIGSYS",
                "SIGTERM",
            ],
        ),
        (
            "crash_namespace",
            &report.termination["namespace"],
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
        if let Some(s) = val.as_str().filter(|s| choices.contains(s)) {
            props[name] = json!(s);
        }
    }
    if let Some(code) = report.termination["code"].as_i64() {
        props["crash_code"] = json!(code);
    }
    if let Some(uptime) = report.uptime.as_ref().and_then(Value::as_u64) {
        props["crash_uptime"] = json!(uptime);
    }
    if report.exception["type"] == "EXC_BAD_ACCESS"
        && let Some(addr) = report.exception["rawCodes"][1].as_u64()
    {
        props["crash_near_null"] = json!(addr < 4096);
    }
    for (field, key) in [
        ("crashed_version", "CFBundleShortVersionString"),
        ("crashed_build", "CFBundleVersion"),
    ] {
        if let Some(v) = report.bundle_info[key].as_str().and_then(valid_version) {
            props[field] = json!(v);
        }
    }
    props["signature"] = json!(signature(
        props["crash_type"].as_str().unwrap_or(kind),
        &frames
    ));
    Some(props)
}

/// The saved queue is untrusted. Parse, check and re-encode nested attributes
/// so a forged diagnostic cannot hide arbitrary strings in a JSON blob.
pub fn validated(key: &str, text: &str) -> Option<String> {
    if text.len() > 8192 {
        return None;
    }
    match key {
        "signature" => (text.len() == 16 && text.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| text.to_ascii_lowercase()),
        "crashed_version" | "crashed_build" => valid_version(text).map(str::to_owned),
        "crash_type" | "crash_signal" | "crash_namespace" => (!text.is_empty()
            && text.len() <= 40
            && text
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
        .then(|| text.to_owned()),
        "$exception_list" => {
            let items: [ExceptionEntry; 1] = serde_json::from_str(text).ok()?;
            (matches!(items[0].kind.as_str(), "panic" | "macos")
                && items[0].value == items[0].kind
                && items[0].mechanism == "unhandled")
                .then(|| serde_json::to_string(&items).ok())
                .flatten()
        }
        "images" => {
            let items: Vec<Image> = serde_json::from_str(text).ok()?;
            (items.len() <= MAX_IMAGES
                && items.iter().all(|i| {
                    ids::valid(&i.image_uuid)
                        && matches!(i.name.as_str(), "browser" | "engine" | "third party")
                }))
            .then(|| serde_json::to_string(&items).ok())
            .flatten()
        }
        "frames" | "samples" => {
            let items: Vec<Frame> = serde_json::from_str(text).ok()?;
            (items.len() <= 64
                && items
                    .iter()
                    .all(|f| ids::valid(&f.image_uuid) && f.offset <= u64::from(u32::MAX)))
            .then(|| serde_json::to_string(&items).ok())
            .flatten()
        }
        _ => None,
    }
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
