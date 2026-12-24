//! A pinned or favorite Gmail or GitHub tab's card on hover (components/previews/SitePreview.tsx): its unread mail or
//! its pull requests, asked of the site from inside the tab. The last answer per tab shows at once on the next hover
//! while a fresh one comes; one older than a minute is asked again.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use bay_runtime::site_previews::{
    self as sites, Place, PreviewCache, PreviewData, PreviewSite, Pull, Review, SitePreview,
};
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::app::update_store;
use crate::window::BrowserWindow;

const FRESH: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(8);
const ROWS: usize = 5;

thread_local! {
    static PREVIEWS: RefCell<PreviewCache> = RefCell::default();
}

/// Closed tabs' answers and pending requests go.
pub fn forget_closed(b: &bay_state::Browser) {
    PREVIEWS.with_borrow_mut(|cache| cache.retain(|id| b.tabs.contains_key(id)));
}

/// A test's answer for the tab's current document, as if its site had answered.
#[cfg(feature = "harness")]
pub fn prime(tab_id: &str, document: sites::PreviewDocument, site: PreviewSite, answer: &str) {
    let preview = sites::interpret(site, Some(answer));
    PREVIEWS.with_borrow_mut(|cache| cache.prime(tab_id, document, preview, Instant::now()));
}

/// The preview a tab shows on hover, if any: a pinned or favorite tab on a known site, with its preview turned on.
pub fn site_of(
    view: &BrowserWindow,
    tab_id: &str,
    cx: &Context<BrowserWindow>,
) -> Option<PreviewSite> {
    let b = &view.shell.read(cx).store;
    let site = sites::preview_site_of(b.tabs.get(tab_id)?)?;
    let key = match site {
        PreviewSite::Gmail => "previewGmail",
        PreviewSite::Github => "previewGithub",
    };
    (b.settings.value(key).and_then(|v| v.as_bool()) != Some(false)).then_some(site)
}

/// What the card shows now (None: loading), asking the site when there's no fresh answer.
fn state(
    view: &BrowserWindow,
    tab_id: &str,
    site: PreviewSite,
    cx: &mut Context<BrowserWindow>,
) -> Option<SitePreview> {
    let shell = view.shell.read(cx);
    if shell.is_asleep(tab_id) {
        return Some(SitePreview::Unloaded);
    }
    let Some(document) = shell.live(tab_id).map(|live| live.document_stamp()) else {
        return Some(SitePreview::Unloaded);
    };
    let url = shell
        .store
        .tabs
        .get(tab_id)
        .map(|t| t.url.clone())
        .unwrap_or_default();
    let early = match sites::tab_place(site, &url) {
        Place::SignIn => Some(SitePreview::SignedOut),
        Place::Elsewhere => Some(SitePreview::Unloaded),
        Place::Site => None,
    };
    if let Some(answer) = early {
        return Some(answer);
    }
    let cached = PREVIEWS.with_borrow(|cache| cache.get(tab_id, document).cloned());
    if cached.as_ref().is_some_and(|(at, _)| at.elapsed() < FRESH) {
        return cached.map(|(_, preview)| preview);
    }
    let shown = cached.map(|(_, preview)| preview);
    if !PREVIEWS.with_borrow_mut(|cache| cache.begin(tab_id, document)) {
        return shown;
    }
    let script = sites::fetch_script(site, &sites::urls_for(site, &url));
    let (tx, rx) = futures::channel::oneshot::channel::<Option<String>>();
    shell.evaluate_in(tab_id, &script, move |answer| {
        let _ = tx.send(answer);
    });
    let tab = tab_id.to_owned();
    let shell = view.shell.clone();
    cx.spawn(async move |this, cx| {
        let timer = Box::pin(cx.background_executor().timer(ANSWER));
        // A page that never answers (its policy stopped the request) shows as one that didn't, not as loading forever.
        let answer = match futures::future::select(rx, timer).await {
            futures::future::Either::Left((answer, _)) => answer.ok().flatten(),
            futures::future::Either::Right(_) => None,
        };
        let preview = sites::interpret(site, answer.as_deref());
        let published = shell.update(cx, |shell, _| {
            let current = shell
                .live(&tab)
                .map(|live| live.document_stamp())
                .filter(|_| {
                    shell.store.tabs.get(&tab).is_some_and(|tab| {
                        sites::preview_site_of(tab) == Some(site)
                            && sites::tab_place(site, &tab.url) == Place::Site
                    })
                });
            PREVIEWS.with_borrow_mut(|cache| {
                cache.finish(&tab, document, current, preview, Instant::now())
            })
        });
        if published {
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
    shown
}

/// The card's body and its width.
pub fn card(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    site: PreviewSite,
    cx: &mut Context<BrowserWindow>,
) -> (AnyElement, f32) {
    let state = state(view, tab_id, site, cx);
    let now = view.shell.read(cx).store.now();
    let ready = match &state {
        Some(SitePreview::Ready(data)) => Some(data.clone()),
        _ => None,
    };
    let account = view
        .shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map_or(0, |t| sites::gmail_account(&t.url));
    let open = |url: String| {
        let (shell, window, tab) = (view.shell.clone(), view.id.clone(), tab_id.to_owned());
        cx.listener(
            move |this: &mut BrowserWindow, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.dismiss_hover(cx);
                let (tab, url, window) = (tab.clone(), url.clone(), window.clone());
                update_store(&shell, cx, move |b| {
                    b.activate(&tab, Some(&window));
                    if !url.is_empty() {
                        b.navigate(&tab, &url, true);
                    }
                });
            },
        )
    };
    let (title, detail, width) = match (site, &ready) {
        (PreviewSite::Gmail, Some(PreviewData::Gmail(d))) => (
            "Inbox",
            (d.unread > 0).then(|| format!("{} unread", d.unread)),
            300.,
        ),
        (PreviewSite::Gmail, _) => ("Inbox", None, 300.),
        (PreviewSite::Github, Some(PreviewData::Github(d))) => (
            "Pull requests",
            Some(format!("{} open", d.authored.len())),
            320.,
        ),
        (PreviewSite::Github, _) => ("Pull requests", None, 320.),
    };
    let compose = (site == PreviewSite::Gmail).then(|| {
        div()
            .id("preview-compose")
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .hover(|d| d.bg(color(&theme.row_hover)))
            .tooltip(bay_widgets::tooltip("Compose"))
            .on_mouse_down(
                MouseButton::Left,
                open(format!(
                    "https://mail.google.com/mail/u/{account}/#inbox?compose=new"
                )),
            )
            .child(
                Icon::new("square.and.pencil")
                    .size(12.)
                    .color(color(&theme.icon)),
            )
    });
    let header = div()
        .mt(px(-2.))
        .mb(px(6.))
        .min_h(px(24.))
        .flex()
        .items_center()
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_primary))
                .child(title),
        )
        .when_some(detail, |d, detail| {
            d.child(
                div()
                    .ml(px(6.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(detail)),
            )
        })
        .child(div().flex_1())
        .children(compose);
    let name = site.name();
    let what = match site {
        PreviewSite::Gmail => "your unread mail",
        PreviewSite::Github => "your pull requests",
    };
    let note = |text: String, action: bool| {
        div()
            .py(px(4.))
            .flex()
            .flex_wrap()
            .text_size(px(12.5))
            .line_height(px(17.))
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(text))
            .when(action, |d| {
                d.child(
                    div()
                        .id("preview-open")
                        .ml(px(4.))
                        .text_color(color(&theme.accent))
                        .hover(|d| d.underline())
                        .on_mouse_down(MouseButton::Left, open(String::new()))
                        .child(SharedString::from(format!("Open {name}"))),
                )
            })
            .into_any_element()
    };
    let item =
        |key: SharedString, title: String, detail: String, trailing: AnyElement, url: String| {
            div()
                .id(key)
                .py(px(5.))
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(8.))
                .hover(|d| d.bg(color(&theme.row_hover)))
                .on_mouse_down(MouseButton::Left, open(url))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(color(&theme.text_primary))
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(color(&theme.text_secondary))
                                .child(SharedString::from(detail)),
                        ),
                )
                .child(trailing)
                .into_any_element()
        };
    let small_text = |text: String| {
        div()
            .flex_none()
            .text_size(px(11.))
            .text_color(color(&theme.text_tertiary))
            .child(SharedString::from(text))
            .into_any_element()
    };
    let pull_row = |p: &Pull, i: usize| {
        let trailing = match p.review {
            Some(review) => {
                let (label, icon, tint) = match review {
                    Review::Approved => ("Approved", "checkmark.circle.fill", "#2DA44E"),
                    Review::Changes => (
                        "Changes requested",
                        "exclamationmark.circle.fill",
                        "#CF222E",
                    ),
                    Review::Required => (
                        "Review required",
                        "circle.dashed",
                        theme.text_tertiary.as_str(),
                    ),
                };
                div()
                    .id(SharedString::from(format!("review-{i}-{}", p.number)))
                    .tooltip(bay_widgets::tooltip(label))
                    .child(Icon::new(icon).size(12.).color(color(tint)))
                    .into_any_element()
            }
            None => div().into_any_element(),
        };
        item(
            SharedString::from(format!("pull-{i}-{}", p.url)),
            p.title.clone(),
            format!("{} #{}", p.repo, p.number),
            trailing,
            p.url.clone(),
        )
    };
    let body: AnyElement = match state {
        None => note("Loading…".into(), false),
        Some(SitePreview::SignedOut) => note(
            format!("Sign in to {name} in this tab to see {what} here."),
            true,
        ),
        Some(SitePreview::Unloaded) => note(format!("Open {name} once to see {what} here."), true),
        Some(SitePreview::Unreadable) => note(
            format!("{name} didn't answer. Open it to see {what}."),
            true,
        ),
        Some(SitePreview::Ready(PreviewData::Gmail(d))) if d.mails.is_empty() => {
            note("No unread mail".into(), false)
        }
        Some(SitePreview::Ready(PreviewData::Gmail(d))) => div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(d.mails.iter().take(ROWS).enumerate().map(|(i, m)| {
                item(
                    SharedString::from(format!("mail-{i}")),
                    if m.from.is_empty() {
                        "(no sender)".into()
                    } else {
                        m.from.clone()
                    },
                    if m.subject.is_empty() {
                        "(no subject)".into()
                    } else {
                        m.subject.clone()
                    },
                    small_text(if m.at > 0. {
                        sites::ago(m.at, now)
                    } else {
                        String::new()
                    }),
                    m.url.clone(),
                )
            }))
            .into_any_element(),
        Some(SitePreview::Ready(PreviewData::Github(d)))
            if d.authored.is_empty() && d.requested.is_empty() =>
        {
            note("No open pull requests".into(), false)
        }
        Some(SitePreview::Ready(PreviewData::Github(d))) => div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .children(
                d.authored
                    .iter()
                    .take(ROWS)
                    .enumerate()
                    .map(|(i, p)| pull_row(p, i)),
            )
            .when(!d.requested.is_empty(), |c| {
                c.child(
                    div()
                        .mt(px(8.))
                        .mb(px(2.))
                        .ml(px(4.))
                        .text_size(px(11.5))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_secondary))
                        .child("Review requested"),
                )
            })
            .children(
                d.requested
                    .iter()
                    .take(ROWS)
                    .enumerate()
                    .map(|(i, p)| pull_row(p, i + ROWS)),
            )
            .into_any_element(),
    };
    (
        div()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element(),
        width,
    )
}
