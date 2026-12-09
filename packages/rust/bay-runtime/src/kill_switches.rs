//! Remote kill switches (lib/killSwitches.ts): a release can turn off a feature that broke without shipping an update.
//! Bay publishes a small signed feed (JSON signed with Ed25519 over its exact bytes, the signature in base64, the private
//! key off the repository in scripts/sign-switches.mjs); the app fetches it at launch and every few hours, checks its
//! signature and works out which switches apply to this platform and release. The last feed accepted is kept
//! (switches.json), so a switch holds offline and from the first moment of the next launch, and a feed older than it is
//! refused. Settings › Advanced says what's off and why.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, VerifyingKey};
use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

/// Bay's feed keys, raw Ed25519 public keys in base64. A new key goes in before the old one is retired.
pub const PUBLIC_KEYS: &[&str] = &["k5bcnQ1b2B1lf5w+HmTtIRJyYUJhZajsmDGEE0DnlOg="];

/// The kept feed, beside the app's other documents.
pub const KEPT_DOC: &str = "switches.json";
/// Where Bay publishes the feed; its signature is at the same address with `.sig`.
pub const SWITCHES_URL: &str = "https://baybrowser.in/switches.json";
/// How often the feed is fetched again.
pub const CHECK_EVERY_MS: u64 = 6 * 3_600_000;
/// The feature a switch names for plugins, the shared folders, WebKit and the rest (killSwitches.ts SWITCHABLE).
pub const SWITCHABLE: [(&str, &str); 6] = [
    ("webkit", "WebKit pages"),
    ("signInCarry", "Carrying sign-ins between engines"),
    ("askPage", "Ask About This Page"),
    ("sparePage", "Starting the next page early"),
    ("plugins", "Plugins"),
    ("sharedFolders", "Keeping folders in shared folders"),
];

/// What Settings calls a switch's feature: the app's name for it, or the feed's own word for one it doesn't know.
pub fn switch_title(feature: &str) -> &str {
    SWITCHABLE
        .iter()
        .find(|(f, _)| *f == feature)
        .map_or(feature, |(_, title)| title)
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
struct Kept {
    feed: String,
    signature: String,
    issued: i64,
}

/// What became of a published feed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    /// Accepted: the switches changed to it, and this is the document to keep.
    Updated(String),
    /// The kept feed still stands: the same feed, a refused one or an older one.
    Kept,
}

/// Where the feed comes from and how it's checked: the platform and release, and the keys it must be signed with.
#[derive(Clone, Debug)]
pub struct Context<'a> {
    pub keys: &'a [&'a str],
    pub platform: &'a str,
    pub version: &'a str,
    /// Seconds since 1970.
    pub now: i64,
}

/// The switches that apply now, from the feed accepted last.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KillSwitches {
    kept: Option<Kept>,
    active: Vec<Active>,
}

impl KillSwitches {
    /// The kept feed, checked again rather than trusted from disk: its switches may have lapsed, the file may have been
    /// edited, and its issue time is the signed feed's, not the document's.
    pub fn restore(document: Option<&str>, cx: &Context) -> Self {
        let mut out = Self::default();
        if let Some(kept) = document.and_then(|t| serde_json::from_str::<Kept>(t).ok())
            && let Some(checked) = check(&kept.feed, &kept.signature, cx, 0)
        {
            out.kept = Some(Kept {
                issued: checked.issued,
                ..kept
            });
            out.active = checked.switches;
        }
        out
    }

    /// The kept feed checked again at `cx.now`, so a switch that lapsed while the app runs offline is lifted.
    pub fn recheck(&mut self, cx: &Context) {
        if let Some(kept) = &self.kept
            && let Some(checked) = check(&kept.feed, &kept.signature, cx, 0)
        {
            self.active = checked.switches;
        }
    }

    /// The published feed and its signature: taken when it checks out and isn't older than the kept one.
    pub fn take(&mut self, feed: &str, signature: &str, cx: &Context) -> Taken {
        if self.kept.as_ref().is_some_and(|k| k.feed == feed) {
            return Taken::Kept;
        }
        let Some(checked) = check(feed, signature, cx, self.issued()) else {
            return Taken::Kept;
        };
        let kept = Kept {
            feed: feed.to_owned(),
            signature: signature.trim().to_owned(),
            issued: checked.issued,
        };
        let document = serde_json::to_string(&kept).unwrap_or_default();
        self.kept = Some(kept);
        self.active = checked.switches;
        Taken::Updated(document)
    }

    /// The issue time of the kept feed, 0 for none.
    pub fn issued(&self) -> i64 {
        self.kept.as_ref().map_or(0, |k| k.issued)
    }

    pub fn active(&self) -> &[Active] {
        &self.active
    }

    /// Whether Bay turned `feature` off for this release.
    pub fn off(&self, feature: &str) -> bool {
        self.active.iter().any(|s| s.feature == feature)
    }
}

#[derive(Deserialize)]
struct Feed {
    /// Seconds since 1970 when the feed was signed; never lower than the last one's.
    issued: i64,
    #[serde(default)]
    switches: Vec<Switch>,
}

#[derive(Deserialize)]
struct Switch {
    id: String,
    feature: String,
    /// What Settings says, in a sentence.
    reason: String,
    /// The platforms it applies to; every platform when empty.
    #[serde(default)]
    platforms: Vec<String>,
    /// The releases it applies to, like ">=1.6.0, <1.6.4"; every release when absent.
    #[serde(default)]
    versions: Option<String>,
    /// Seconds since 1970 after which it lapses, so a switch nobody retires doesn't stay on forever.
    #[serde(default)]
    until: Option<i64>,
}

/// A switch that applies here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Active {
    pub id: String,
    pub feature: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

struct Checked {
    issued: i64,
    switches: Vec<Active>,
}

/// Whether `signature` (base64) is one of `keys` signing `feed`.
fn verify(feed: &[u8], signature: &str, keys: &[&str]) -> bool {
    let Some(signature) = STANDARD
        .decode(signature.trim())
        .ok()
        .and_then(|b| Signature::from_slice(&b).ok())
    else {
        return false;
    };
    keys.iter().any(|key| {
        STANDARD
            .decode(key)
            .ok()
            .and_then(|raw| <[u8; 32]>::try_from(raw.as_slice()).ok())
            .and_then(|raw| VerifyingKey::from_bytes(&raw).ok())
            .is_some_and(|key| key.verify_strict(feed, &signature).is_ok())
    })
}

/// The release a version string names, without its pre-release or build: "1.6.2-nightly.3" is 1.6.2, so a nightly is
/// switched off with its release. A missing part reads as 0 ("1.6" is 1.6.0).
fn release(version: &str) -> Option<Version> {
    let core = version
        .trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next().unwrap_or(Some(0))?;
    let patch = parts.next().unwrap_or(Some(0))?;
    parts
        .next()
        .is_none()
        .then(|| Version::new(major, minor, patch))
}

fn applies(switch: &Switch, platform: &str, version: Option<&Version>, now: i64) -> bool {
    if switch.until.is_some_and(|until| until <= now)
        || !switch.platforms.is_empty() && !switch.platforms.iter().any(|p| p == platform)
    {
        return false;
    }
    // A range this release can't be compared with, or a version that isn't one, applies: a switch is turned on to stop
    // harm, so a doubt leaves it on.
    match (switch.versions.as_deref().map(VersionReq::parse), version) {
        (Some(Ok(range)), Some(version)) => range.matches(version),
        _ => true,
    }
}

/// The switches in a feed that apply under `cx`, or None when it isn't signed by one of `cx.keys`, isn't a feed, or was
/// issued before `last_issued` (so an old copy can't turn a fixed feature back off).
fn check(feed: &str, signature: &str, cx: &Context, last_issued: i64) -> Option<Checked> {
    if !verify(feed.as_bytes(), signature, cx.keys) {
        return None;
    }
    let parsed: Feed = serde_json::from_str(feed).ok()?;
    if parsed.issued < last_issued {
        return None;
    }
    let version = release(cx.version);
    let switches = parsed
        .switches
        .into_iter()
        .filter(|switch| applies(switch, cx.platform, version.as_ref(), cx.now))
        .map(|switch| Active {
            id: switch.id,
            feature: switch.feature,
            reason: switch.reason,
            until: switch.until,
        })
        .collect();
    Some(Checked {
        issued: parsed.issued,
        switches,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ed25519_dalek::{Signer, SigningKey};

    fn key() -> SigningKey {
        SigningKey::from_bytes(&[47; 32])
    }

    fn public() -> String {
        STANDARD.encode(key().verifying_key().to_bytes())
    }

    fn signed(issued: i64, feature: &str) -> (String, String) {
        let feed = format!(
            r#"{{"issued":{issued},"switches":[{{"id":"s{issued}","feature":"{feature}","reason":"Broken","until":100}}]}}"#
        );
        let signature = STANDARD.encode(key().sign(feed.as_bytes()).to_bytes());
        (feed, signature)
    }

    fn with<R>(now: i64, f: impl FnOnce(&Context) -> R) -> R {
        let public = public();
        let keys = [public.as_str()];
        f(&Context {
            keys: &keys,
            platform: "macos",
            version: "1.6.0",
            now,
        })
    }

    const FEED: &str = r#"{"issued": 1000, "switches": [
        {"id": "a", "feature": "webkit", "reason": "WebKit pages crash.", "platforms": ["macos"], "versions": ">=1.6.0, <1.6.4"},
        {"id": "b", "feature": "askPage", "reason": "Answers are wrong.", "until": 5000},
        {"id": "c", "feature": "sync", "reason": "Sync loses tabs.", "platforms": ["windows", "linux"]}
    ]}"#;

    fn sign(feed: &str) -> String {
        STANDARD.encode(key().sign(feed.as_bytes()).to_bytes())
    }

    fn check_at(
        feed: &str,
        signature: &str,
        platform: &str,
        version: &str,
        now: i64,
        last: i64,
    ) -> Option<Checked> {
        let public = public();
        let keys = [public.as_str()];
        check(
            feed,
            signature,
            &Context {
                keys: &keys,
                platform,
                version,
                now,
            },
            last,
        )
    }

    fn run(platform: &str, version: &str, now: i64) -> Vec<String> {
        let checked = check_at(FEED, &sign(FEED), platform, version, now, 0).unwrap();
        checked.switches.into_iter().map(|s| s.id).collect()
    }

    #[test]
    fn matches_platform_version_and_time() {
        assert_eq!(run("macos", "1.6.2", 100), ["a", "b"]);
        assert_eq!(run("macos", "1.6.4", 100), ["b"]);
        assert_eq!(run("macos", "1.5.9", 6000), Vec::<String>::new());
        assert_eq!(run("linux", "1.0.0", 100), ["b", "c"]);
    }

    #[test]
    fn a_nightly_counts_as_its_release_and_an_unreadable_version_leaves_the_switch_on() {
        assert_eq!(run("macos", "1.6.3-nightly.20261126", 100), ["a", "b"]);
        assert_eq!(run("macos", "v1.6", 100), ["a", "b"]);
        assert_eq!(run("macos", "dev", 100), ["a", "b"]);
    }

    #[test]
    fn refuses_other_keys_edits_older_feeds_and_signed_non_feeds() {
        let other = STANDARD.encode(
            SigningKey::from_bytes(&[9; 32])
                .sign(FEED.as_bytes())
                .to_bytes(),
        );
        assert!(check_at(FEED, &other, "macos", "1.6.2", 0, 0).is_none());
        assert!(
            check_at(
                &FEED.replace("1000", "1001"),
                &sign(FEED),
                "macos",
                "1.6.2",
                0,
                0
            )
            .is_none()
        );
        assert!(check_at(FEED, "not base64!", "macos", "1.6.2", 0, 0).is_none());
        assert!(check_at(FEED, &sign(FEED), "macos", "1.6.2", 0, 1001).is_none());
        assert_eq!(
            check_at(FEED, &sign(FEED), "macos", "1.6.2", 0, 1000).map(|c| c.issued),
            Some(1000)
        );
        assert!(check_at("[]", &sign("[]"), "macos", "1.6.2", 0, 0).is_none());
    }

    #[test]
    fn the_shipped_feed_is_signed_by_bays_key() {
        let root =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/web/public");
        let feed = std::fs::read_to_string(root.join("switches.json")).unwrap();
        let signature = std::fs::read_to_string(root.join("switches.json.sig")).unwrap();
        let cx = Context {
            keys: PUBLIC_KEYS,
            platform: "macos",
            version: "1.6.2",
            now: 0,
        };
        assert!(check(&feed, &signature, &cx, 0).is_some());
    }

    #[test]
    fn a_published_feed_is_kept_and_holds_at_the_next_launch() {
        let (feed, signature) = signed(10, "plugins");
        let mut switches = KillSwitches::default();
        let Taken::Updated(document) = with(20, |cx| switches.take(&feed, &signature, cx)) else {
            panic!("the feed is taken");
        };
        assert!(switches.off("plugins"));
        let restored = with(20, |cx| KillSwitches::restore(Some(&document), cx));
        assert!(restored.off("plugins"));
        assert_eq!(restored.issued(), 10);
        assert_eq!(
            with(20, |cx| switches.take(&feed, &signature, cx)),
            Taken::Kept
        );
    }

    #[test]
    fn an_older_or_unsigned_feed_is_refused() {
        let (newer, signature) = signed(11, "plugins");
        let mut switches = KillSwitches::default();
        with(20, |cx| switches.take(&newer, &signature, cx));
        let (older, signature) = signed(9, "webkit");
        assert_eq!(
            with(20, |cx| switches.take(&older, &signature, cx)),
            Taken::Kept
        );
        assert_eq!(
            with(20, |cx| switches.take(
                &newer.replace("11", "12"),
                "AAAA",
                cx
            )),
            Taken::Kept
        );
        assert!(switches.off("plugins") && !switches.off("webkit"));
    }

    #[test]
    fn an_edited_document_turns_nothing_off_and_its_issue_time_is_not_trusted() {
        let (feed, signature) = signed(10, "plugins");
        let edited =
            serde_json::json!({"feed": feed.replace("plugins", "webkit"), "signature": signature, "issued": 10})
                .to_string();
        let restored = with(20, |cx| KillSwitches::restore(Some(&edited), cx));
        assert!(!restored.off("webkit"));
        let claimed =
            serde_json::json!({"feed": feed, "signature": signature, "issued": 9000}).to_string();
        assert_eq!(
            with(20, |cx| KillSwitches::restore(Some(&claimed), cx)).issued(),
            10
        );
    }

    #[test]
    fn a_switch_lapses_offline() {
        let (feed, signature) = signed(10, "plugins");
        let mut switches = KillSwitches::default();
        with(20, |cx| switches.take(&feed, &signature, cx));
        with(200, |cx| switches.recheck(cx));
        assert!(!switches.off("plugins"));
    }

    #[test]
    fn settings_names_the_features_it_knows() {
        assert_eq!(
            switch_title("sharedFolders"),
            "Keeping folders in shared folders"
        );
        assert_eq!(switch_title("somethingNew"), "somethingNew");
    }

    #[test]
    fn seeded_signed_feeds_reject_tampering_and_rollback() {
        const SEED: u64 = 0xed25_2026_1208;
        let mut state = SEED;
        for case in 0..32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let issued = (state % 1_000_000) as i64;
            let feed = format!(r#"{{"issued":{issued},"switches":[]}}"#);
            let signature = sign(&feed);
            let checked = check_at(&feed, &signature, "linux", "1.0.0", issued, issued);
            assert_eq!(
                checked.map(|c| c.issued),
                Some(issued),
                "seed={SEED:#x} case={case}"
            );
            let stale = check_at(&feed, &signature, "linux", "1.0.0", issued, issued + 1);
            assert!(stale.is_none(), "seed={SEED:#x} case={case}");
            let mut altered = feed.into_bytes();
            let index = state as usize % altered.len();
            altered[index] ^= 1;
            let altered = String::from_utf8(altered).unwrap();
            let tampered = check_at(&altered, &signature, "linux", "1.0.0", issued, 0);
            assert!(
                tampered.is_none(),
                "seed={SEED:#x} case={case} index={index}"
            );
        }
    }
}
