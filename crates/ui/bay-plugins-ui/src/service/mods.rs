//! Mods (bay_runtime::mods): which ones are on and in what order, the draft being previewed, and the finished look each
//! window and its sidebar read. A mod has no process, page or bridge; everything here works on its checked manifest.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use bay_plugins::manifest::Manifest;
use bay_plugins::styles::{StyleProperty, StyleValue, Styles};
use bay_runtime::mods::{self as rules, Inactive, Layer, ModPrefs, Resolved, SidebarLook, Undo};
pub use bay_runtime::mods::{property_name, style_line, value_name};
use bay_runtime::plugin_install::{self, Prepared, ReviewDecision};
use bay_state::Browser;
use bay_theme::WindowStyle;
use gpui::App;
use serde_json::{Value, json};

use super::{Entry, HALTED, MODEL, Status, add, approvals, data_dir, recovery, reload, root};

/// Why a mod that's on doesn't show while its own switch holds.
const MODS_HALTED: &str = "Bay turned mods off for this release (Settings › Advanced says why)";

/// A checked package shown in one window before it's added. Dropping it leaves what's installed as it was.
struct Draft {
    prepared: Prepared,
    /// The regular window it shows in; None when there was none.
    window: Option<String>,
    /// The candidate rather than what the window looked like before.
    shown: bool,
    resolved: Resolved,
}

#[derive(Default)]
struct State {
    prefs: ModPrefs,
    /// plugin-mods.json couldn't be read. Bay draws its own sidebar until Reset Mods writes a new one.
    damaged: Option<String>,
    halted: bool,
    /// Each installed mod's digest; None when its files don't match what was approved.
    installed: BTreeMap<String, Option<String>>,
    /// Bundled mod ids whose installed entry currently carries a bundled approval source,
    /// refreshed on `mods::refresh()` so Settings render frames do not touch disk.
    bundled_owned: BTreeSet<String>,
    resolved: Resolved,
    undo: Option<Undo>,
    draft: Option<Draft>,
    /// The look each window's rows last read, and the window's own style, for the harness.
    drawn: BTreeMap<String, (SidebarLook, Rc<WindowStyle>)>,
}

thread_local! { static STATE: RefCell<State> = RefCell::default(); }

fn count(event: &'static str) {
    if let Some(desktop) = MODEL.with_borrow(|m| m.desktop.clone()) {
        desktop.count(event);
    }
}

pub fn halted() -> bool {
    super::halted() || STATE.with_borrow(|s| s.halted)
}

/// Whether anything a mod asks for is drawn at all.
fn paused() -> Option<Inactive> {
    if recovery::safe_mode() {
        Some(Inactive::SafeMode)
    } else {
        halted().then_some(Inactive::Halted)
    }
}

fn manifests() -> Vec<Manifest> {
    MODEL.with_borrow(|m| {
        m.entries
            .iter()
            .map(|e| &e.manifest)
            .filter(|manifest| manifest.is_mod())
            .cloned()
            .collect()
    })
}

/// The approved mods that are on, first wins, with `candidate` in the place it would have.
fn resolve(state: &State, manifests: &[Manifest], candidate: Option<&Manifest>) -> Resolved {
    if state.damaged.is_some() {
        return rules::resolve(candidate.and_then(Layer::of));
    }
    let mut prefs = state.prefs.clone();
    let mut mods: Vec<&Manifest> = manifests
        .iter()
        .filter(|m| matches!(state.installed.get(&m.id), Some(Some(_))))
        .filter(|m| candidate.is_none_or(|c| c.id != m.id))
        .collect();
    if let Some(candidate) = candidate {
        prefs.apply(&candidate.id);
        mods.push(candidate);
    }
    rules::resolve(
        prefs
            .arrange(&mods, |m| &m.id)
            .into_iter()
            .filter(|m| prefs.enabled.contains(&m.id))
            .filter_map(|m| Layer::of(m)),
    )
}

/// Works the looks out again after anything they depend on changed. Rows only read the outcome.
fn update() {
    let manifests = manifests();
    STATE.with_borrow_mut(|s| {
        s.resolved = resolve(s, &manifests, None);
        if let Some(mut draft) = s.draft.take() {
            draft.resolved = resolve(s, &manifests, Some(draft.prepared.manifest()));
            s.draft = Some(draft);
        }
    });
    dress_windows();
}

/// Gives the windows the font and colors the mods add up to, and the previewed one the draft's.
fn dress_windows() {
    if paused().is_some() {
        return bay_theme::set_window_styles(Default::default(), None);
    }
    STATE.with_borrow(|s| {
        let preview = s
            .draft
            .as_ref()
            .filter(|draft| draft.shown)
            .and_then(|draft| Some((draft.window.clone()?, draft.resolved.window.clone())));
        bay_theme::set_window_styles(s.resolved.window.clone(), preview);
    });
}

pub(super) fn start(off: bool) {
    let read = data_dir()
        .ok_or_else(|| "The plugin data folder isn’t available".to_owned())
        .and_then(|dir| dir.read(rules::DOC).map_err(|e| e.to_string()))
        .and_then(|text| ModPrefs::read(text.as_deref()));
    let damaged = STATE.with_borrow_mut(|s| {
        s.halted = off;
        match read {
            Ok(prefs) => s.prefs = prefs,
            Err(error) => s.damaged = Some(format!("Couldn’t read {}: {error}", rules::DOC)),
        }
        s.damaged.is_some()
    });
    if damaged {
        count("mods_recovered");
    }
}

pub(super) fn enabled_in_prefs(id: &str) -> bool {
    STATE.with_borrow(|s| s.prefs.enabled.contains(id))
}

/// Checks each installed mod against its approval once the folder was read, and what each row in Settings says.
pub(super) fn refresh() {
    let manifests = manifests();
    let paths = root().zip(approvals());
    let mut installed = BTreeMap::new();
    let mut failed = false;
    for manifest in &manifests {
        let id = &manifest.id;
        let checked = paths
            .as_ref()
            .ok_or_else(|| "The plugin approval folder isn’t available".to_owned())
            .and_then(|(root, approvals)| {
                plugin_install::executable(root, approvals, manifest).map_err(|e| e.0)
            });
        let on = enabled_in_prefs(id);
        let (status, error) = match &checked {
            _ if super::removing(id) => {
                (Status::Failed, Some("Removal pending. Try Remove again."))
            }
            Err(error) => (Status::Failed, Some(error.as_str())),
            Ok(_) if !on => (Status::Off, None),
            Ok(_) if recovery::safe_mode() => (Status::Off, Some(recovery::PAUSED)),
            Ok(_) if super::halted() => (Status::Off, Some(HALTED)),
            Ok(_) if halted() => (Status::Off, Some(MODS_HALTED)),
            Ok(_) => (Status::Running, None),
        };
        failed |= on
            && status == Status::Failed
            && MODEL.with_borrow(|m| {
                m.entries
                    .iter()
                    .any(|e| e.manifest.id == *id && e.status != Status::Failed)
            });
        MODEL.with_borrow_mut(|m| {
            super::set_entry(m, id, Some(status), Some(error.map(str::to_owned)));
        });
        installed.insert(
            id.clone(),
            checked
                .ok()
                .map(|package| package.digest)
                .filter(|_| !super::removing(id)),
        );
    }
    let mut bundled_owned = BTreeSet::new();
    if let Some((_, approvals)) = paths.as_ref() {
        for bundled in rules::BUNDLED {
            if super::manifest_of(bundled.id).is_ok()
                && plugin_install::active_source(approvals, bundled.id)
                    .is_ok_and(|s| s.as_deref().is_some_and(rules::is_bundled))
            {
                bundled_owned.insert(bundled.id.to_owned());
            }
        }
    }
    STATE.with_borrow_mut(|s| {
        s.installed = installed;
        s.bundled_owned = bundled_owned;
    });
    if paused().is_some() {
        // A preview must not outlive the way out of it.
        cancel_quietly();
    }
    update();
    if failed {
        count("mods_recovered");
    }
}

/// The mods' own kill switch: the other plugins go on running, and the choices are kept.
pub fn set_halted(off: bool, cx: &mut App) {
    let changed = STATE.with_borrow_mut(|s| std::mem::replace(&mut s.halted, off) != off);
    if changed && super::loaded() {
        refresh();
        cx.refresh_windows();
    }
}

// MARK: What the windows read

/// Why mods don't show in the window, if they don't.
pub fn inactive(b: &Browser, window: &str) -> Option<Inactive> {
    paused().or_else(|| rules::inactive_in(b, window, super::ui::owns_window(window)))
}

/// How the window's sidebar draws its tabs: Bay's own look unless mods apply there.
pub fn look(b: &Browser, window: &str) -> SidebarLook {
    let blocked = inactive(b, window).is_some_and(|why| why != Inactive::SidebarHidden);
    STATE.with_borrow_mut(|s| {
        let look = if blocked {
            SidebarLook::default()
        } else {
            s.draft
                .as_ref()
                .filter(|draft| draft.shown && draft.window.as_deref() == Some(window))
                .map_or(s.resolved.look, |draft| draft.resolved.look)
        };
        let drawn = (look, bay_theme::window_style(b, Some(window)));
        if s.drawn.get(window) != Some(&drawn) {
            s.drawn.insert(window.to_owned(), drawn);
        }
        look
    })
}

/// Why a mod with these styles doesn't show all of them in the window.
pub fn hidden_reason(
    b: &Browser,
    window: &str,
    styles: &[(StyleProperty, StyleValue)],
) -> Option<&'static str> {
    let why = inactive(b, window)?;
    let in_sidebar = styles
        .iter()
        .any(|(property, _)| !rules::is_window_style(*property));
    (why.is_whole_window() || in_sidebar).then(|| why.reason())
}

// MARK: What Settings shows

/// A mod in Settings' list.
pub struct Listed {
    pub entry: Entry,
    /// The properties it sets that a mod above it decides, and that mod's name.
    pub overridden: Vec<(StyleProperty, String)>,
}

fn names(manifests: &[Manifest]) -> BTreeMap<String, String> {
    manifests
        .iter()
        .map(|m| (m.id.clone(), m.name.clone()))
        .collect()
}

fn named(names: &BTreeMap<String, String>, id: &str) -> String {
    names.get(id).map_or(id, String::as_str).to_owned()
}

/// The installed mods, first wins.
pub fn listed() -> Vec<Listed> {
    let names = names(&manifests());
    let entries: Vec<Entry> = super::entries()
        .into_iter()
        .filter(|e| e.manifest.is_mod())
        .collect();
    STATE.with_borrow(|s| {
        s.prefs
            .arrange(&entries, |e| &e.manifest.id)
            .into_iter()
            .map(|entry| Listed {
                overridden: s
                    .resolved
                    .overrides_of(&entry.manifest.id)
                    .map(|(property, winner)| (property, named(&names, winner)))
                    .collect(),
                entry: entry.clone(),
            })
            .collect()
    })
}

/// What each property a mod sets asks for.
pub fn styles(manifest: &Manifest) -> Vec<(StyleProperty, StyleValue)> {
    manifest
        .contributes
        .styles
        .iter()
        .flat_map(Styles::iter)
        .map(|(property, value)| (property, value.clone()))
        .collect()
}

/// What a property ends up as and the name of the mod that decides it; None while Bay's own look holds.
pub fn effective(property: StyleProperty) -> Option<(StyleValue, String, String)> {
    if paused().is_some() {
        return None;
    }
    let names = names(&manifests());
    STATE.with_borrow(|s| {
        let choice = s.resolved.choices.get(&property)?;
        Some((
            choice.value.clone(),
            choice.source.clone(),
            named(&names, &choice.source),
        ))
    })
}

/// Why the order couldn't be read, while Bay's own sidebar stands in.
pub fn damaged() -> Option<String> {
    STATE.with_borrow(|s| s.damaged.clone())
}

pub fn can_undo() -> bool {
    STATE.with_borrow(|s| s.undo.as_ref().is_some_and(|undo| undo.holds(&digests(s))))
}

/// Whether Reset Mods has anything to put back.
pub fn can_reset() -> bool {
    STATE.with_borrow(|s| s.damaged.is_some() || s.prefs != ModPrefs::default())
}

/// One of the mods Bay comes with, and whether it can be added or brought up to date from here.
pub struct Offered {
    pub manifest: &'static Manifest,
    pub state: Offer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    New,
    Update,
    Installed,
    /// Something from elsewhere has its id.
    Taken,
}

pub fn offered() -> Vec<Offered> {
    static BUNDLED: std::sync::OnceLock<Vec<Manifest>> = std::sync::OnceLock::new();
    let bundled = BUNDLED.get_or_init(|| {
        rules::BUNDLED
            .iter()
            .map(rules::Bundled::manifest)
            .collect()
    });
    STATE.with_borrow(|s| {
        bundled
            .iter()
            .map(|manifest| {
                let current = super::manifest_of(&manifest.id).ok();
                let state = match current {
                    None => Offer::New,
                    Some(_) if !s.bundled_owned.contains(&manifest.id) => Offer::Taken,
                    Some(old)
                        if bay_runtime::plugin_catalog::newer(&manifest.version, &old.version) =>
                    {
                        Offer::Update
                    }
                    Some(_) => Offer::Installed,
                };
                Offered { manifest, state }
            })
            .collect()
    })
}

// MARK: Previewing

/// The draft as Settings' sheet shows it.
pub struct Preview {
    pub manifest: Manifest,
    pub source: String,
    pub update: Option<String>,
    /// The candidate rather than the original.
    pub shown: bool,
    /// Each property it sets, and the other mod that decides it instead.
    pub styles: Vec<(StyleProperty, StyleValue, Option<String>)>,
    /// The mods that lose a property to it: the property and the mod's name.
    pub overrides: Vec<(StyleProperty, String)>,
    /// Why it can't be seen in the window.
    pub hidden: Option<&'static str>,
}

pub fn preview(b: &Browser) -> Option<Preview> {
    let names = names(&manifests());
    STATE.with_borrow(|s| {
        let draft = s.draft.as_ref()?;
        let manifest = draft.prepared.manifest().clone();
        let source = draft.prepared.source();
        let choices = &draft.resolved.choices;
        let overrides = choices
            .iter()
            .filter(|(_, choice)| choice.source == manifest.id)
            .flat_map(|(property, choice)| {
                let losers = choice.overridden.iter();
                losers.map(|id| (*property, named(&names, id)))
            })
            .collect();
        Some(Preview {
            source: if rules::is_bundled(source) {
                "Comes with Bay".into()
            } else {
                format!("From {source}")
            },
            update: draft
                .prepared
                .baseline()
                .map(|p| p.manifest.version.clone()),
            shown: draft.shown,
            styles: styles(&manifest)
                .into_iter()
                .map(|(property, value)| {
                    let winner = choices.get(&property).map(|c| &c.source);
                    let winner = winner.filter(|id| **id != manifest.id);
                    (property, value, winner.map(|id| named(&names, id)))
                })
                .collect(),
            overrides,
            hidden: match &draft.window {
                None => Some("Open a browser window to see it before you add it."),
                Some(window) if !b.windows.contains_key(window) => {
                    Some("The window it was shown in is closed.")
                }
                Some(window) => hidden_reason(b, window, &styles(&manifest)),
            },
            manifest,
        })
    })
}

pub fn previewing() -> bool {
    STATE.with_borrow(|s| s.draft.is_some())
}

/// Shows a checked mod in the front regular window, and what it changes in Settings. Nothing is added until Apply.
pub(super) fn begin(prepared: Prepared, cx: &mut App) {
    if let Some(why) = paused() {
        return add::error(why.reason(), cx);
    }
    if let Some(error) = damaged() {
        return add::error(&format!("{error}. Use Reset Mods in Settings first."), cx);
    }
    if super::removing(&prepared.manifest().id) {
        return add::error("Retry Remove in Settings before adding this mod.", cx);
    }
    let host = bay_host::host(cx);
    let window = bay_runtime::plugin_host::front_public_window(host.store(cx));
    cancel(cx);
    STATE.with_borrow_mut(|s| {
        s.draft = Some(Draft {
            prepared,
            window,
            shown: true,
            resolved: Resolved::default(),
        });
    });
    update();
    count("mods_previewed");
    let conflicts =
        STATE.with_borrow(|s| {
            s.draft.as_ref().is_some_and(|draft| {
                let id = &draft.prepared.manifest().id;
                draft.resolved.choices.values().any(|c| {
                    !c.overridden.is_empty() && (c.source == *id || c.overridden.contains(id))
                })
            })
        });
    if conflicts {
        count("mods_conflicts_shown");
    }
    host.open_settings(Some("plugins"), None, cx);
    cx.refresh_windows();
}

/// Previews one of the mods Bay comes with.
pub fn choose(id: &'static str, cx: &mut App) {
    let Some((root, approvals)) = root().zip(approvals()) else {
        return add::error("Missing plugin data folder", cx);
    };
    cx.spawn(async move |cx| {
        let prepared = cx
            .background_executor()
            .spawn(async move { rules::prepare_bundled(&root, &approvals, id) })
            .await;
        cx.update(|cx| match prepared {
            Ok(prepared) => begin(prepared, cx),
            Err(error) => add::error(&error.0, cx),
        });
    })
    .detach();
}

/// Switches the previewed window between what it was and the candidate.
pub fn show(candidate: bool, cx: &mut App) {
    STATE.with_borrow_mut(|s| {
        if let Some(draft) = &mut s.draft {
            draft.shown = candidate;
        }
    });
    dress_windows();
    cx.refresh_windows();
}

fn cancel_quietly() -> bool {
    let had = STATE.with_borrow_mut(|s| s.draft.take()).is_some();
    dress_windows();
    had
}

/// Forgets the draft: its window goes back at once, and nothing was installed.
pub fn cancel(cx: &mut App) {
    if cancel_quietly() {
        count("mods_cancelled");
        cx.refresh_windows();
    }
}

pub(super) fn shutdown() {
    cancel_quietly();
}

/// Adds the draft and turns it on. The staged package and what's installed are checked again first, so what was
/// reviewed is what's added; if either changed, the draft goes and has to be reviewed again.
pub fn apply(cx: &mut App) {
    let Some(draft) = STATE.with_borrow_mut(|s| s.draft.take()) else {
        return;
    };
    let Some((root, approvals)) = root().zip(approvals()) else {
        return add::error("Missing plugin data folder", cx);
    };
    let id = draft.prepared.manifest().id.clone();
    let added = draft
        .prepared
        .activate(&root, &approvals, ReviewDecision::Approved);
    let outcome = match added {
        Ok(_) => save(|prefs| prefs.apply(&id)),
        Err(error) => Err(error.0),
    };
    if outcome.is_ok() {
        count("mods_applied");
        STATE.with_borrow_mut(|s| s.undo = None);
    }
    reload(cx);
    if let Err(error) = outcome {
        add::error(&error, cx);
    }
}

// MARK: Changing the combination

fn digests(state: &State) -> BTreeMap<String, String> {
    state
        .installed
        .iter()
        .map(|(id, digest)| (id.clone(), digest.clone().unwrap_or_default()))
        .collect()
}

fn write(prefs: &ModPrefs) -> Result<(), String> {
    let text = serde_json::to_string(prefs).map_err(|e| e.to_string())?;
    data_dir()
        .ok_or("The plugin data folder isn’t available")?
        .write(rules::DOC, &text)
        .map_err(|e| format!("Couldn’t save {}: {e}", rules::DOC))
}

/// Saved before it shows, so a full disk can't leave a look that's gone after a restart.
fn save(edit: impl FnOnce(&mut ModPrefs)) -> Result<(), String> {
    STATE.with_borrow_mut(|s| {
        if let Some(error) = &s.damaged {
            return Err(error.clone());
        }
        let mut next = s.prefs.clone();
        edit(&mut next);
        write(&next)?;
        s.prefs = next;
        Ok(())
    })
}

/// Saves a change with the way back from it.
fn change(edit: impl FnOnce(&mut ModPrefs), cx: &mut App) {
    let undo = STATE.with_borrow(|s| Undo {
        before: s.prefs.clone(),
        installed: digests(s),
    });
    match save(edit) {
        Ok(()) => STATE.with_borrow_mut(|s| s.undo = Some(undo)),
        Err(error) => return add::error(&error, cx),
    }
    reload(cx);
}

pub(super) fn set_enabled(id: &str, on: bool, cx: &mut App) {
    change(|prefs| prefs.set_enabled(id, on), cx);
}

/// Moves a mod one place up or down in the list.
pub fn shift(id: &str, up: bool, cx: &mut App) {
    let shown: Vec<String> = listed().into_iter().map(|l| l.entry.manifest.id).collect();
    let mut next = STATE.with_borrow(|s| s.prefs.clone());
    if next.shift(id, up, &shown) {
        change(|prefs| *prefs = next, cx);
    }
}

pub fn undo(cx: &mut App) {
    if !can_undo() {
        return;
    }
    let Some(undo) = STATE.with_borrow_mut(|s| s.undo.take()) else {
        return;
    };
    if let Err(error) = save(|prefs| *prefs = undo.before) {
        return add::error(&error, cx);
    }
    reload(cx);
}

/// Turns every mod off and forgets the order, also when the order can't be read. The mods, plugins and themes stay.
pub fn reset(cx: &mut App) {
    let undo = STATE.with_borrow(|s| {
        s.damaged.is_none().then(|| Undo {
            before: s.prefs.clone(),
            installed: digests(s),
        })
    });
    if let Err(error) = write(&ModPrefs::default()) {
        return add::error(&error, cx);
    }
    STATE.with_borrow_mut(|s| {
        s.prefs = ModPrefs::default();
        s.damaged = None;
        s.undo = undo;
    });
    count("mods_reset");
    reload(cx);
}

/// A removed mod leaves no place behind for another with its id.
pub(super) fn forget(id: &str) {
    if let Err(error) = save(|prefs| prefs.forget(id)) {
        eprintln!("bay: mod {id} stays in the order: {error}");
    }
}

/// Settings showed someone that one of their mods is overridden.
pub fn conflict_shown() {
    count("mods_conflicts_shown");
}

// MARK: Harness

pub(super) fn describe() -> Value {
    let choices = |resolved: &Resolved| -> Value {
        resolved
            .choices
            .iter()
            .map(|(property, choice)| {
                (
                    property.path(),
                    json!({"value":choice.value,"source":choice.source,"overridden":choice.overridden}),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    };
    let listed: Vec<String> = listed().into_iter().map(|l| l.entry.manifest.id).collect();
    let (undo, halted) = (can_undo(), halted());
    STATE.with_borrow(|s| {
        json!({
            "order": listed,
            "on": s.prefs.enabled,
            "damaged": s.damaged,
            "halted": halted,
            "styles": choices(&s.resolved),
            "undo": undo,
            "windows": s.drawn.iter().map(|(id, (look, style))| (id.clone(), json!({
                "radius": look.radius,
                "stripe": look.stripe,
                "muted": look.muted,
                "largeEssentials": look.large_essentials,
                "textStep": look.text.step(),
                "font": style.font,
                "accent": style.accent,
                "colors": style.colors,
                "intensity": style.intensity,
            }))).collect::<serde_json::Map<_, _>>(),
            "preview": s.draft.as_ref().map(|d| json!({
                "id": d.prepared.manifest().id,
                "window": d.window,
                "shown": d.shown,
                "styles": choices(&d.resolved),
            })),
        })
    })
}

/// `{"app": "plugins", "do": "mod", "step": "choose" | "show" | "apply" | "cancel" | "up" | "down" | "undo" | "reset" |
/// "halt", …}`.
pub(super) fn dev(request: &Value, id: &str, cx: &mut App) {
    let on = request["on"].as_bool().unwrap_or(true);
    match request["step"].as_str().unwrap_or_default() {
        "choose" => match rules::BUNDLED.iter().find(|b| b.id == id) {
            Some(bundled) => choose(bundled.id, cx),
            None => eprintln!("bay-dev plugins: no bundled mod {id:?}"),
        },
        "show" => show(on, cx),
        "apply" => apply(cx),
        "cancel" => cancel(cx),
        "up" => shift(id, true, cx),
        "down" => shift(id, false, cx),
        "undo" => undo(cx),
        "reset" => reset(cx),
        "halt" => set_halted(on, cx),
        other => eprintln!("bay-dev plugins: no mod step {other:?}"),
    }
}

pub fn forget_closed(b: &bay_state::Browser) {
    STATE.with_borrow_mut(|s| s.drawn.retain(|w, _| b.windows.contains_key(w)));
}
