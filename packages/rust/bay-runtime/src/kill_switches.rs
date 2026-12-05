//! Remote kill switches (lib/killSwitches.ts): a release can turn off a feature that broke without shipping an update.
//! Bay publishes a small signed feed; the app fetches it at launch and every few hours, and bay-switches checks its
//! signature and says which switches apply to this platform and release. The last feed accepted is kept
//! (switches.json), so a switch holds offline and from the first moment of the next launch, and a feed older than it is
//! refused. Settings › Advanced says what's off and why.

use bay_switches::Checked;
pub use bay_switches::{Active, PUBLIC_KEYS};
use serde::{Deserialize, Serialize};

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
            && let Ok(checked) = check(&kept.feed, &kept.signature, cx, 0)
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
            && let Ok(checked) = check(&kept.feed, &kept.signature, cx, 0)
        {
            self.active = checked.switches;
        }
    }

    /// The published feed and its signature: taken when it checks out and isn't older than the kept one.
    pub fn take(&mut self, feed: &str, signature: &str, cx: &Context) -> Taken {
        if self.kept.as_ref().is_some_and(|k| k.feed == feed) {
            return Taken::Kept;
        }
        let Ok(checked) = check(feed, signature, cx, self.issued()) else {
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

fn check(
    feed: &str,
    signature: &str,
    cx: &Context,
    last_issued: i64,
) -> Result<Checked, bay_switches::Refusal> {
    bay_switches::check_with(
        feed.as_bytes(),
        signature,
        cx.keys,
        cx.platform,
        cx.version,
        cx.now,
        last_issued,
    )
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
}
