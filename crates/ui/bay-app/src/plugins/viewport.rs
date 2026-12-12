//! A root borrows the browser's existing native tab views for one paint. Only
//! sandboxed embedded pages have a separate lifetime owned by the plugin.
use crate::{app::Shell, platform::shell::PageView};
use bay_plugins::manifest::Manifest;
use bay_runtime::{
    plugin_browser,
    plugin_viewport::{Surface, plan, plan_for_window, wrapper},
};
use bay_state::Browser;
use gpui::{AnyElement, App, NativeView, Role, SharedString, Window, div, prelude::*};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

pub(crate) use bay_runtime::plugin_viewport::contains;
pub(crate) type Renderer = Rc<dyn Fn(&Value, &mut App) -> AnyElement>;

pub(crate) fn validate(
    manifest: &Manifest,
    b: &Browser,
    slot: &str,
    view: &Value,
) -> Result<(), String> {
    plan(manifest, b, slot, view).map(|_| ())
}

struct Embed {
    token: u64,
    page: PageView,
    native: NativeView,
}
impl Drop for Embed {
    fn drop(&mut self) {
        self.page.set_visible(false);
    }
}

struct Mount {
    plugin: String,
    generation: u64,
    profile: String,
    embeds: HashMap<String, Embed>,
}

const FIRST_EMBED: u64 = 1 << 44;
thread_local! {
    static MOUNTS: RefCell<HashMap<String,Mount>> = RefCell::default();
    // Above extension pages and tabs, never registered with tab/extension event routing.
    static TOKEN: Cell<u64> = const { Cell::new(FIRST_EMBED) };
}

/// The shell queues engine events on the UI thread. Stale events cannot
/// dispose a replacement page because native tokens are never reused.
pub(crate) fn page_event(token: u64, name: &str, cx: &mut App) -> bool {
    if token < FIRST_EMBED {
        return false;
    }
    if matches!(
        name,
        "mountFailed" | "crashed" | "unresponsive" | "windowClose"
    ) {
        let owner = MOUNTS.with_borrow(|mounts| {
            mounts.iter().find_map(|(id, mount)| {
                mount
                    .embeds
                    .values()
                    .any(|embed| embed.token == token)
                    .then(|| (id.clone(), mount.plugin.clone(), mount.generation))
            })
        });
        if let Some((id, plugin, generation)) = owner {
            super::ui::drop_root(&plugin, generation, &id, cx);
        }
    }
    true
}

pub(crate) fn release(plugin: &str, window: &str) {
    MOUNTS.with_borrow_mut(|mounts| {
        mounts.retain(|id, mount| id != window || mount.plugin != plugin);
    });
}
pub(crate) fn stop(plugin: &str) {
    MOUNTS.with_borrow_mut(|mounts| mounts.retain(|_, mount| mount.plugin != plugin));
}
pub(crate) fn prune(shell: &Shell) {
    MOUNTS.with_borrow_mut(|mounts| {
        mounts.retain(|id, mount| {
            plugin_browser::window_scope(&shell.store, id)
                .is_ok_and(|(_, profile)| profile == mount.profile)
        })
    });
}

fn create(
    manifest: &Manifest,
    profile: &str,
    url: &str,
    window: &mut Window,
    cx: &mut App,
) -> Option<Embed> {
    let document = wrapper(manifest, url)?;
    let token = TOKEN.get();
    TOKEN.set(token.checked_add(1)?);
    let page = PageView::new(
        token,
        false,
        profile,
        Some(&document),
        None,
        &format!("plugin-embed-{token}"),
        false,
    )?;
    crate::platform::prepare_embedded_page(&page);
    let native = crate::platform::attach_page(&page, window, cx).ok()?;
    native.set_background(gpui::rgb(0xffffff), cx);
    page.set_visible(true);
    Some(Embed {
        token,
        page,
        native,
    })
}

// Return control to the standard page card whenever it has host-owned UI to
// show, including permissions, screen sharing, fullscreen and crash recovery.
pub(crate) fn needs_card(shell: &Shell, tab: &str, cx: &App) -> bool {
    let facts = shell.page_facts(tab);
    let shares = &shell.media.state.shares;
    shell.pages_fullscreen(tab)
        || facts.crashed
        || facts.unresponsive
        || facts.blocked_page.is_some()
        || shell.store.find.get(tab).is_some_and(|find| find.open)
        || cx
            .try_global::<crate::prompts::PromptState>()
            .is_some_and(|p| p.prompts.has_any(tab))
        || shares.request_of(tab).is_some()
        || shares.tab_shares.contains_key(tab)
        || shares.tab_shares.values().any(|s| s.captured_tab_id == tab)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    plugin: &str,
    generation: u64,
    manifest: &Manifest,
    view: &Value,
    window_id: &str,
    entity: &gpui::Entity<Shell>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Renderer> {
    // Take ownership before doing engine work so every early return releases
    // the previous embeds and no borrow spans a native page creation.
    let old = MOUNTS.with_borrow_mut(|mounts| mounts.remove(window_id));
    let shell = entity.read(cx);
    let (id, profile) = plugin_browser::window_scope(&shell.store, window_id).ok()?;
    let handle = shell.window_handle(window_id)?;
    if id != window_id || handle != window.window_handle() {
        return None;
    }
    let surfaces = plan_for_window(manifest, &shell.store, window_id, "root", view).ok()?;
    let mut previous = old
        .filter(|m| m.plugin == plugin && m.generation == generation && m.profile == profile)
        .map(|m| m.embeds)
        .unwrap_or_default();
    let mut embeds = HashMap::new();
    let mut pages = HashMap::new();
    for surface in surfaces {
        let (native, label) = match &surface {
            Surface::Tab(tab) => {
                let shell = entity.read(cx);
                let live = shell.live(tab)?;
                if live.warm || needs_card(shell, tab, cx) {
                    return None;
                }
                (
                    live.native.clone(),
                    crate::sidebar::tab_title(&shell.store.tabs[tab]),
                )
            }
            Surface::Web(url) => {
                let embed = match previous.remove(url) {
                    Some(embed) => embed,
                    None => create(manifest, &profile, url, window, cx)?,
                };
                let native = embed.native.clone();
                embeds.insert(url.clone(), embed);
                (native, "Embedded web content".to_owned())
            }
        };
        pages.insert(surface, (native, label));
    }
    if !embeds.is_empty() {
        MOUNTS.with_borrow_mut(|mounts| {
            mounts.insert(
                id,
                Mount {
                    plugin: plugin.into(),
                    generation,
                    profile,
                    embeds,
                },
            )
        });
    }
    let pages = RefCell::new(pages);
    Some(Rc::new(move |node, _| {
        // A second render of the same node can never attach its view twice.
        let Some((page, label)) =
            Surface::from_node(node).and_then(|key| pages.borrow_mut().remove(&key))
        else {
            return div().into_any_element();
        };
        div()
            .id(SharedString::from(format!("plugin-page:{:?}", page.id())))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .size_full()
            .overflow_hidden()
            .role(Role::Group)
            .aria_label(SharedString::from(label))
            .child(crate::card::rounded_page(page, 8., 8.))
            .into_any_element()
    }))
}
