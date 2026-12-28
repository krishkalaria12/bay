//! Browser window and engine adapters for desktop plugins.
use crate::{app::Shell, host::ShellHost, platform::shell::PageView};
use bay_plugins_ui::{PluginHost, decide_link};
use bay_runtime::{
    little_bay,
    plugin_browser::{self, Mutation},
    plugin_host as host,
};
use bay_state::store::BATCH_LOADS;
use gpui::{App, Context, Entity};
use serde_json::{Value, json};

pub fn start(shell: &Entity<Shell>, refresh: fn(&str, &mut App), cx: &mut App) {
    bay_plugins_ui::start(
        std::rc::Rc::new(ShellHost(shell.clone())),
        crate::kill_switches::off("plugins"),
        crate::kill_switches::off(bay_runtime::mods::SWITCH),
        refresh,
        cx,
    );
}
impl PluginHost for ShellHost {
    fn window_handle(&self, id: &str, cx: &App) -> Option<gpui::AnyWindowHandle> {
        self.0.read(cx).window_handle(id)
    }
    fn page<'a>(&self, tab: &str, cx: &'a App) -> Option<(&'a PageView, (u64, u64))> {
        let live = self.0.read(cx).live(tab)?;
        (!live.warm).then(|| (live.page(), live.document_stamp()))
    }
    fn tab_surface(&self, tab: &str, cx: &App) -> Option<(gpui::NativeView, String)> {
        let shell = self.0.read(cx);
        let live = shell.live(tab)?;
        if live.warm || needs_card(shell, tab, cx) {
            return None;
        }
        Some((
            live.native.clone(),
            crate::sidebar::tab_title(&shell.store.tabs[tab]),
        ))
    }
    fn embed(
        &self,
        token: u64,
        profile: &str,
        document: &str,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<(PageView, gpui::NativeView)> {
        let page = PageView::new(
            token,
            false,
            profile,
            Some(document),
            None,
            &format!("plugin-embed-{token}"),
            false,
        )?;
        crate::platform::prepare_embedded_page(&page);
        let native = crate::platform::attach_page(&page, window, cx).ok()?;
        native.set_background(gpui::white(), cx);
        page.set_visible(true);
        Some((page, native))
    }
    fn mutate(&self, args: Value, cx: &mut App) -> Result<Value, String> {
        self.0.update(cx, |shell, cx| {
            let id = match plugin_browser::mutate(&mut shell.store, args)? {
                Mutation::Applied(id) => id,
                Mutation::Close(id) => {
                    shell.close_tab(&id, cx);
                    id
                }
            };
            shell.changed(cx);
            Ok(json!({"id":id}))
        })
    }
    fn count(&self, event: &'static str) {
        crate::diagnostics::hit(event);
    }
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
            .is_some_and(|p| p.prompts.showing(tab).is_some())
        || shares.request_of(tab).is_some()
        || shares.tab_shares.contains_key(tab)
        || shares.tab_shares.values().any(|s| s.captured_tab_id == tab)
}

/// Opens links from another app, each where a plugin decides, else where the rules say (openExternalUrls).
pub fn open_links(urls: Vec<String>, source_app: Option<String>, cx: &mut Context<Shell>) {
    cx.spawn(async move |shell, cx| {
        // A few open as each is decided; more wait for every answer, so that they open as one batch.
        let batch = if urls.len() > BATCH_LOADS {
            urls.len()
        } else {
            1
        };
        for urls in urls.chunks(batch) {
            let mut decisions = Vec::new();
            for url in urls {
                let Ok(question) = shell.read_with(cx, |shell, _| {
                    host::link_question(&shell.store, url, source_app.as_deref())
                }) else {
                    return;
                };
                decisions.push((url.clone(), decide_link(question, cx).await));
            }
            let _ = shell.update(cx, |shell, cx| {
                let links = decisions
                    .into_iter()
                    .map(|(url, d)| (url, d.and_then(|d| host::link_destination(&shell.store, d))))
                    .collect();
                little_bay::open_links(&mut shell.store, links, source_app.as_deref());
                shell.changed(cx);
            });
        }
    })
    .detach();
}
