//! Optional, local-only source for the Library popover. Query on opening, never at startup.
use super::recent;
use crate::Host;
use bay_host::{FeatureOutcome, Toast};
use bay_platform::{capabilities::CURRENT, services};
use bay_runtime::library::lists::public_window;
use bay_runtime::library::screenshots::{DAY_MS, FILE, Shot, Source};
use bay_theme::design::Roles;
use bay_widgets::{MenuItem, ui::ListRow};
use gpui::{App, Global};
use std::path::Path;

#[derive(Default)]
struct Feed {
    source: Source,
    shots: Vec<Shot>,
    request: u64,
}

impl Global for Feed {}

fn clear(cx: &mut App) {
    let feed = cx.global_mut::<Feed>();
    feed.request += 1;
    for shot in std::mem::take(&mut feed.shots) {
        super::images::forget(&shot.path, cx);
    }
}

pub fn enabled(cx: &mut App) -> bool {
    if !CURRENT.mac_integration {
        return false;
    }
    if cx.try_global::<Feed>().is_none() {
        let source = bay_platform::data_dir()
            .and_then(|dir| dir.read(FILE).ok().flatten())
            .and_then(|data| serde_json::from_str(&data).ok())
            .unwrap_or_default();
        cx.set_global(Feed {
            source,
            ..Feed::default()
        });
    }
    !cx.global::<Feed>().source.folder.is_empty()
}

fn save(host: &Host, window: &str, action: &'static str, cx: &mut App) {
    let source = &cx.global::<Feed>().source;
    let saved = bay_platform::data_dir().is_some_and(|dir| {
        serde_json::to_string(source).is_ok_and(|data| dir.write(FILE, &data).is_ok())
    });
    if !saved {
        host.toast(
            cx,
            window,
            Toast::new("photo", "Couldn’t save screenshot preferences")
                .message("This change only applies until you quit."),
        );
    }
    host.finished(
        host.sharing_period(),
        FeatureOutcome::ScreenshotTray(action),
    );
    cx.refresh_windows();
}

pub fn toggle(host: &Host, window: &str, cx: &mut App) {
    if !CURRENT.mac_integration || !public_window(host.store(cx), window) {
        return;
    }
    if enabled(cx) {
        clear(cx);
        cx.global_mut::<Feed>().source = Source::default();
        save(host, window, "disabled", cx);
        return;
    }
    let parent = services::ServiceParent::capture(cx, Some(window));
    let (host, window) = (host.clone(), window.to_owned());
    bay_platform::answer(
        cx,
        |done| {
            bay_platform::files::choose_folder_titled(
                parent,
                "Show Screenshots",
                "Choose your screenshots folder. Library will show screenshots from the last 24 hours on this Mac.",
                done,
            )
        },
        move |path, cx| {
            if let Some(folder) = path
                && public_window(host.store(cx), &window)
            {
                cx.global_mut::<Feed>().source = Source::selected(folder);
                save(&host, &window, "enabled", cx);
            }
        },
    );
}

pub fn refresh(cx: &mut App) {
    if !enabled(cx) {
        return;
    }
    let now = bay_host::host(cx).store(cx).now() as i64;
    clear(cx);
    let feed = cx.global::<Feed>();
    let ticket = feed.request;
    let result = bay_platform::files::screenshots(&feed.source.folder, now - DAY_MS);
    cx.spawn(async move |cx| {
        let shots = serde_json::from_value(result.await).unwrap_or_default();
        cx.update(|cx| {
            let feed = cx.global_mut::<Feed>();
            if feed.request == ticket {
                feed.shots = shots;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

fn hide(host: &Host, window: &str, shot: &Shot, cx: &mut App) {
    if !public_window(host.store(cx), window) {
        return;
    }
    let now = host.store(cx).now() as i64;
    let feed = cx.global_mut::<Feed>();
    if Path::new(&shot.path).parent() != Some(Path::new(&feed.source.folder)) {
        return;
    }
    feed.source.hide(shot, now);
    super::images::forget(&shot.path, cx);
    save(host, window, "hidden", cx);
}

pub fn rows(host: &Host, window: &str, roles: &Roles, limit: usize, cx: &mut App) -> Vec<ListRow> {
    let Some(feed) = cx.try_global::<Feed>().filter(|f| !f.shots.is_empty()) else {
        return Vec::new();
    };
    let browser = host.store(cx);
    let downloads = browser.downloads_in(window);
    let shots = feed.source.recent(
        &feed.shots,
        browser.now() as i64,
        downloads.iter().map(|d| d.path.as_str()),
        limit,
    );
    shots
        .into_iter()
        .filter_map(|shot| {
            let name = Path::new(&shot.path).file_name()?.to_str()?;
            let id = format!("recent-shot-{}", shot.id);
            let picture = recent::thumbnail(&shot.path, roles, cx);
            let row = recent::file_row(id.clone(), name, &shot.path, picture, window, roles, cx);
            let (pages, w, path) = (host.pages(), window.to_owned(), shot.path.clone());
            let row = row.dress(move |row| {
                bay_parts::downloads::draggable(row, &pages, &w, &id, &path, |host, w, cx| {
                    if public_window(host.store(cx), w) {
                        host.finished(
                            host.sharing_period(),
                            FeatureOutcome::ScreenshotTray("dragged"),
                        );
                    }
                })
            });
            let (host, w) = (host.clone(), window.to_owned());
            Some(row.on_menu(move |_, cx| {
                let shot = shot.clone();
                crate::window_menu(
                    &host,
                    &w,
                    vec![MenuItem::action("hide", "Hide from Recent Screenshots")],
                    cx,
                    move |host, window, choice, cx| {
                        if choice == Some("hide") {
                            hide(host, window, &shot, cx);
                        }
                    },
                );
            }))
        })
        .collect()
}
