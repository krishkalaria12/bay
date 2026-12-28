//! Import from Another Browser's decisions (components/import: useImportFlow.ts, constants.ts, steps.tsx, ui.tsx, and
//! onboarding/importStep.tsx's handoff): the browsers the importer found, what each offers, the steps the window goes
//! through, and what it says when it's done. The app's views hold the flow; this has no GPUI and no files.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde_json::Value;

use crate::settings_panes::{grouped, plural};

pub mod motion;

/// Adds `id` to the list, or takes it out.
pub fn toggle(list: &mut Vec<String>, id: &str) {
    if let Some(at) = list.iter().position(|x| x == id) {
        list.remove(at);
    } else {
        list.push(id.to_owned());
    }
}

/// Use the focused window’s space unless it is private or missing.
pub fn default_target(b: &bay_state::Browser) -> String {
    b.ui.focused_window_id
        .as_ref()
        .and_then(|id| b.windows.get(id))
        .filter(|w| !w.incognito)
        .map_or_else(
            || b.settings.default_space_id().to_owned(),
            |w| w.space_id.clone(),
        )
}

/// A space in an Arc profile (SpaceSummary).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSummary {
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub color: Option<String>,
    pub emoji: Option<String>,
    #[serde(default)]
    pub pinned_count: u64,
    #[serde(default)]
    pub tab_count: u64,
}

/// A browser's profile (BrowserProfile).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub path: String,
    pub email: Option<String>,
    pub avatar_path: Option<String>,
    pub color: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub available: Vec<String>,
    pub spaces: Option<Vec<SpaceSummary>>,
}

/// A browser the importer found (BrowserSource).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSource {
    pub id: String,
    pub name: String,
    pub family: String,
    pub app_path: Option<String>,
    pub icon_path: Option<String>,
    #[serde(default)]
    pub requires_export: bool,
    #[serde(default)]
    pub needs_keychain: bool,
    #[serde(default)]
    pub needs_full_disk_access: bool,
    #[serde(default)]
    pub profiles: Vec<BrowserProfile>,
}

impl BrowserSource {
    pub fn is_arc(&self) -> bool {
        self.family == "arc"
    }

    pub fn is_dia_tabs(&self) -> bool {
        self.family == "automation"
    }

    pub fn is_safari(&self) -> bool {
        self.family == "safari"
    }

    /// The spaces of all its profiles (an Arc browser's), with the profile each is in.
    pub fn all_spaces(&self) -> Vec<(SpaceSummary, String)> {
        self.profiles
            .iter()
            .flat_map(|p| p.spaces.iter().flatten().map(|s| (s.clone(), p.id.clone())))
            .collect()
    }

    /// Offered first when the window opens: one that needs no access or export, else the first.
    pub fn first_choice<'a>(
        list: &'a [BrowserSource],
        requested: Option<&str>,
    ) -> Option<&'a BrowserSource> {
        list.iter()
            .find(|b| Some(b.id.as_str()) == requested)
            .or_else(|| {
                list.iter()
                    .find(|b| !b.needs_full_disk_access && !b.requires_export && !b.is_dia_tabs())
            })
            .or_else(|| list.first())
    }
}

/// The kinds of data, in the order they're shown and imported (KINDS): kind, title, symbol.
pub const KINDS: [(&str, &str, &str); 10] = [
    ("bookmarks", "Bookmarks", "bookmark"),
    ("history", "History", "clock"),
    ("passwords", "Passwords", "key"),
    ("cookies", "Cookies (stay signed in)", "person.badge.key"),
    ("autofill", "Addresses and cards", "creditcard"),
    ("extensions", "Extensions", "puzzlepiece.extension"),
    ("tabs", "Tabs", "square.on.square"),
    ("spaces", "Spaces", "square.stack"),
    ("pinnedTabs", "Pinned tabs", "pin"),
    ("favorites", "Favorites", "star"),
];

/// The kinds a Chromium-family browser seals with its keychain key ("<Browser> Safe Storage").
pub const ENCRYPTED: [&str; 3] = ["passwords", "cookies", "autofill"];

pub const DIA_NOT_SHARED: &str =
    "Custom tab names, colors, spaces and folders stay in Dia: its AppleScript doesn’t share them.";

/// How long the finished progress list stays before the summary.
pub const DONE_DELAY_MS: u64 = 700;

pub const DIA_POLL_MS: u64 = 1500;

pub fn kind_title(kind: &str) -> &str {
    KINDS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map_or(kind, |(_, title, _)| title)
}

pub fn kind_symbol(kind: &str) -> &'static str {
    KINDS
        .iter()
        .find(|(k, ..)| *k == kind)
        .map_or("questionmark", |(.., symbol)| symbol)
}

/// The window's steps (useImportFlow Step).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Loading,
    Choose,
    Profiles,
    Unlock,
    Safari,
    Access,
    Dia,
    Progress,
    PrimaryPassword,
    Done,
}

/// A kind's place in the progress list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Pending,
    Active,
    Done,
    Failed,
}

/// What an import brought (ImportCounts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub bookmarks: usize,
    pub history: usize,
    pub tabs: usize,
    pub passwords: usize,
    pub cookies: usize,
    pub addresses: usize,
    pub cards: usize,
    pub extensions: usize,
    pub extension_settings: usize,
    pub link_rules: usize,
    /// Split Views kept. Their tabs are among `tabs`, so the summary leaves them out.
    pub splits: usize,
}

impl Counts {
    pub fn add(&mut self, other: &Counts) {
        self.bookmarks += other.bookmarks;
        self.history += other.history;
        self.tabs += other.tabs;
        self.passwords += other.passwords;
        self.cookies += other.cookies;
        self.addresses += other.addresses;
        self.cards += other.cards;
        self.extensions += other.extensions;
        self.extension_settings += other.extension_settings;
        self.link_rules += other.link_rules;
        self.splits += other.splits;
    }

    /// A phrase for each kind with any: "3 bookmarks", "1 address" (importedSummary).
    pub fn summary(&self) -> Vec<String> {
        [
            (self.bookmarks, "bookmark"),
            (self.history, "history item"),
            (self.passwords, "password"),
            (self.cookies, "cookie"),
            (self.addresses, "address"),
            (self.cards, "card"),
            (self.tabs, "tab"),
            (self.extensions, "extension"),
            (self.extension_settings, "extension setting"),
            (self.link_rules, "link rule"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, word)| match (n, word) {
            (2.., "address") => format!("{} addresses", grouped(n as u64)),
            _ => plural(n, word),
        })
        .collect()
    }
}

/// A kind that failed, and for which profiles (none named when one was imported).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: String,
    pub profiles: Vec<String>,
}

/// A retry starts with just the failed data types selected. Never restore an encrypted
/// type the user excluded before starting the job.
pub fn retry_kinds(selected: &BTreeSet<String>, failures: &[Failure]) -> BTreeSet<String> {
    failures
        .iter()
        .filter(|failure| selected.contains(&failure.kind))
        .map(|failure| failure.kind.clone())
        .collect()
}

/// "a", "a and b", "a, b and c".
pub fn listed(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "Google Chrome" as "Chrome", "Microsoft Edge" as "Edge".
pub fn short_name(name: &str) -> &str {
    name.strip_prefix("Google ")
        .or_else(|| name.strip_prefix("Microsoft "))
        .unwrap_or(name)
}

/// What a browser picked offers to import at first (choose): everything its profiles have, three things for an export,
/// Dia's tabs for Dia.
pub fn available_kinds(source: &BrowserSource) -> BTreeSet<String> {
    if source.requires_export {
        return ["bookmarks", "history", "passwords"]
            .map(str::to_owned)
            .into();
    }
    if source.is_dia_tabs() {
        return ["tabs", "pinnedTabs"].map(str::to_owned).into();
    }
    source
        .profiles
        .iter()
        .flat_map(|p| p.available.iter().cloned())
        .collect()
}

/// The profiles chosen at first: the default ones, else the first.
pub fn default_profiles(source: &BrowserSource) -> Vec<String> {
    let defaults: Vec<String> = source
        .profiles
        .iter()
        .filter(|p| p.is_default)
        .map(|p| p.id.clone())
        .collect();
    if defaults.is_empty() {
        source
            .profiles
            .first()
            .map(|p| p.id.clone())
            .into_iter()
            .collect()
    } else {
        defaults
    }
}

/// The checkboxes the choose step shows: (kind, label), in KINDS order.
pub fn offered_kinds(source: &BrowserSource) -> Vec<(&'static str, String)> {
    KINDS
        .iter()
        .filter(|(kind, ..)| {
            if source.is_dia_tabs() {
                return matches!(*kind, "tabs" | "pinnedTabs");
            }
            !matches!(*kind, "spaces" | "pinnedTabs")
                && source
                    .profiles
                    .iter()
                    .any(|p| p.available.iter().any(|a| a == kind))
        })
        .map(|(kind, title, _)| {
            let label = match *kind {
                "tabs" if source.is_arc() => "Spaces and tabs",
                "tabs" if source.is_dia_tabs() => "Open tabs",
                _ => title,
            };
            (*kind, label.to_owned())
        })
        .collect()
}

/// The note under the checkboxes when extensions are picked, or Dia's.
pub fn choose_note(source: &BrowserSource, kinds: &BTreeSet<String>) -> Option<String> {
    if source.is_dia_tabs() {
        return Some(format!(
            "Bay asks Dia for each profile’s open and pinned tabs while Dia is running. {DIA_NOT_SHARED}"
        ));
    }
    if !kinds.contains("extensions") {
        return None;
    }
    match source.family.as_str() {
        "firefox" => Some(format!(
            "Compatible add-ons and verified Chromium versions will be imported. Unsupported add-ons are listed in the results. Add-on settings stay in {}.",
            source.name
        )),
        "chromium" | "arc" => Some(format!(
            "Quit {} before continuing to bring over your extension settings.",
            source.name
        )),
        _ => None,
    }
}

/// What the browser's row says on its right (BrowserRow detail).
pub fn row_detail(source: &BrowserSource) -> String {
    let spaces: usize = source
        .profiles
        .iter()
        .map(|p| p.spaces.as_ref().map_or(0, Vec::len))
        .sum();
    if source.needs_full_disk_access {
        "Needs Full Disk Access".into()
    } else if source.is_dia_tabs() {
        "Asks Dia while it’s open".into()
    } else if source.requires_export {
        "Direct or from an exported .zip".into()
    } else if source.is_arc() && spaces > 0 {
        plural(spaces, "space")
    } else if source.profiles.len() > 1 {
        plural(source.profiles.len(), "profile")
    } else {
        String::new()
    }
}

/// Where Continue on the choose step goes (next): a step that asks more, or None to import now.
pub fn after_choose(source: &BrowserSource) -> Option<Step> {
    if source.is_dia_tabs() {
        return Some(Step::Dia);
    }
    if source.needs_full_disk_access {
        return Some(Step::Access);
    }
    if source.requires_export {
        return Some(Step::Safari);
    }
    if source.profiles.len() > 1 || (source.is_arc() && source.all_spaces().len() > 1) {
        return Some(Step::Profiles);
    }
    None
}

/// Whether the import needs the browser's keychain key first.
pub fn needs_unlock(source: &BrowserSource, kinds: &BTreeSet<String>) -> bool {
    source.needs_keychain && ENCRYPTED.iter().any(|k| kinds.contains(*k))
}

/// The kinds without the sealed ones (Skip Encrypted Data); addresses need no key.
pub fn kinds_without_unlock(kinds: &BTreeSet<String>) -> BTreeSet<String> {
    kinds
        .iter()
        .filter(|k| *k != "passwords" && *k != "cookies")
        .cloned()
        .collect()
}

/// Arc's advertised spaces determine its profiles; browsers without spaces use profile selections.
pub fn selected_profiles<'a>(
    source: &'a BrowserSource,
    profiles: &[String],
    spaces: &[String],
) -> Vec<&'a BrowserProfile> {
    let by_space = source.is_arc()
        && source
            .profiles
            .iter()
            .any(|p| p.spaces.as_ref().is_some_and(|s| !s.is_empty()));
    source
        .profiles
        .iter()
        .filter(|p| {
            if by_space {
                p.spaces.iter().flatten().any(|s| spaces.contains(&s.id))
            } else {
                profiles.contains(&p.id)
            }
        })
        .collect()
}

/// Replacing an existing space requires confirmation; Cancel and Esc import into a new one.
pub fn space_clash_prompt() -> crate::prompts::dialog::ConfirmOptions {
    let mut options = crate::prompts::dialog::ConfirmOptions::new(
        "Replace this space?",
        "If you replace a space, your passwords, cookies, and payment info will be replaced, while your bookmarks and history will be combined. Import as a new space to avoid data loss.",
        "Replace This Space",
    )
    .destructive();
    options.cancel_title = Some("Import as New Space".into());
    options
}

/// The done step's lines for what failed (DoneStep).
pub fn failure_lines(failures: &[Failure]) -> Vec<String> {
    failures
        .iter()
        .map(|f| {
            if f.profiles.is_empty() {
                format!("{} import failed", kind_title(&f.kind))
            } else {
                let noun = if f.profiles.len() == 1 {
                    "profile"
                } else {
                    "profiles"
                };
                format!(
                    "{} import failed for {noun} {}",
                    kind_title(&f.kind),
                    f.profiles.join(", ")
                )
            }
        })
        .collect()
}

/// The space colour nearest a browser profile's colour (profileColorFor).
pub fn profile_color_for(hex: Option<&str>) -> Option<&'static str> {
    let hex = hex?.trim_start_matches('#');
    let v = u32::from_str_radix(hex.get(..6)?, 16).ok()?;
    let [r, g, b] = [(v >> 16) & 255, (v >> 8) & 255, v & 255].map(|c| c as f64 / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max - min < 0.08 {
        return Some("neutral");
    }
    let mut h = if max == r {
        ((g - b) / (max - min) + 6.) % 6.
    } else if max == g {
        (b - r) / (max - min) + 2.
    } else {
        (r - g) / (max - min) + 4.
    };
    h *= 60.;
    const HUES: [(&str, f64); 8] = [
        ("red", 0.),
        ("orange", 25.),
        ("yellow", 45.),
        ("green", 140.),
        ("blue", 210.),
        ("purple", 265.),
        ("pink", 330.),
        ("red", 360.),
    ];
    HUES.iter()
        .fold(HUES[0], |best, c| {
            if (c.1 - h).abs() < (best.1 - h).abs() {
                *c
            } else {
                best
            }
        })
        .0
        .into()
}

// MARK: Onboarding's handoff (importStep.tsx)

/// A browser to leave, found installed straight away (Leaving).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leaving {
    pub id: String,
    pub name: String,
}

/// Until the scan is done, what's installed; then the scan has the final word: an app with nothing to bring drops out,
/// and one installed somewhere else comes in. Dia's tabs aren't offered here.
pub fn leaving_list(found: &[Leaving], browsers: &[BrowserSource], scanned: bool) -> Vec<Leaving> {
    if !scanned {
        return found.to_vec();
    }
    let sources: Vec<&BrowserSource> = browsers.iter().filter(|b| !b.is_dia_tabs()).collect();
    found
        .iter()
        .filter(|b| sources.iter().any(|s| s.id == b.id))
        .cloned()
        .chain(
            sources
                .iter()
                .filter(|s| !found.iter().any(|b| b.id == s.id))
                .map(|s| Leaving {
                    id: s.id.clone(),
                    name: s.name.clone(),
                }),
        )
        .collect()
}

/// The handoff's phase (Phase).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Loading,
    Empty,
    Handoff,
    Moving,
    Welcome,
    Window,
}

pub fn phase_of(
    step: Step,
    handed_off: bool,
    queued: bool,
    unlocking: bool,
    leaving: bool,
) -> Phase {
    if handed_off {
        Phase::Window
    } else if step == Step::Done {
        Phase::Welcome
    } else if queued || unlocking || step == Step::Progress {
        Phase::Moving
    } else if leaving {
        Phase::Handoff
    } else if step == Step::Loading {
        Phase::Loading
    } else {
        Phase::Empty
    }
}

/// Full Disk Access (and Safari without it) has its own steps: those stay in the import window.
pub fn needs_window(source: &BrowserSource) -> bool {
    source.needs_full_disk_access || source.is_safari()
}

pub const USUAL_CARGO: &str = "your tabs, passwords and history";

/// What the drop brings, for Bay's half: "3 spaces", "2 profiles", or the usual things.
pub fn cargo_of(source: &BrowserSource, profiles: &[String], spaces: &[String]) -> String {
    if source.is_arc() && source.all_spaces().len() > 1 {
        return plural(spaces.len(), "space");
    }
    if profiles.len() > 1 {
        return plural(profiles.len(), "profile");
    }
    USUAL_CARGO.into()
}

/// Whether the icon may be dropped: something chosen to bring.
pub fn can_drop(
    source: &BrowserSource,
    kinds: &BTreeSet<String>,
    profiles: &[String],
    spaces: &[String],
) -> bool {
    if needs_window(source) {
        return true;
    }
    if kinds.is_empty() {
        return false;
    }
    if source.is_arc() && !source.all_spaces().is_empty() {
        !spaces.is_empty()
    } else {
        !profiles.is_empty()
    }
}

/// The farewell's hint over its chips: what clicking one does, or a thank-you when there's nothing to choose.
pub fn chips_hint(source: Option<&BrowserSource>) -> &'static str {
    match source {
        Some(s) if s.is_arc() && s.all_spaces().len() > 1 => "Click a space to leave it behind.",
        Some(s) if !s.is_safari() && s.profiles.len() > 1 => {
            "Click a profile to bring it along too."
        }
        _ => "Thanks for all the tabs.",
    }
}

/// The colours the browser you're leaving gets, [top right, bottom left] (HANDOFF_COLORS).
pub fn handoff_colors(id: &str) -> [&'static str; 2] {
    match id {
        "arc" => ["#F2507B", "#2A1FD0"],
        "dia" => ["#F55FD0", "#2F5BF2"],
        "chrome" | "chromeBeta" | "chromeDev" => ["#4C8DF6", "#1648B8"],
        "chromeCanary" => ["#F2A93B", "#C2541B"],
        "chromium" => ["#6AA0F8", "#2E57B5"],
        "safari" => ["#27A7F8", "#1446C2"],
        "firefox" => ["#FF9640", "#8A3FE8"],
        "zen" => ["#F98B6E", "#6A2C5A"],
        "edge" => ["#3CCB7F", "#0D5FB8"],
        "brave" => ["#FF6A3D", "#B5195A"],
        "helium" => ["#8C9AB3", "#2C3446"],
        "opera" => ["#FF4B55", "#9E0A1E"],
        "operaGX" => ["#FA1E4E", "#2A0F38"],
        "vivaldi" => ["#F25757", "#8E1F2A"],
        "island" => ["#4F86FF", "#14306E"],
        _ => ["#7A78F0", "#2B2A63"],
    }
}

/// Where the passwords of profiles with a primary password come in, when the flow didn't ask for it (lockedNote).
pub fn locked_note(browser: &str, locked: &[Locked]) -> String {
    format!(
        "{} {} passwords behind {browser}’s primary password. Import them from Bay › Import from Another Browser.",
        names(locked),
        if locked.len() == 1 {
            "keeps its"
        } else {
            "keep their"
        }
    )
}

/// What the keychain's refusal says (unlock).
pub fn unlock_failed(browser: &str) -> String {
    format!(
        "macOS didn’t allow access to {browser}’s keychain item. Try again, or skip the encrypted data."
    )
}

/// A Firefox or Zen profile whose passwords wait for its primary password, with the spaces its other data went to
/// (LockedProfile).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locked {
    pub id: String,
    pub name: String,
    pub spaces: Vec<String>,
}

fn names(locked: &[Locked]) -> String {
    let names: Vec<&str> = locked.iter().map(|p| p.name.as_str()).collect();
    names.join(", ")
}

/// Whether the profile's primary password kept its logins shut.
pub fn kept_locked(source: &BrowserSource, result: &Value) -> bool {
    let listed = |key: &str| result[key].as_array().into_iter().flatten();
    source.family == "firefox"
        && listed("failed").any(|k| k == "passwords")
        && listed("warnings").any(|w| w["kind"] == "passwords" && w["code"] == "locked")
}

/// A primary-password retry must not clear the original failure unless logins were read.
pub fn password_retry_read_failed(result: &Value) -> bool {
    result.is_null()
        || result.get("error").is_some()
        || result["failed"]
            .as_array()
            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "passwords"))
}

/// The failures once a primary password opened every locked profile but `still`.
pub fn failures_after_unlock(
    failures: &[Failure],
    locked: &[Locked],
    still: &[Locked],
) -> Vec<Failure> {
    let opened = |name: &String| {
        locked.iter().any(|p| p.name == *name) && !still.iter().any(|p| p.name == *name)
    };
    failures
        .iter()
        .filter_map(|f| {
            if f.kind != "passwords" {
                return Some(f.clone());
            }
            // One profile's failure names none.
            if f.profiles.is_empty() {
                return (!still.is_empty()).then(|| f.clone());
            }
            let left: Vec<String> = f.profiles.iter().filter(|n| !opened(n)).cloned().collect();
            (!left.is_empty()).then_some(Failure {
                kind: f.kind.clone(),
                profiles: left,
            })
        })
        .collect()
}

/// A primary-password retry keeps both profiles that stayed locked and profiles whose native writes failed.
#[derive(Debug, PartialEq, Eq)]
pub struct PasswordRetry {
    pub failures: Vec<Failure>,
    pub remaining: Vec<Locked>,
    pub error: Option<String>,
}

/// `writes` names each profile and how many credentials were expected and saved in each destination space.
pub fn password_retry_outcome(
    failures: &[Failure],
    locked: &[Locked],
    still: &[Locked],
    writes: &[(String, usize, usize)],
) -> PasswordRetry {
    let failed_write = |id: &str| {
        writes
            .iter()
            .any(|(p, expected, saved)| p == id && saved < expected)
    };
    let remaining: Vec<Locked> = locked
        .iter()
        .filter(|p| still.iter().any(|s| s.id == p.id) || failed_write(&p.id))
        .cloned()
        .collect();
    let error = if remaining.iter().any(|p| failed_write(&p.id)) {
        Some(
            "Some passwords couldn’t be saved. Try again, or skip passwords and import them later."
                .into(),
        )
    } else {
        still_locked_text(locked, still)
    };
    PasswordRetry {
        failures: failures_after_unlock(failures, locked, &remaining),
        remaining,
        error,
    }
}

/// What the primary password left shut, or None when it opened them all.
pub fn still_locked_text(locked: &[Locked], still: &[Locked]) -> Option<String> {
    if still.is_empty() {
        return None;
    }
    let opened: Vec<Locked> = locked
        .iter()
        .filter(|p| !still.contains(p))
        .cloned()
        .collect();
    Some(if opened.is_empty() {
        "That password didn’t open them. Check it and try again.".into()
    } else {
        format!(
            "That opened {}. Enter the primary password of {}.",
            names(&opened),
            names(still)
        )
    })
}

/// The warnings worth showing at the end: what didn't decrypt, was skipped or stayed locked (importWarningNotes), and
/// a full disk once, whatever kinds it stopped.
pub fn warning_notes(result: &Value) -> Vec<String> {
    let listed = |key: &str| result[key].as_array().into_iter().flatten();
    let full = listed("warnings").find(|w| w["code"] == "diskFull");
    listed("warnings")
        .filter(|w| {
            matches!(
                w["code"].as_str(),
                Some(
                    "undecryptable"
                        | "skipped"
                        | "locked"
                        | "passwordExportRequired"
                        | "appBound"
                        | "changed"
                        | "flattened"
                )
            ) && (w["kind"].is_null() || !listed("failed").any(|k| *k == w["kind"]))
        })
        .chain(full)
        .filter_map(|w| w["message"].as_str().map(|m| format!("{m}.")))
        .collect()
}

/// Said when some of Arc's link rules stayed behind.
pub fn link_rules_note(skipped: usize) -> Option<String> {
    match skipped {
        0 => None,
        1 => Some("1 link rule from Arc wasn’t imported. Add it in Settings › Tabs & Windows › Links and Little Bay.".to_owned()),
        n => Some(format!(
            "{n} link rules from Arc weren’t imported. Add them in Settings › Tabs & Windows › Links and Little Bay."
        )),
    }
}

/// Whether Bay may ask Dia for its tabs (DiaAutomationStatus), and the asking itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiaStatus {
    #[default]
    Checking,
    Reading,
    Granted,
    Denied,
    NotDetermined,
    NotRunning,
    NotInstalled,
}

impl DiaStatus {
    pub fn parse(text: &str) -> Self {
        match text {
            "granted" => Self::Granted,
            "notDetermined" => Self::NotDetermined,
            "notRunning" => Self::NotRunning,
            "notInstalled" => Self::NotInstalled,
            _ => Self::Denied,
        }
    }
}

/// A Dia profile's pinned and open pages (DiaTabsProfile).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct DiaProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub pinned: Vec<Value>,
    #[serde(default)]
    pub tabs: Vec<Value>,
}

/// What Dia answered (DiaTabsResult).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiaTabs {
    #[serde(default)]
    pub profiles: Vec<DiaProfile>,
    #[serde(default)]
    pub window_count: usize,
}

impl DiaTabs {
    /// Its profiles as the profiles step shows them.
    pub fn browser_profiles(&self) -> Vec<BrowserProfile> {
        self.profiles
            .iter()
            .enumerate()
            .map(|(i, p)| BrowserProfile {
                id: p.id.clone(),
                name: p.name.clone(),
                is_default: i == 0,
                available: ["tabs", "pinnedTabs"].map(str::to_owned).into(),
                ..Default::default()
            })
            .collect()
    }

    /// "2 pinned tabs · 1 open tab", under a profile.
    pub fn summary(&self, id: &str) -> Option<String> {
        let p = self.profiles.iter().find(|p| p.id == id)?;
        Some(format!(
            "{} · {}",
            plural(p.pinned.len(), "pinned tab"),
            plural(p.tabs.len(), "open tab")
        ))
    }

    /// Why there's nothing to choose from, if there isn't.
    pub fn empty_text(&self) -> Option<&'static str> {
        self.profiles
            .is_empty()
            .then_some(if self.window_count > 0 {
                "Dia has no open or pinned web pages to import."
            } else {
                "Dia has no open windows. Open one, then try again."
            })
    }
}

/// The welcome's subtitle after the handoff's import (Welcome).
pub fn welcome_subtitle(counts: &Counts, failures: &[Failure]) -> String {
    let summary = counts.summary();
    let failed: Vec<String> = failures
        .iter()
        .map(|f| kind_title(&f.kind).to_lowercase())
        .collect();
    let mut parts = vec![if summary.is_empty() {
        "There was nothing new to bring over.".to_owned()
    } else {
        format!("{} came along.", listed(&summary))
    }];
    if !failed.is_empty() {
        let mut text = listed(&failed);
        text[..1].make_ascii_uppercase();
        parts.push(format!("{text} didn’t make it."));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_targets_the_focused_space_but_never_a_private_one() {
        let mut browser =
            bay_state::Browser::new(bay_state::store::resolve_typed, crate::clock::now_ms);
        let fallback = browser.settings.default_space_id().to_owned();
        assert_eq!(default_target(&browser), fallback);
        let work = browser.create_space("Work", None, None, None, None);
        browser.create_window(bay_state::store::CreateWindow {
            space_id: Some(work.clone()),
            ..Default::default()
        });
        assert_eq!(default_target(&browser), work);
        browser.create_window(bay_state::store::CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert_eq!(default_target(&browser), fallback);
    }

    #[test]
    fn retry_does_not_repeat_successes_or_restore_skipped_passwords() {
        let selected = ["tabs".into(), "bookmarks".into()].into();
        let errors = ["tabs", "passwords"].map(|kind| Failure {
            kind: kind.into(),
            profiles: Vec::new(),
        });
        assert_eq!(retry_kinds(&selected, &errors), ["tabs".into()].into());
    }

    #[test]
    fn toggling_a_profile_preserves_the_order_of_the_other_profiles() {
        let mut selected = vec!["a".to_owned(), "b".to_owned()];
        toggle(&mut selected, "a");
        assert_eq!(selected, ["b"]);
        toggle(&mut selected, "a");
        assert_eq!(selected, ["b", "a"]);
    }

    fn profile(id: &str, default: bool, available: &[&str]) -> BrowserProfile {
        BrowserProfile {
            id: id.into(),
            name: id.into(),
            is_default: default,
            available: available.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        }
    }

    fn chrome() -> BrowserSource {
        BrowserSource {
            id: "chrome".into(),
            name: "Google Chrome".into(),
            family: "chromium".into(),
            needs_keychain: true,
            profiles: vec![
                profile("Default", true, &["bookmarks", "history", "passwords"]),
                profile("Profile 1", false, &["bookmarks", "tabs"]),
            ],
            ..Default::default()
        }
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn a_browser_offers_what_its_profiles_have() {
        let c = chrome();
        assert_eq!(
            available_kinds(&c),
            set(&["bookmarks", "history", "passwords", "tabs"])
        );
        assert_eq!(default_profiles(&c), ["Default"]);
        let offered: Vec<&str> = offered_kinds(&c).iter().map(|(k, _)| *k).collect();
        assert_eq!(offered, ["bookmarks", "history", "passwords", "tabs"]);
        assert_eq!(row_detail(&c), "2 profiles");
        assert_eq!(after_choose(&c), Some(Step::Profiles));
        assert!(needs_unlock(&c, &set(&["passwords"])));
        assert!(!needs_unlock(&c, &set(&["bookmarks"])));
    }

    #[test]
    fn arc_offers_spaces_and_tabs_and_reads_its_pins() {
        let mut arc = chrome();
        arc.id = "arc".into();
        arc.family = "arc".into();
        arc.profiles[0].available.push("tabs".into());
        arc.profiles[0].spaces = Some(vec![
            SpaceSummary {
                id: "a".into(),
                ..Default::default()
            },
            SpaceSummary {
                id: "b".into(),
                ..Default::default()
            },
        ]);
        let labels: Vec<String> = offered_kinds(&arc).into_iter().map(|(_, l)| l).collect();
        assert!(labels.contains(&"Spaces and tabs".to_owned()));
        assert_eq!(row_detail(&arc), "2 spaces");
        assert_eq!(cargo_of(&arc, &[], &["a".into()]), "1 space");
        assert_eq!(chips_hint(Some(&arc)), "Click a space to leave it behind.");
        assert!(!can_drop(&arc, &set(&["tabs"]), &["Default".into()], &[]));
        assert_eq!(
            selected_profiles(&arc, &[], &["b".into()])
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["Default"]
        );
    }

    #[test]
    fn arc_deselected_spaces_do_not_import_the_default_profile() {
        let mut arc = chrome();
        arc.family = "arc".into();
        for (p, id) in arc.profiles.iter_mut().zip(["personal", "work"]) {
            p.spaces = Some(vec![SpaceSummary {
                id: id.into(),
                ..Default::default()
            }]);
        }
        let defaults = default_profiles(&arc);
        assert_eq!(defaults, ["Default"]);
        assert_eq!(
            selected_profiles(&arc, &defaults, &["work".into()])
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["Profile 1"]
        );
        assert!(selected_profiles(&arc, &defaults, &[]).is_empty());

        for p in &mut arc.profiles {
            p.spaces = Some(Vec::new());
        }
        assert_eq!(
            selected_profiles(&arc, &defaults, &[])
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["Default"]
        );
    }

    #[test]
    fn dismissing_a_space_clash_does_not_confirm_replacement() {
        use crate::prompts::dialog::{DialogAnswer, DialogKind, DialogRequest};

        let request = DialogRequest {
            id: 1,
            window_id: "import".into(),
            kind: DialogKind::Confirm(space_clash_prompt()),
        };
        assert_eq!(request.confirm_title(), "Replace This Space");
        assert_eq!(request.cancel_title(), Some("Import as New Space"));
        assert_eq!(
            request.cancelled(),
            DialogAnswer::Confirm {
                confirmed: false,
                suppressed: false
            }
        );
        assert_eq!(
            request.accepted("", false),
            DialogAnswer::Confirm {
                confirmed: true,
                suppressed: false
            }
        );
    }

    #[test]
    fn the_first_choice_needs_nothing_more() {
        let safari = BrowserSource {
            id: "safari".into(),
            family: "safari".into(),
            requires_export: true,
            ..Default::default()
        };
        let list = vec![safari.clone(), chrome()];
        assert_eq!(
            BrowserSource::first_choice(&list, None).unwrap().id,
            "chrome"
        );
        assert_eq!(
            BrowserSource::first_choice(&list, Some("safari"))
                .unwrap()
                .id,
            "safari"
        );
        assert_eq!(row_detail(&safari), "Direct or from an exported .zip");
        assert_eq!(after_choose(&safari), Some(Step::Safari));
        assert!(needs_window(&safari));
    }

    fn locked(name: &str) -> Locked {
        Locked {
            id: name.into(),
            name: name.into(),
            spaces: vec!["space".into()],
        }
    }

    #[test]
    fn failed_password_reads_remain_retryable_after_unlock() {
        for result in [
            Value::Null,
            serde_json::json!({"error": "Read failed"}),
            serde_json::json!({"failed": ["passwords"], "warnings": [{"kind": "passwords", "code": "corrupt"}]}),
        ] {
            assert!(password_retry_read_failed(&result));
        }
        assert!(!password_retry_read_failed(
            &serde_json::json!({"credentials": [], "failed": []})
        ));
    }

    #[test]
    fn a_primary_password_opens_the_profiles_it_fits() {
        let firefox = BrowserSource {
            id: "firefox".into(),
            family: "firefox".into(),
            ..Default::default()
        };
        let result = serde_json::json!({"failed": ["passwords"], "warnings": [
            {"kind": "passwords", "code": "locked", "message": "Locked"},
            {"kind": "cookies", "code": "skipped", "message": "2 cookies from containers weren’t imported"},
        ]});
        assert!(kept_locked(&firefox, &result));
        assert!(!kept_locked(&chrome(), &result));
        assert_eq!(
            warning_notes(&result),
            ["2 cookies from containers weren’t imported."]
        );
        let full = |kind: &str| serde_json::json!({"kind": kind, "code": "diskFull", "message": "No space"});
        assert_eq!(
            warning_notes(&serde_json::json!({
                "failed": ["history", "tabs"], "warnings": [full("history"), full("tabs")]
            })),
            ["No space."]
        );
        let both = [locked("Work"), locked("Home")];
        let failures = [
            Failure {
                kind: "history".into(),
                profiles: vec!["Work".into()],
            },
            Failure {
                kind: "passwords".into(),
                profiles: vec!["Work".into(), "Home".into()],
            },
        ];
        let left = failures_after_unlock(&failures, &both, &both[1..]);
        assert_eq!(left[0], failures[0]);
        assert_eq!(left[1].profiles, ["Home"]);
        assert_eq!(failures_after_unlock(&failures, &both, &[]).len(), 1);
        assert_eq!(
            still_locked_text(&both, &both[1..]).unwrap(),
            "That opened Work. Enter the primary password of Home."
        );
        assert_eq!(
            still_locked_text(&both, &both).unwrap(),
            "That password didn’t open them. Check it and try again."
        );
        assert_eq!(still_locked_text(&both, &[]), None);
    }

    #[test]
    fn a_retry_only_clears_failures_after_every_password_write_succeeds() {
        let locked = [locked("Work"), locked("Home")];
        let failures = [Failure {
            kind: "passwords".into(),
            profiles: vec!["Work".into(), "Home".into()],
        }];
        for saved in [0, 1] {
            let result = password_retry_outcome(
                &failures,
                &locked,
                &[],
                &[("Work".into(), 2, saved), ("Home".into(), 1, 1)],
            );
            assert_eq!(result.remaining, [locked[0].clone()]);
            assert_eq!(result.failures[0].profiles, ["Work"]);
            assert!(result.error.unwrap().contains("couldn’t be saved"));
        }
        let result = password_retry_outcome(
            &failures,
            &locked,
            &[],
            &[("Work".into(), 2, 2), ("Home".into(), 1, 1)],
        );
        assert!(result.remaining.is_empty());
        assert!(result.failures.is_empty());
        assert_eq!(result.error, None);
    }

    #[test]
    fn dias_answer_is_chosen_by_profile() {
        let dia: DiaTabs = serde_json::from_value(serde_json::json!({
            "windowCount": 2, "skipped": 1, "duplicates": 0,
            "profiles": [{"id": "1", "name": "Personal", "index": 1, "pinned": [{}, {}], "tabs": [{}]}],
        }))
        .unwrap();
        assert_eq!(dia.summary("1").unwrap(), "2 pinned tabs · 1 open tab");
        assert!(dia.browser_profiles()[0].is_default);
        assert_eq!(dia.empty_text(), None);
        assert_eq!(
            DiaTabs::default().empty_text(),
            Some("Dia has no open windows. Open one, then try again.")
        );
        assert_eq!(DiaStatus::parse("notRunning"), DiaStatus::NotRunning);
        assert_eq!(DiaStatus::parse("?"), DiaStatus::Denied);
    }

    #[test]
    fn profile_colors_land_on_the_nearest_space_color() {
        assert_eq!(profile_color_for(Some("#3366CC")), Some("blue"));
        assert_eq!(profile_color_for(Some("#808080")), Some("neutral"));
        assert_eq!(profile_color_for(Some("#E84393")), Some("pink"));
        assert_eq!(profile_color_for(None), None);
    }

    #[test]
    fn the_handoff_follows_the_scan() {
        let found = vec![
            Leaving {
                id: "arc".into(),
                name: "Arc".into(),
            },
            Leaving {
                id: "edge".into(),
                name: "Microsoft Edge".into(),
            },
        ];
        assert_eq!(leaving_list(&found, &[], false), found);
        let scanned = leaving_list(&found, &[chrome()], true);
        assert_eq!(
            scanned.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
            ["chrome"]
        );
        assert_eq!(
            phase_of(Step::Loading, false, false, false, true),
            Phase::Handoff
        );
        assert_eq!(
            phase_of(Step::Progress, false, false, false, true),
            Phase::Moving
        );
        assert_eq!(
            phase_of(Step::Choose, false, false, false, false),
            Phase::Empty
        );
        assert_eq!(short_name("Google Chrome"), "Chrome");
        assert_eq!(handoff_colors("nope"), ["#7A78F0", "#2B2A63"]);
        assert_eq!(
            locked_note("Firefox", &[locked("Work")]),
            "Work keeps its passwords behind Firefox’s primary password. Import them from Bay › Import from Another Browser."
        );
    }
}
