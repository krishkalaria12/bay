//! Feed refreshes never enter the account or plugin pipelines.
use super::{Host, change, http, now, read, with};
use bay_host::{HostExt, Toast};
use bay_live::feed;
use bay_live::net::{Http, Request};
use bay_live::{FolderKind, LiveItem};
use bay_runtime::prompts::dialog::PromptOptions;
use futures::future::{AbortHandle, Abortable};
use gpui::App;

pub fn prompt(host: &Host, window: &str, cx: &mut App) {
    let Some(space) = host
        .store(cx)
        .windows
        .get(window)
        .filter(|w| !w.incognito)
        .map(|w| w.space_id.clone())
    else {
        return;
    };
    let weak = host.downgrade();
    let window = window.to_owned();
    let options = PromptOptions::new("Follow an RSS or Atom feed", "Subscribe")
        .message(
            "Use a public HTTPS feed address without sign-in details. Updates stay on this device.",
        )
        .placeholder("https://example.com/feed.xml")
        .within(&window);
    host.prompt(
        options,
        cx,
        Box::new(move |value, cx| {
            let Some(host) = weak() else { return };
            if host
                .store(cx)
                .windows
                .get(&window)
                .is_none_or(|w| w.incognito || w.space_id != space)
            {
                return;
            }
            if let Some(id) = change(cx, |s| s.subscribe(&space, &value, now())).flatten() {
                host.feed_subscribed();
                refresh(&id, false, cx);
            } else {
                let toast = Toast::plain("Couldn’t subscribe")
                    .message("Use a new public HTTPS feed address. You can follow up to 16 feeds.");
                host.toast(cx, &window, toast);
            }
        }),
    );
}

pub fn pause(id: &str, paused: bool, cx: &mut App) {
    super::cancel_refresh(id);
    change(cx, |s| s.pause_feed(id, paused));
    if !paused {
        refresh(id, true, cx);
    }
}

pub fn refresh(id: &str, manual: bool, cx: &mut App) {
    let started = now();
    let Some((url, registration)) = with(|m| {
        let url = m.state.begin_feed(id, started, manual)?;
        let (abort, registration) = AbortHandle::new_pair();
        m.refreshes.insert(id.into(), abort);
        m.running.insert(id.into());
        m.dirtied();
        Some((url, registration))
    })
    .flatten() else {
        return;
    };
    let id = id.to_owned();
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let _ = Abortable::new(
            async {
                let transport = http::EngineHttp::folder(&id, "feed");
                let request = Request::get(&url).header(
                    "Accept",
                    "application/rss+xml, application/atom+xml, application/xml, text/xml",
                );
                let result = transport.send(request).await;
                let edition = cx
                    .background_executor()
                    .spawn(async move {
                        let answer = result.ok().filter(|r| r.status == 200)?;
                        feed::parse(&url, &answer.body)
                    })
                    .await;
                cx.update(|cx| {
                    with(|m| {
                        m.running.remove(&id);
                        m.refreshes.remove(&id);
                        m.state.finish_feed(&id, started, edition, now());
                        m.dirtied();
                    });
                    cx.refresh_windows();
                });
            },
            registration,
        )
        .await;
    })
    .detach();
}

pub fn save(host: &Host, window: &str, id: &str, item: &LiveItem, cx: &mut App) {
    let Some(space) = read(|s| {
        let folder = s.folders.get(id)?;
        (folder.kind == FolderKind::Feed && s.find_item(id, &item.id) == Some(item))
            .then(|| folder.space_id.clone())
    }) else {
        return;
    };
    host.edit(cx, |b| {
        if b.windows
            .get(window)
            .is_none_or(|w| w.incognito || w.space_id != space)
            || b.tabs.values().any(|t| {
                t.space_id == space
                    && t.pinned_page()
                    && t.pinned_url.as_deref().unwrap_or(&t.url) == item.url
            })
        {
            return;
        }
        let Some(tab) = b.new_tab(
            window,
            bay_state::store::NewTab {
                url: Some(item.url.clone()),
                background: true,
                ..Default::default()
            },
        ) else {
            return;
        };
        if let Some(t) = b.tabs.get_mut(&tab) {
            // Saving a link should not contact the article until the person opens it.
            t.title.clone_from(&item.title);
            t.navigation = None;
            t.unloaded = Some(true);
        }
        b.pin_rows(&[tab], true);
    });
}
