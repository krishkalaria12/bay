//! A pinned or favorite Gmail or GitHub tab's card on hover (components/previews/SitePreview.tsx): its unread mail or
//! its pull requests, asked of the site from inside the tab. The last answer per tab shows at once on the next hover
//! while a fresh one comes; one older than a minute is asked again.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use bay_runtime::site_previews::{
    self as sites, Place, PreviewCache, PreviewData, PreviewSite, Pull, Review, SitePreview,
};
use bay_theme::Theme;
use bay_theme::design::{Ground, TextRole, space};
use bay_widgets::Icon;
use bay_widgets::ui::{Button, ButtonSize, IconButton, IconButtonSize, ListRow, ink, text};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};

use crate::app::update_store;
use crate::window::BrowserWindow;

const FRESH: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(8);
const ROWS: usize = 5;
/// The cards' widths.
const GMAIL_WIDTH: f32 = 300.;
const GITHUB_WIDTH: f32 = 320.;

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
    let r = &theme.roles(Ground::Panel);
    let open = |url: String| {
        let (shell, window, tab) = (view.shell.clone(), view.id.clone(), tab_id.to_owned());
        cx.listener(
            move |this: &mut BrowserWindow, _: &gpui::ClickEvent, _, cx| {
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
            GMAIL_WIDTH,
        ),
        (PreviewSite::Gmail, _) => ("Inbox", None, GMAIL_WIDTH),
        (PreviewSite::Github, Some(PreviewData::Github(d))) => (
            "Pull requests",
            Some(format!("{} open", d.authored.len())),
            GITHUB_WIDTH,
        ),
        (PreviewSite::Github, _) => ("Pull requests", None, GITHUB_WIDTH),
    };
    let compose = (site == PreviewSite::Gmail).then(|| {
        IconButton::new("preview-compose", "square.and.pencil", "Compose", r)
            .size(IconButtonSize::Small)
            .on_click(open(format!(
                "https://mail.google.com/mail/u/{account}/#inbox?compose=new"
            )))
    });
    let header = div()
        .mb(px(space::LABEL))
        .min_h(px(IconButtonSize::Small.side()))
        .flex()
        .items_center()
        .gap(px(space::LABEL))
        .child(text(TextRole::Section, r.text, title))
        .children(detail.map(|detail| text(TextRole::Support, r.text_second, detail)))
        .child(div().flex_1())
        .children(compose);
    let name = site.name();
    let what = match site {
        PreviewSite::Gmail => "your unread mail",
        PreviewSite::Github => "your pull requests",
    };
    let note = |words: String, action: bool| {
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::SMALL))
            .child(text(TextRole::Support, r.text_second, words))
            .when(action, |d| {
                d.child(
                    Button::new("preview-open", format!("Open {name}"), r)
                        .size(ButtonSize::Small)
                        .on_click(open(String::new())),
                )
            })
            .into_any_element()
    };
    let item = |key: SharedString, title: String, detail: String, trailing, url: String| {
        let row = ListRow::new(key, title, r)
            .under(detail)
            .on_click(open(url));
        match trailing {
            Some(trailing) => row.control(trailing).keep_controls(true),
            None => row,
        }
        .into_any_element()
    };
    // The rows' fill stands out of the text by their own padding.
    let list = || div().mx(px(-space::SMALL)).flex().flex_col();
    let pull_row = |p: &Pull, i: usize| {
        let trailing = p.review.map(|review| {
            let live = crate::live::block::live_colors(r.dark);
            let (label, icon, tint) = match review {
                Review::Approved => ("Approved", "checkmark.circle.fill", live.success),
                Review::Changes => (
                    "Changes requested",
                    "exclamationmark.circle.fill",
                    live.failure,
                ),
                Review::Required => ("Review required", "circle.dashed", ink(r.text_faint)),
            };
            div()
                .id(SharedString::from(format!("review-{i}-{}", p.number)))
                .role(gpui::Role::Image)
                .aria_label(label)
                .tooltip(bay_widgets::tooltip(label))
                .child(Icon::new(icon).size(TextRole::Support.size()).color(tint))
                .into_any_element()
        });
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
            format!("{name} didn’t answer. Open it to see {what}."),
            true,
        ),
        Some(SitePreview::Ready(PreviewData::Gmail(d))) if d.mails.is_empty() => {
            note("No unread mail".into(), false)
        }
        Some(SitePreview::Ready(PreviewData::Gmail(d))) => list()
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
                    (m.at > 0.).then(|| {
                        text(
                            TextRole::Support,
                            r.text_faint,
                            bay_live::preview::ago(m.at as i64, now as i64),
                        )
                        .into_any_element()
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
        Some(SitePreview::Ready(PreviewData::Github(d))) => list()
            .children(
                d.authored
                    .iter()
                    .take(ROWS)
                    .enumerate()
                    .map(|(i, p)| pull_row(p, i)),
            )
            .when(!d.requested.is_empty(), |c| {
                c.child(
                    text(TextRole::Section, r.text_second, "Review requested")
                        .mt(px(space::SMALL))
                        .mb(px(space::TIGHT))
                        .ml(px(space::SMALL)),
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
