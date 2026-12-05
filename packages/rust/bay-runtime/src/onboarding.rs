//! Set up Bay's decisions (components/onboarding: state.ts, steps.tsx, personalize.tsx, searchStep.tsx,
//! privacyStep.tsx, sites.ts): the steps and their order, what's saved in onboarding.json so a relaunch picks up where
//! you were, when it starts, what each step sets in the store, and the postcard's lines. This build has no intro
//! (the music and the shader's power-up), so it starts at the first setup step, as a build without the intro does.

use bay_state::Browser;
use bay_state::store::NewTab;
use serde_json::{Map, Value, json};

/// The document the steps are saved in (ONBOARDING_DOC).
pub const DOC: &str = "onboarding.json";
/// The card's size and the room it keeps from the window's edge (ONBOARDING_CARD).
pub const CARD: (f32, f32, f32) = (880., 560., 40.);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    Import,
    Personalize,
    Search,
    PinnedTabs,
    Privacy,
    DefaultBrowser,
    Outro,
}

/// The steps after the intro, in order (STEPS).
pub const STEPS: [Step; 7] = [
    Step::Import,
    Step::Personalize,
    Step::Search,
    Step::PinnedTabs,
    Step::Privacy,
    Step::DefaultBrowser,
    Step::Outro,
];

pub const FIRST_STEP: Step = Step::Import;

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Personalize => "personalize",
            Self::Search => "search",
            Self::PinnedTabs => "pinnedTabs",
            Self::Privacy => "privacy",
            Self::DefaultBrowser => "defaultBrowser",
            Self::Outro => "outro",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        STEPS.into_iter().find(|s| s.name() == name)
    }

    pub fn index(self) -> usize {
        STEPS.iter().position(|s| *s == self).unwrap_or(0)
    }

    fn after(self, delta: isize) -> Option<Self> {
        STEPS.get(self.index().checked_add_signed(delta)?).copied()
    }

    /// "STEP 2 OF 7" (StepProgress).
    pub fn progress_label(self) -> String {
        format!("STEP {} OF {}", self.index() + 1, STEPS.len())
    }
}

/// Onboarding as it runs in a window (useOnboarding).
#[derive(Clone, Debug, PartialEq)]
pub struct Onboarding {
    pub window_id: String,
    pub step: Step,
    /// What each step set up, as lines for the outro's postcard. A skipped step has none.
    pub picked: Vec<(Step, Vec<String>)>,
    /// Get Started or Take the Tour was pressed: the card leaves.
    pub leaving: bool,
    pub tour_after: bool,
    /// Bumped each time it starts, so a step's own state starts over.
    pub session: u64,
}

impl Onboarding {
    pub fn new(
        window_id: &str,
        step: Step,
        picked: Vec<(Step, Vec<String>)>,
        session: u64,
    ) -> Self {
        Self {
            window_id: window_id.to_owned(),
            step,
            picked,
            leaving: false,
            tour_after: false,
            session,
        }
    }

    /// Continue (`Some`) or Skip (`None`): the step's lines are kept or forgotten, and it goes on; false when it was the
    /// last (onboarding finishes).
    pub fn advance(&mut self, picked: Option<Vec<String>>) -> bool {
        self.picked.retain(|(s, _)| *s != self.step);
        if let Some(lines) = picked.filter(|l| !l.is_empty()) {
            self.picked.push((self.step, lines));
        }
        match self.step.after(1) {
            Some(next) => {
                self.step = next;
                true
            }
            None => false,
        }
    }

    pub fn back(&mut self) {
        if let Some(before) = self.step.after(-1) {
            self.step = before;
        }
    }

    /// The postcard's lines, at most eight, in the steps' order.
    pub fn postcard_lines(&self) -> Vec<String> {
        STEPS
            .iter()
            .flat_map(|step| {
                self.picked
                    .iter()
                    .filter(move |(s, _)| s == step)
                    .flat_map(|(_, lines)| lines.clone())
            })
            .take(POSTCARD_LINES)
            .collect()
    }

    /// The saved document's patch for where this is now.
    pub fn saved_patch(&self) -> Value {
        let picked: Map<String, Value> = self
            .picked
            .iter()
            .map(|(s, lines)| (s.name().to_owned(), json!(lines)))
            .collect();
        json!({"step": self.step.name(), "picked": picked})
    }
}

/// The postcard lists this many of your choices.
pub const POSTCARD_LINES: usize = 8;

/// The saved document with `patch` over it: version 1, not completed unless it says so.
pub fn patched(saved: Option<&str>, patch: &Value) -> String {
    let mut doc = json!({"version": 1, "completedAt": null});
    if let Some(Value::Object(old)) = saved.and_then(|t| serde_json::from_str(t).ok()) {
        doc.as_object_mut().expect("an object").extend(old);
    }
    if let (Some(doc), Value::Object(patch)) = (doc.as_object_mut(), patch) {
        doc.extend(patch.clone());
    }
    doc.to_string()
}

fn picked_of(saved: &Value) -> Vec<(Step, Vec<String>)> {
    saved
        .get("picked")
        .and_then(Value::as_object)
        .map(|picked| {
            STEPS
                .iter()
                .filter_map(|s| {
                    let lines: Vec<String> = picked
                        .get(s.name())?
                        .as_array()?
                        .iter()
                        .filter_map(|l| l.as_str().map(str::to_owned))
                        .collect();
                    Some((*s, lines))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What launching does about onboarding (maybeStartOnboarding).
#[derive(Clone, Debug, PartialEq)]
pub enum AtLaunch {
    /// Done already, or a development build not asked for it.
    Nothing,
    /// A saved session means someone already uses Bay: it's marked done without showing.
    MarkCompleted,
    /// Starts (or goes on) at the step, with what was picked.
    Start {
        step: Step,
        picked: Vec<(Step, Vec<String>)>,
        fresh: bool,
    },
}

/// `returning`: a session was saved before this launch. `asked`: a development build runs it only when asked
/// (BAY_ONBOARDING=1), as the React Native app's __DEV__ builds do.
pub fn at_launch(saved: Option<&str>, returning: bool, development: bool, asked: bool) -> AtLaunch {
    let saved: Option<Value> = saved.and_then(|t| serde_json::from_str(t).ok());
    if saved
        .as_ref()
        .is_some_and(|s| s.get("completedAt").is_some_and(|c| !c.is_null()))
    {
        return AtLaunch::Nothing;
    }
    if let Some(s) = saved
        .as_ref()
        .filter(|s| s.get("startedAt").is_some_and(|v| !v.is_null()))
    {
        let step = s
            .get("step")
            .and_then(Value::as_str)
            .and_then(Step::parse)
            .unwrap_or(FIRST_STEP);
        return AtLaunch::Start {
            step,
            picked: picked_of(s),
            fresh: false,
        };
    }
    if returning {
        return AtLaunch::MarkCompleted;
    }
    if development && !asked {
        return AtLaunch::Nothing;
    }
    AtLaunch::Start {
        step: FIRST_STEP,
        picked: Vec::new(),
        fresh: true,
    }
}

// MARK: Personalize (steps.tsx PersonalizeStep, personalize.tsx)

pub const PERSONALIZE_TITLE: &str = "Make it yours";
pub const PERSONALIZE_SUBTITLE: &str = "Pick the theme color and layout that feel right for you.";
pub const PERSONALIZE_LAYOUTS: &str = "Choose how you would like to view your tabs:";

/// Bay's own look (the first space's), which leads the theme colours.
pub const BAY_THEME: [&str; 3] = ["#3A6073", "#733A43", "#736A3A"];

/// The preset colours in the picker's order (lib/theme.ts SPACE_COLORS): id, name, swatch.
pub const THEME_COLORS: [(&str, &str, &str); 9] = [
    ("plum", "Plum", "#C07A98"),
    ("blue", "Blue", "#4691C3"),
    ("purple", "Purple", "#7873AF"),
    ("pink", "Pink", "#D37B8B"),
    ("red", "Red", "#C1575C"),
    ("orange", "Orange", "#D87249"),
    ("yellow", "Yellow", "#E3AC38"),
    ("green", "Green", "#3EB489"),
    ("neutral", "Neutral", "#8E8E93"),
];

/// Appearance's choices: value, title, the postcard's line.
pub const APPEARANCES: [(&str, &str, &str); 3] = [
    ("auto", "Auto", "Light and dark follow your Mac"),
    ("light", "Light", "Always light"),
    ("dark", "Dark", "Always dark"),
];

/// A window's look as the step found it, to put back on Skip.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub space_id: Option<String>,
    pub color: Option<String>,
    pub theme: Option<Option<bay_state::model::SpaceTheme>>,
    pub tab_layout: String,
    pub appearance: String,
}

pub fn tab_layout_of(b: &Browser, window_id: &str) -> String {
    b.windows
        .get(window_id)
        .and_then(|w| w.tab_layout.clone())
        .or_else(|| b.settings.str("tabLayout").map(str::to_owned))
        .unwrap_or_else(|| "sidebar".into())
}

pub fn look_of(b: &Browser, window_id: &str) -> Look {
    let space_id = b.windows.get(window_id).map(|w| w.space_id.clone());
    let space = space_id.as_ref().and_then(|s| b.spaces.get(s));
    Look {
        color: space.map(|s| s.color.clone()),
        theme: space.and_then(|s| s.theme.clone()),
        space_id,
        tab_layout: tab_layout_of(b, window_id),
        appearance: b.settings.str("appearance").unwrap_or("auto").to_owned(),
    }
}

/// Whether the space wears Bay's own look.
pub fn is_bay_theme(theme: Option<&bay_state::model::SpaceTheme>) -> bool {
    theme.is_some_and(|t| t.colors.iter().map(String::as_str).eq(BAY_THEME))
}

/// The space's look set to Bay's theme (`None`) or a preset colour.
pub fn pick_color(b: &mut Browser, space_id: &str, color: Option<&str>) {
    let theme = match color {
        None => Some(bay_state::model::SpaceTheme {
            colors: BAY_THEME.map(str::to_owned).to_vec(),
            intensity: bay_state::number::JsNumber(0.5),
            grain: bay_state::number::JsNumber(0.3),
            extra: Default::default(),
        }),
        Some(_) => None,
    };
    b.update_space(
        space_id,
        bay_state::store::SpacePatch {
            color: Some(color.unwrap_or("purple").to_owned()),
            theme: Some(theme),
            ..Default::default()
        },
    );
}

/// Sidebar or Classic: the window's layout switched when it differs.
pub fn pick_layout(b: &mut Browser, window_id: &str, layout: &str) {
    if tab_layout_of(b, window_id) != layout {
        b.toggle_tab_layout(window_id);
    }
}

pub fn pick_appearance(b: &mut Browser, appearance: &str) {
    b.update_settings([("appearance".to_owned(), json!(appearance))]);
}

/// Skip puts the look back as the step found it.
pub fn restore_look(b: &mut Browser, window_id: &str, look: &Look) {
    if let (Some(space), Some(color)) = (&look.space_id, &look.color) {
        b.update_space(
            space,
            bay_state::store::SpacePatch {
                color: Some(color.clone()),
                theme: Some(look.theme.clone().flatten()),
                ..Default::default()
            },
        );
    }
    pick_layout(b, window_id, &look.tab_layout);
    if b.settings.str("appearance").unwrap_or("auto") != look.appearance {
        pick_appearance(b, &look.appearance);
    }
}

/// The postcard's lines for the look chosen.
pub fn personalize_picked(b: &Browser, window_id: &str) -> Vec<String> {
    let look = look_of(b, window_id);
    let theme = match &look.theme {
        Some(Some(_)) => Some("Bay".to_owned()),
        _ => look.color.as_ref().and_then(|c| {
            THEME_COLORS
                .iter()
                .find(|(id, ..)| id == c)
                .map(|(_, name, _)| (*name).to_owned())
        }),
    };
    let mut lines: Vec<String> = theme.map(|t| format!("{t} theme")).into_iter().collect();
    lines.push(
        if look.tab_layout == "sidebar" {
            "Tabs down the side"
        } else {
            "Tabs along the top"
        }
        .into(),
    );
    if let Some((.., line)) = APPEARANCES.iter().find(|(v, ..)| *v == look.appearance) {
        lines.push((*line).into());
    }
    lines
}

// MARK: Search (searchStep.tsx)

/// The engines offered, two rows of four; the one you have takes the last place if it isn't among them.
pub const ENGINES: [&str; 8] = [
    "google",
    "duckduckgo",
    "bing",
    "kagi",
    "ecosia",
    "brave",
    "perplexity",
    "startpage",
];

/// What typing a single word does: value, title, subtitle, the postcard's line.
pub const TYPED: [(&str, &str, &str, &str); 2] = [
    (
        "website",
        "Go to the site",
        "“github” opens github.com",
        "Typing a word goes to the site",
    ),
    (
        "search",
        "Search for it",
        "“github” searches the web",
        "Typing a word searches for it",
    ),
];

/// The engines' ids the step offers, given every engine's id and the current one.
pub fn offered_engines(all: &[String], current: &str) -> Vec<String> {
    let mut offered: Vec<String> = ENGINES
        .iter()
        .filter(|id| all.iter().any(|e| e == *id))
        .map(|id| (*id).to_owned())
        .collect();
    if all.iter().any(|e| e == current) && !offered.iter().any(|e| e == current) {
        offered.truncate(ENGINES.len() - 1);
        offered.push(current.to_owned());
    }
    offered
}

/// Continue: the engine and what a typed word does, and the postcard's lines.
pub fn apply_search(b: &mut Browser, engine: &str, typed: &str) -> Vec<String> {
    b.set_search_engine(engine);
    b.update_settings([("commandBarPreference".to_owned(), json!(typed))]);
    let name = b
        .settings
        .search_engines()
        .into_iter()
        .find(|e| e.id == engine)
        .map_or_else(|| "your engine".to_owned(), |e| e.name);
    let typed_line = TYPED
        .iter()
        .find(|(v, ..)| *v == typed)
        .map_or("", |(.., line)| line);
    vec![format!("Search with {name}"), typed_line.to_owned()]
}

// MARK: Pinned tabs (sites.ts)

/// The sites to pin: id, title, address.
pub const PINNABLE_SITES: [(&str, &str, &str); 12] = [
    ("gmail", "Gmail", "https://mail.google.com/"),
    ("calendar", "Calendar", "https://calendar.google.com/"),
    ("slack", "Slack", "https://app.slack.com/"),
    ("notion", "Notion", "https://www.notion.so/"),
    ("figma", "Figma", "https://www.figma.com/"),
    ("github", "GitHub", "https://github.com/"),
    ("linear", "Linear", "https://linear.app/"),
    ("docs", "Docs", "https://docs.google.com/"),
    ("drive", "Drive", "https://drive.google.com/"),
    ("outlook", "Outlook", "https://outlook.office.com/mail/"),
    ("youtube", "YouTube", "https://www.youtube.com/"),
    ("spotify", "Spotify", "https://open.spotify.com/"),
];

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or("", |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host).to_ascii_lowercase();
    host.strip_prefix("www.")
        .map_or(host.clone(), str::to_owned)
}

/// The sites visited three times or more, most visited first, four at most: chosen as the step opens.
pub fn preselected_sites(history: &[(String, f64)]) -> Vec<String> {
    let mut visits: std::collections::HashMap<String, f64> = Default::default();
    for (url, count) in history {
        let host = host_of(url);
        if !host.is_empty() {
            *visits.entry(host).or_default() += count;
        }
    }
    let mut found: Vec<(&str, f64)> = PINNABLE_SITES
        .iter()
        .filter_map(|(id, _, url)| {
            let count = visits.get(&host_of(url)).copied().unwrap_or(0.);
            (count >= 3.).then_some((*id, count))
        })
        .collect();
    found.sort_by(|a, b| b.1.total_cmp(&a.1));
    found.into_iter().take(4).map(|(id, _)| id.into()).collect()
}

/// The window's space's history as (address, visits), for the preselection.
pub fn history_of(b: &Browser, window_id: &str) -> Vec<(String, f64)> {
    let space = b.windows.get(window_id).map(|w| w.space_id.as_str());
    space
        .and_then(|s| b.history.get(s))
        .map(|list| list.iter().map(|h| (h.url.clone(), h.visits.0)).collect())
        .unwrap_or_default()
}

/// Pins the sites chosen that the window hasn't pinned, behind the tab it shows (pinSites).
pub fn pin_sites(b: &mut Browser, window_id: &str, ids: &[String]) {
    if !b.windows.contains_key(window_id) {
        return;
    }
    let pinned: Vec<String> = b
        .view_tab_ids(window_id, None)
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| t.pinned)
        .map(|t| t.url.clone())
        .collect();
    let shown = b.active_tab_id(window_id, None);
    for (id, _, url) in PINNABLE_SITES {
        if ids.iter().any(|i| i == id) && !pinned.iter().any(|p| p == url) {
            b.new_tab(
                window_id,
                NewTab {
                    url: Some(url.to_owned()),
                    pinned: Some(true),
                    background: true,
                    ..Default::default()
                },
            );
        }
    }
    if let Some(shown) = shown {
        b.activate(&shown, Some(window_id));
    }
}

/// The pin button's title and the postcard's line for the sites chosen.
pub fn pinned_titles(count: usize) -> (String, Vec<String>) {
    if count == 0 {
        return ("Continue".into(), Vec::new());
    }
    (
        format!("Pin {count} {}", if count == 1 { "Tab" } else { "Tabs" }),
        vec![format!(
            "{count} {} pinned",
            if count == 1 { "app" } else { "apps" }
        )],
    )
}

// MARK: Privacy (privacyStep.tsx, telemetry/copy.ts)

pub const SHARING_TOGGLE: &str = "Share anonymous crash reports and usage stats";
pub const SHARING_TITLE: &str = "Help us fix what breaks";
pub const SHARING_ROW: &str =
    "Crashes, errors, feature counts and speed. Never your sites, typing or tabs.";
pub const SHARING_SUBTITLE: &str =
    "Off unless you turn it on. You can change it any time in Settings › Privacy & Security.";
pub const SHARING_FOOTNOTE: &str = "Sent to baybrowser.in with a random ID made on this Mac, and kept on our own servers. No third parties. Turning this off stops it at once and deletes anything waiting to be sent. This setting doesn't sync.";
/// The telemetry state's document (TELEMETRY_STATE_DOC).
pub const TELEMETRY_DOC: &str = "telemetry.json";

/// Whether the saved telemetry state shares.
pub fn sharing(saved: Option<&str>) -> bool {
    saved
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| v.get("sharing").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// The telemetry state after the choice (setSharing): turned on it gets a new install id; off, it forgets it.
pub fn sharing_doc(saved: Option<&str>, on: bool, now: f64, install_id: &str) -> String {
    let mut doc = json!({
        "version": 1, "sharing": false, "decidedAt": null, "askDoneAt": null, "installId": null, "crashCursor": 0,
        "lastVersion": null, "sessionOpen": false,
    });
    if let Some(Value::Object(old)) = saved.and_then(|t| serde_json::from_str(t).ok()) {
        doc.as_object_mut().expect("an object").extend(old);
    }
    let was = doc["sharing"].as_bool().unwrap_or(false);
    let ask_done = if doc["askDoneAt"].is_null() {
        json!(now)
    } else {
        doc["askDoneAt"].clone()
    };
    doc["decidedAt"] = json!(now);
    doc["askDoneAt"] = ask_done;
    if on != was {
        doc["sharing"] = json!(on);
        if on {
            doc["installId"] = json!(install_id);
            doc["crashCursor"] = json!(now);
        } else {
            doc["installId"] = Value::Null;
            doc["sessionOpen"] = json!(false);
        }
    }
    doc.to_string()
}

// MARK: Default browser (steps.tsx DefaultBrowserStep)

/// The postcard's lines for the system choices made.
pub fn system_picked(
    set_default: bool,
    trial: bool,
    is_default: bool,
    dock: bool,
    in_dock: bool,
    login: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    if set_default && !is_default {
        lines.push(
            if trial {
                "A week as your default browser"
            } else {
                "Bay is your default browser"
            }
            .to_owned(),
        );
    }
    if dock && !in_dock {
        lines.push("In your Dock".to_owned());
    }
    if login {
        lines.push("Opens at login".to_owned());
    }
    lines
}

// MARK: Outro

/// The shortcuts the welcome teaches.
pub const SHORTCUTS: [(&str, &str); 3] = [
    ("⌘T", "Open a new tab"),
    ("⌘L", "Go anywhere from the command bar"),
    ("⌘S", "Hide the sidebar for more room"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_on_and_skips_forget_their_lines() {
        let mut o = Onboarding::new("w", Step::Import, Vec::new(), 1);
        assert!(o.advance(Some(vec!["Your things from Chrome".into()])));
        assert_eq!(o.step, Step::Personalize);
        assert_eq!(o.step.progress_label(), "STEP 2 OF 7");
        assert!(o.advance(Some(vec!["Bay theme".into()])));
        o.back();
        assert!(o.advance(None));
        assert_eq!(o.postcard_lines(), ["Your things from Chrome"]);
        o.step = Step::Outro;
        assert!(!o.advance(None));
        assert_eq!(
            o.saved_patch(),
            json!({"step": "outro", "picked": {"import": ["Your things from Chrome"]}})
        );
    }

    #[test]
    fn launching_starts_resumes_or_leaves_it() {
        assert_eq!(at_launch(None, true, false, false), AtLaunch::MarkCompleted);
        assert_eq!(
            at_launch(None, false, false, false),
            AtLaunch::Start {
                step: Step::Import,
                picked: vec![],
                fresh: true
            }
        );
        assert_eq!(at_launch(None, false, true, false), AtLaunch::Nothing);
        let saved = r#"{"version":1,"startedAt":5,"completedAt":null,"step":"search","picked":{"import":["x"]}}"#;
        assert_eq!(
            at_launch(Some(saved), true, true, false),
            AtLaunch::Start {
                step: Step::Search,
                picked: vec![(Step::Import, vec!["x".into()])],
                fresh: false
            }
        );
        let done = r#"{"version":1,"completedAt":9}"#;
        assert_eq!(
            at_launch(Some(done), false, false, false),
            AtLaunch::Nothing
        );
        let intro = r#"{"version":1,"startedAt":5,"completedAt":null,"step":"intro"}"#;
        assert!(matches!(
            at_launch(Some(intro), false, false, false),
            AtLaunch::Start {
                step: Step::Import,
                ..
            }
        ));
        let doc: Value =
            serde_json::from_str(&patched(Some(saved), &json!({"completedAt": 10}))).unwrap();
        assert_eq!(doc["completedAt"], 10);
        assert_eq!(doc["startedAt"], 5);
    }

    #[test]
    fn the_sites_most_visited_are_chosen() {
        let history = vec![
            ("https://github.com/a".to_owned(), 2.),
            ("https://www.github.com/b".to_owned(), 2.),
            ("https://mail.google.com/".to_owned(), 9.),
            ("https://linear.app/".to_owned(), 1.),
        ];
        assert_eq!(preselected_sites(&history), ["gmail", "github"]);
        assert_eq!(
            pinned_titles(1),
            ("Pin 1 Tab".to_owned(), vec!["1 app pinned".to_owned()])
        );
    }

    #[test]
    fn the_engine_you_have_takes_the_last_place() {
        let all: Vec<String> = ["google", "bing", "duckduckgo", "yahoo"]
            .map(str::to_owned)
            .into();
        assert_eq!(
            offered_engines(&all, "yahoo"),
            ["google", "duckduckgo", "bing", "yahoo"]
        );
        assert_eq!(
            offered_engines(&all, "google"),
            ["google", "duckduckgo", "bing"]
        );
    }

    #[test]
    fn sharing_gets_an_id_and_loses_it() {
        let on = sharing_doc(None, true, 7., "id-1");
        assert!(sharing(Some(&on)));
        let doc: Value = serde_json::from_str(&on).unwrap();
        assert_eq!(doc["installId"], "id-1");
        let off: Value = serde_json::from_str(&sharing_doc(Some(&on), false, 8., "id-2")).unwrap();
        assert_eq!(off["installId"], Value::Null);
        assert_eq!(off["askDoneAt"], 7.);
        assert_eq!(
            system_picked(true, true, false, true, false, true),
            [
                "A week as your default browser",
                "In your Dock",
                "Opens at login"
            ]
        );
    }
}
