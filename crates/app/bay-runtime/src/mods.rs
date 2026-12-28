//! Mods: script-free packages that pick how Bay draws its own windows and sidebar. This works out what the ones that are
//! on add up to. A window reads the finished [`WindowStyle`] and its rows the [`SidebarLook`], so painting never looks at
//! a package or a file.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use bay_plugins::manifest::{Manifest, Refusal, valid_id};
use bay_plugins::styles::{StyleProperty, StyleValue, Styles};
use bay_state::Browser;
use bay_theme::WindowStyle;
use serde::{Deserialize, Serialize};

use crate::plugin_install::{self, Prepared};

/// Which mods are on, and in what order. It is beside plugins.json rather than in it, so a damaged order can neither stop
/// the plugins nor be mended by rewriting their settings.
pub const DOC: &str = "plugin-mods.json";
/// The kill switch that turns off mods and leaves the other plugins running.
pub const SWITCH: &str = "mods";

// MARK: What Bay draws

/// What the mods ask of a window's sidebar. The default is Bay's own look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarLook {
    /// A tab row's corner, in points; None for Bay's.
    pub radius: Option<u8>,
    /// A stripe in the accent color along the selected tab's leading edge.
    pub stripe: bool,
    /// A fainter title and a gray icon on tabs that aren't loaded.
    pub muted: bool,
    /// A larger icon in the pinned tiles.
    pub large_essentials: bool,
    pub text: TextSize,
}

/// How large the names in the sidebar are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
}

impl TextSize {
    /// Points to add to a name's size.
    pub const fn step(self) -> f32 {
        match self {
            Self::Small => -1.,
            Self::Default => 0.,
            Self::Large => 2.,
        }
    }
}

/// A mod's part in the result: what it's called in the plugins folder and what it asks for.
#[derive(Clone, Copy, Debug)]
pub struct Layer<'a> {
    pub id: &'a str,
    pub styles: &'a Styles,
}

impl<'a> Layer<'a> {
    pub fn of(manifest: &'a Manifest) -> Option<Self> {
        Some(Self {
            id: &manifest.id,
            styles: manifest.contributes.styles.as_ref()?,
        })
    }
}

/// What a property ends up as: the value, the mod it comes from, and the mods lower down that also asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub value: StyleValue,
    pub source: String,
    pub overridden: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    pub look: SidebarLook,
    pub window: WindowStyle,
    pub choices: BTreeMap<StyleProperty, Choice>,
}

/// Every property on its own: the first layer that sets it wins, also when it asks for Bay's default.
pub fn resolve<'a>(layers: impl IntoIterator<Item = Layer<'a>>) -> Resolved {
    let mut choices: BTreeMap<StyleProperty, Choice> = BTreeMap::new();
    for layer in layers {
        for (property, value) in layer.styles.iter() {
            choices
                .entry(property)
                .and_modify(|choice| choice.overridden.push(layer.id.to_owned()))
                .or_insert_with(|| Choice {
                    value: value.clone(),
                    source: layer.id.to_owned(),
                    overridden: Vec::new(),
                });
        }
    }
    let mut out = Resolved::default();
    let (look, window) = (&mut out.look, &mut out.window);
    for (property, choice) in &choices {
        let changed = !choice.value.is_default();
        match (property, &choice.value) {
            (StyleProperty::WindowFont, StyleValue::Font(font)) => window.font = Some(font.clone()),
            (StyleProperty::WindowAccent, StyleValue::Color(color)) => {
                window.accent = Some(color.clone());
            }
            (StyleProperty::WindowColors, StyleValue::Colors(colors)) => {
                window.colors.clone_from(colors);
            }
            (StyleProperty::WindowIntensity, StyleValue::Whole(percent)) => {
                window.intensity = Some(*percent);
            }
            (StyleProperty::SidebarTextSize, StyleValue::Word(word)) => {
                look.text = match *word {
                    "small" => TextSize::Small,
                    "large" => TextSize::Large,
                    _ => TextSize::Default,
                };
            }
            (StyleProperty::SidebarTabRadius, StyleValue::Whole(radius)) => {
                look.radius = Some(*radius);
            }
            (StyleProperty::SidebarTabActiveIndicator, _) => look.stripe = changed,
            (StyleProperty::SidebarTabUnloadedTone, _) => look.muted = changed,
            (StyleProperty::SidebarEssentialIconSize, _) => look.large_essentials = changed,
            // Bay's own look.
            _ => {}
        }
    }
    out.choices = choices;
    out
}

impl Resolved {
    /// The properties `id` sets that another mod decides, and which one.
    pub fn overrides_of<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = (StyleProperty, &'a str)> + 'a {
        self.choices
            .iter()
            .filter(move |(_, choice)| choice.overridden.iter().any(|other| other == id))
            .map(|(&property, choice)| (property, choice.source.as_str()))
    }
}

// MARK: What the person chose

/// plugin-mods.json.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct ModPrefs {
    /// First wins. A mod that's off keeps its place.
    #[serde(default)]
    pub order: Vec<String>,
    #[serde(default)]
    pub enabled: BTreeSet<String>,
}

impl ModPrefs {
    /// The document, or a new one when it isn't there. A damaged one is an error, never a guess.
    pub fn read(text: Option<&str>) -> Result<Self, String> {
        let Some(text) = text else {
            return Ok(Self::default());
        };
        // Read as an object first: serde would take a list for the fields in order.
        let fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(text).map_err(|e| e.to_string())?;
        let prefs =
            Self::deserialize(serde_json::Value::Object(fields)).map_err(|e| e.to_string())?;
        let distinct = prefs.order.iter().collect::<BTreeSet<_>>().len() == prefs.order.len();
        if !distinct
            || !prefs
                .order
                .iter()
                .chain(&prefs.enabled)
                .all(|id| valid_id(id))
        {
            return Err("its list of mods isn’t valid".into());
        }
        Ok(prefs)
    }

    /// `installed` in the order they're listed and applied: the kept order, then any it doesn't know by id.
    pub fn arrange<'a, T>(&self, installed: &'a [T], id: impl Fn(&T) -> &str) -> Vec<&'a T> {
        let mut out: Vec<&T> = installed.iter().collect();
        out.sort_by_cached_key(|item| {
            let id = id(item);
            let place = self.order.iter().position(|o| o == id);
            (place.unwrap_or(usize::MAX), id.to_owned())
        });
        out
    }

    /// Turns `id` on. A mod that wasn't listed goes first: it was previewed over the others, so it looks as it did.
    pub fn apply(&mut self, id: &str) {
        if !self.order.iter().any(|o| o == id) {
            self.order.insert(0, id.to_owned());
        }
        self.enabled.insert(id.to_owned());
    }

    pub fn set_enabled(&mut self, id: &str, on: bool) {
        if on {
            self.enabled.insert(id.to_owned());
        } else {
            self.enabled.remove(id);
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.order.retain(|o| o != id);
        self.enabled.remove(id);
    }

    /// Moves `id` one place up or down among `shown`, the ids as they're listed. False at either end.
    pub fn shift(&mut self, id: &str, up: bool, shown: &[String]) -> bool {
        let Some(from) = shown.iter().position(|s| s == id) else {
            return false;
        };
        let to = if up {
            from.checked_sub(1)
        } else {
            Some(from + 1).filter(|to| *to < shown.len())
        };
        let Some(to) = to else {
            return false;
        };
        let mut order = shown.to_vec();
        order.swap(from, to);
        self.order = order;
        true
    }
}

/// The way back from the last switch or move, while the mods it was about are still the ones installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Undo {
    pub before: ModPrefs,
    /// Each installed mod's package digest when the change was made.
    pub installed: BTreeMap<String, String>,
}

impl Undo {
    pub fn holds(&self, installed: &BTreeMap<String, String>) -> bool {
        self.installed == *installed
    }
}

// MARK: Where they apply

/// Why the mods that are on don't show in a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inactive {
    SafeMode,
    Halted,
    Private,
    SmallWindow,
    TopTabs,
    Replaced,
    SidebarHidden,
}

impl Inactive {
    /// Whether the window's font and colors are Bay's own too, not just its sidebar.
    pub fn is_whole_window(self) -> bool {
        matches!(self, Self::SafeMode | Self::Halted | Self::Private)
    }

    pub fn reason(self) -> &'static str {
        match self {
            Self::SafeMode => "Safe Mode is on, so Bay draws its own sidebar.",
            Self::Halted => "Bay turned mods off for this release. Your choices are kept.",
            Self::Private => "Mods don’t change Incognito windows.",
            Self::SmallWindow => "This window has no sidebar. Mods still set its font and colors.",
            Self::TopTabs => {
                "Tabs are at the top of the window. Mods still set its font and colors."
            }
            Self::Replaced => {
                "A plugin draws this window’s sidebar. Mods still set its font and colors."
            }
            Self::SidebarHidden => "The sidebar is hidden. Mods show again with it.",
        }
    }
}

/// Why the window has no sidebar of Bay's for mods to change; `replaced` when a plugin draws it.
pub fn inactive_in(b: &Browser, window: &str, replaced: bool) -> Option<Inactive> {
    let w = b.windows.get(window)?;
    let layout = w.tab_layout.as_deref().or(b.settings.str("tabLayout"));
    if w.incognito {
        Some(Inactive::Private)
    } else if w.is_small() {
        Some(Inactive::SmallWindow)
    } else if replaced {
        Some(Inactive::Replaced)
    } else if layout == Some("top") {
        Some(Inactive::TopTabs)
    } else {
        (!w.sidebar_open).then_some(Inactive::SidebarHidden)
    }
}

// MARK: In words

/// What a property changes, as a line in a review or a list.
pub fn property_name(property: StyleProperty) -> &'static str {
    match property {
        StyleProperty::WindowFont => "Font",
        StyleProperty::WindowAccent => "Accent color",
        StyleProperty::WindowColors => "Window colors",
        StyleProperty::WindowIntensity => "Color intensity",
        StyleProperty::SidebarTextSize => "Sidebar text",
        StyleProperty::SidebarTabRadius => "Sidebar row corners",
        StyleProperty::SidebarTabActiveIndicator => "Selected tab",
        StyleProperty::SidebarTabUnloadedTone => "Unloaded tabs",
        StyleProperty::SidebarEssentialIconSize => "Pinned tile icons",
    }
}

/// Whether it changes the whole window rather than its sidebar.
pub fn is_window_style(property: StyleProperty) -> bool {
    matches!(
        property,
        StyleProperty::WindowFont
            | StyleProperty::WindowAccent
            | StyleProperty::WindowColors
            | StyleProperty::WindowIntensity
    )
}

/// What a value does to it: “4 pt”, “A stripe in the accent color”.
pub fn value_name(property: StyleProperty, value: &StyleValue) -> String {
    match value {
        value if value.is_default() => "Bay’s own look".into(),
        StyleValue::Whole(percent) if property == StyleProperty::WindowIntensity => {
            format!("{percent}%")
        }
        StyleValue::Whole(0) => "Square".into(),
        StyleValue::Whole(points) => format!("Rounded by {points} pt"),
        StyleValue::Color(color) => color.clone(),
        StyleValue::Colors(colors) => colors.join(", "),
        StyleValue::Font(font) => font_name(font).into(),
        StyleValue::Word(word) => match property {
            StyleProperty::SidebarTextSize if *word == "small" => "Smaller".into(),
            StyleProperty::SidebarTextSize | StyleProperty::SidebarEssentialIconSize => {
                "Larger".into()
            }
            StyleProperty::SidebarTabActiveIndicator => "A stripe in the accent color".into(),
            StyleProperty::SidebarTabUnloadedTone => "Fainter, with gray icons".into(),
            _ => (*word).into(),
        },
    }
}

/// The system's own faces that a font can be called by, with the name people see.
pub const SYSTEM_FONTS: [(&str, &str); 3] = [
    ("rounded", "System Rounded"),
    ("serif", "System Serif"),
    ("mono", "System Mono"),
];

pub fn font_name(font: &str) -> &str {
    SYSTEM_FONTS
        .iter()
        .find(|(word, _)| *word == font)
        .map_or(font, |(_, name)| name)
}

/// “Selected tab: a stripe…”, with the name the manifest uses for people who write mods.
pub fn style_line(property: StyleProperty, value: &StyleValue) -> String {
    format!(
        "{}: {}",
        property_name(property),
        value_name(property, value)
    )
}

// MARK: The mods Bay comes with

pub struct Bundled {
    pub id: &'static str,
    manifest: &'static str,
}

macro_rules! bundled {
    ($($id:literal),+) => {
        &[$(Bundled {
            id: $id,
            manifest: include_str!(concat!("../../../../docs/plugins/mods/", $id, "/manifest.json")),
        }),+]
    };
}

/// Off until someone applies one, and the same packages the plugin guide shows.
pub const BUNDLED: &[Bundled] = bundled![
    "active-stripe",
    "ghost-tabs",
    "big-essentials",
    "square-tabs",
    "nord",
    "catppuccin",
    "paper",
    "terminal"
];

const BUNDLED_SOURCE: &str = "bundled:";

impl Bundled {
    pub fn manifest(&self) -> Manifest {
        bay_plugins::manifest::check(self.manifest).expect("Bay's own mods are checked in tests")
    }
}

/// Whether an approval's source is this build of Bay rather than a folder.
pub fn is_bundled(source: &str) -> bool {
    source.starts_with(BUNDLED_SOURCE)
}

/// Stages one of Bay's own mods for the same review a folder gets.
pub fn prepare_bundled(root: &Path, approvals: &Path, id: &str) -> Result<Prepared, Refusal> {
    let bundled = BUNDLED
        .iter()
        .find(|b| b.id == id)
        .ok_or_else(|| Refusal("Bay doesn’t come with this mod".into()))?;
    let folder = tempfile::tempdir().map_err(|e| Refusal(e.to_string()))?;
    std::fs::write(folder.path().join("manifest.json"), bundled.manifest)
        .map_err(|e| Refusal(e.to_string()))?;
    plugin_install::prepare_from(
        root,
        approvals,
        folder.path(),
        Some(format!("{BUNDLED_SOURCE}{id}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_install::{APPROVALS_DIR, ReviewDecision, prepare};
    use serde_json::json;

    fn styles(id: &str, styles: serde_json::Value) -> Manifest {
        bay_plugins::manifest::check(
            &json!({"manifestVersion":2,"apiVersion":1,"kind":"mod","id":id,"name":id,"version":"1",
                "capabilities":[],"contributes":{"styles":styles}})
            .to_string(),
        )
        .unwrap()
    }

    fn look(mods: &[&Manifest]) -> Resolved {
        resolve(mods.iter().filter_map(|m| Layer::of(m)))
    }

    fn square() -> Manifest {
        styles("square-tabs", json!({"sidebar.tab": {"radius": 0}}))
    }

    fn soft() -> Manifest {
        styles(
            "soft-focus",
            json!({"sidebar.tab": {"radius": 8}, "sidebar.tab.active": {"indicator": "stripe"}}),
        )
    }

    #[test]
    fn no_mods_is_bays_own_look() {
        assert_eq!(look(&[]), Resolved::default());
        assert_eq!(look(&[]).look, SidebarLook::default());
    }

    #[test]
    fn each_property_goes_to_the_first_mod_that_sets_it() {
        let (square, soft) = (square(), soft());
        let both = look(&[&square, &soft]);
        assert_eq!(both.look.radius, Some(0));
        assert!(both.look.stripe);
        assert_eq!(
            both.overrides_of("soft-focus").collect::<Vec<_>>(),
            [(StyleProperty::SidebarTabRadius, "square-tabs")]
        );
        assert_eq!(both.overrides_of("square-tabs").count(), 0);
        assert_eq!(look(&[&soft, &square]).look.radius, Some(8));
        // Without the first, the second's radius counts and its stripe stays.
        let alone = look(&[&soft]);
        assert_eq!((alone.look.radius, alone.look.stripe), (Some(8), true));
    }

    #[test]
    fn a_look_and_a_small_mod_add_up() {
        let look_mod = styles(
            "nord-like",
            json!({"window": {"font": "mono", "accent": "#88C0D0", "colors": ["#5E81AC"], "intensity": 60},
                "sidebar.text": {"size": "small"}}),
        );
        let plain_font = styles(
            "plain-font",
            json!({"window": {"font": "default"}, "sidebar.text": {"size": "large"}}),
        );
        let resolved = look(&[&plain_font, &look_mod]);
        assert_eq!(
            resolved.window,
            WindowStyle {
                font: None,
                accent: Some("#88C0D0".into()),
                colors: vec!["#5E81AC".into()],
                intensity: Some(60),
            }
        );
        assert_eq!(resolved.look.text, TextSize::Large);
        let alone = look(&[&look_mod]);
        assert_eq!(alone.window.font.as_deref(), Some("mono"));
        assert_eq!(alone.look.text, TextSize::Small);
    }

    #[test]
    fn values_read_as_words() {
        let line = |property, value| style_line(property, &value);
        assert_eq!(
            line(StyleProperty::WindowFont, StyleValue::Font("serif".into())),
            "Font: System Serif"
        );
        assert_eq!(
            line(StyleProperty::WindowIntensity, StyleValue::Whole(0)),
            "Color intensity: 0%"
        );
        assert_eq!(
            line(StyleProperty::SidebarTextSize, StyleValue::Word("small")),
            "Sidebar text: Smaller"
        );
        assert_eq!(
            line(StyleProperty::WindowColors, StyleValue::Word("default")),
            "Window colors: Bay’s own look"
        );
    }

    #[test]
    fn an_explicit_default_beats_the_mods_below_it() {
        let plain = styles(
            "plain-tabs",
            json!({"sidebar.tab.active": {"indicator": "default"}}),
        );
        let soft = soft();
        let resolved = look(&[&plain, &soft]);
        assert!(!resolved.look.stripe);
        assert_eq!(resolved.look.radius, Some(8));
        assert!(look(&[&soft, &plain]).look.stripe);
    }

    #[test]
    fn a_new_mod_goes_first_and_an_update_or_a_switch_keeps_its_place() {
        let mut prefs = ModPrefs::default();
        for id in ["square-tabs", "soft-focus", "ghost-tabs"] {
            prefs.apply(id);
        }
        let order = ["ghost-tabs", "soft-focus", "square-tabs"];
        assert_eq!(prefs.order, order);
        prefs.set_enabled("soft-focus", false);
        assert_eq!(prefs.order, order);
        prefs.apply("soft-focus");
        assert_eq!(prefs.order, order);
        assert!(prefs.enabled.contains("soft-focus"));
        prefs.forget("soft-focus");
        assert_eq!(prefs.order, ["ghost-tabs", "square-tabs"]);
        assert!(!prefs.enabled.contains("soft-focus"));
    }

    #[test]
    fn moving_swaps_neighbours_and_stops_at_the_ends() {
        let mut prefs = ModPrefs {
            order: vec!["bb".into(), "gone".into(), "aa".into()],
            enabled: BTreeSet::new(),
        };
        let installed = ["aa".to_owned(), "bb".to_owned(), "cc".to_owned()];
        let shown = |prefs: &ModPrefs| {
            prefs
                .arrange(&installed, |id| id)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&prefs), ["bb", "aa", "cc"]);
        let list = shown(&prefs);
        assert!(!prefs.shift("bb", true, &list) && !prefs.shift("cc", false, &list));
        assert!(!prefs.shift("missing", true, &list));
        assert!(prefs.shift("cc", true, &list));
        assert_eq!(shown(&prefs), ["bb", "cc", "aa"]);
    }

    #[test]
    fn a_damaged_order_is_an_error_and_a_missing_one_is_empty() {
        assert_eq!(ModPrefs::read(None), Ok(ModPrefs::default()));
        for text in [
            "",
            "[]",
            r#"{"order":"square-tabs"}"#,
            r#"{"order":["square-tabs","square-tabs"]}"#,
            r#"{"enabled":["../up"]}"#,
        ] {
            assert!(ModPrefs::read(Some(text)).is_err(), "{text}");
        }
        let mut prefs = ModPrefs::default();
        prefs.apply("square-tabs");
        let text = serde_json::to_string(&prefs).unwrap();
        assert_eq!(ModPrefs::read(Some(&text)), Ok(prefs));
    }

    #[test]
    fn undo_holds_only_for_the_same_packages() {
        let installed = BTreeMap::from([("square-tabs".to_owned(), "a".repeat(64))]);
        let undo = Undo {
            before: ModPrefs::default(),
            installed: installed.clone(),
        };
        assert!(undo.holds(&installed));
        let updated = BTreeMap::from([("square-tabs".to_owned(), "b".repeat(64))]);
        assert!(!undo.holds(&updated) && !undo.holds(&BTreeMap::new()));
    }

    #[test]
    fn bays_own_mods_install_through_review_and_stay_apart_from_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (root, approvals) = (dir.path().join("Plugins"), dir.path().join(APPROVALS_DIR));
        for bundled in BUNDLED {
            assert_eq!(bundled.manifest().id, bundled.id);
            let prepared = prepare_bundled(&root, &approvals, bundled.id).unwrap();
            assert!(is_bundled(prepared.source()) && prepared.diff().requires_review());
            assert!(
                !prepared
                    .diff()
                    .added
                    .iter()
                    .any(|claim| !claim.starts_with("style."))
            );
            prepared
                .activate(&root, &approvals, ReviewDecision::Approved)
                .unwrap();
        }
        assert_eq!(bay_plugins::files::manifests(&root).0.len(), BUNDLED.len());
        assert!(prepare_bundled(&root, &approvals, "dashboard").is_err());
    }

    #[test]
    fn an_id_never_changes_between_a_mod_and_a_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let (root, approvals) = (dir.path().join("Plugins"), dir.path().join(APPROVALS_DIR));
        let source = dir.path().join("source");
        std::fs::create_dir(&source).unwrap();
        let write = |manifest: &serde_json::Value| {
            std::fs::write(source.join("manifest.json"), manifest.to_string()).unwrap();
        };
        let mod_manifest = json!({"manifestVersion":2,"apiVersion":1,"kind":"mod","id":"square-tabs","name":"Square",
            "version":"1","capabilities":[],"contributes":{"styles":{"sidebar.tab":{"radius":0}}}});
        let plugin = json!({"manifestVersion":2,"apiVersion":1,"id":"square-tabs","name":"Square","version":"2"});
        write(&mod_manifest);
        prepare(&root, &approvals, &source)
            .unwrap()
            .activate(&root, &approvals, ReviewDecision::Approved)
            .unwrap();
        write(&plugin);
        std::fs::write(source.join("main.js"), "").unwrap();
        let refused = prepare(&root, &approvals, &source).unwrap_err().0;
        assert!(refused.contains("a mod with this id"), "{refused}");
        assert!(
            plugin_install::executable(
                &root,
                &approvals,
                &bay_plugins::files::manifest_in(&root.join("square-tabs")).unwrap()
            )
            .is_ok()
        );

        plugin_install::uninstall(&root, &approvals, "square-tabs").unwrap();
        prepare(&root, &approvals, &source)
            .unwrap()
            .activate(&root, &approvals, ReviewDecision::Approved)
            .unwrap();
        std::fs::remove_file(source.join("main.js")).unwrap();
        write(&mod_manifest);
        let refused = prepare(&root, &approvals, &source).unwrap_err().0;
        assert!(refused.contains("a plugin with this id"), "{refused}");
        // Nor does a mod's folder become one Bay runs code from by itself.
        let watched = plugin_install::prepare_development(
            &dir.path().join("Other"),
            &dir.path().join("OtherApprovals"),
            &source,
        );
        assert!(watched.unwrap_err().0.contains("isn’t watched"));
    }
}
