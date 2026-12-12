//! Settings › Live Folders (components/settings/panes/LiveFolders.tsx): the live folders with their status, Refresh
//! and Delete, and the services they read from with who each is connected as, Connect… (its sheet: a token, a site,
//! GitHub's device flow, Google's sign-in) and Disconnect. The state is crate::live's.

use bay_live::LiveAccount;
use bay_live::gitlab::GITLAB_SITE;
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::sync::Arc;

use super::kit::{self, push_button, rich_row};
use crate::live;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, section_header};

/// What each service's row says when it isn't connected (DESCRIPTIONS).
fn description(id: &str) -> &'static str {
    match id {
        "github" => {
            "Your open pull requests and the ones waiting for your review, with checks and conflicts."
        }
        "gitlab" => {
            "Your open merge requests and the ones waiting for your review, on GitLab.com or your own site, with pipelines."
        }
        "bitbucket" => "Your open pull requests on Bitbucket Cloud, with build status.",
        "notion" => "Pages recently edited in your workspace.",
        "confluence" => "Pages you created, edited or watch.",
        _ => "Documents recently changed in your Drive.",
    }
}

/// Who an account is (connectedAs).
fn connected_as(id: &str, account: &LiveAccount) -> String {
    match account.name.as_deref() {
        Some(name) if !name.is_empty() && name != account.login => {
            if id == "github" || id == "gdrive" {
                format!("{name} ({})", account.login)
            } else {
                name.to_owned()
            }
        }
        _ => account.login.clone(),
    }
}

/// A service's Connect sheet (ConnectSheet): its fields, and whether a check is running.
pub struct LiveSheet {
    pub source: String,
    pub fields: Vec<Entity<TextInput>>,
    pub busy: bool,
    pub error: Option<String>,
    request: Arc<()>,
}

/// Each field: its label, placeholder, and the value it starts with.
fn field_specs(source: &str) -> Vec<(&'static str, &'static str, String)> {
    let config = live::read(|s| s.config.clone());
    match source {
        "github" => vec![
            ("Personal access token", "ghp_…", String::new()),
            ("OAuth app client ID", "Iv1.…", config.github_client_id),
        ],
        "gitlab" => vec![
            (
                "Site",
                GITLAB_SITE,
                if config.gitlab_site.is_empty() {
                    GITLAB_SITE.to_owned()
                } else {
                    config.gitlab_site
                },
            ),
            ("Personal access token", "glpat-…", String::new()),
        ],
        "bitbucket" => vec![
            (
                "Email or username",
                "you@example.com",
                config.bitbucket_user,
            ),
            ("API token", "", String::new()),
        ],
        "notion" => vec![("Internal integration secret", "ntn_…", String::new())],
        "confluence" => vec![
            (
                "Site",
                "https://your-team.atlassian.net",
                config.confluence_site,
            ),
            ("Email", "you@example.com", config.confluence_email),
            ("API token", "", String::new()),
        ],
        _ => vec![
            (
                "Client ID",
                "…apps.googleusercontent.com",
                config.google_client_id,
            ),
            ("Client secret", "", String::new()),
        ],
    }
}

fn help(source: &str) -> &'static str {
    match source {
        "github" => {
            "Paste a personal access token (classic: \"repo\" and \"read:org\" scopes; fine-grained: read access to pull requests, checks and metadata)."
        }
        "gitlab" => {
            "Create a personal access token with the read_api scope (your avatar › Edit profile › Access tokens). For a self-managed GitLab, enter its address instead of GitLab.com."
        }
        "bitbucket" => {
            "Create an API token (bitbucket.org › Personal settings › API tokens, with read access to pull requests and repositories), then enter your Atlassian account email with it. Bitbucket can't search review requests across repositories, so the folder lists your own pull requests."
        }
        "notion" => {
            "Create an internal integration at notion.so/my-integrations (read content; read user information for editor names), copy its secret, and share the pages or teamspaces you want with it (••• › Connections)."
        }
        "confluence" => {
            "Create an API token at id.atlassian.com › Security › API tokens, then enter your Confluence Cloud site and account email."
        }
        _ => {
            "In Google Cloud Console, enable the Drive API and create an OAuth client of type \"Desktop app\" (add yourself as a test user). Bay opens Google's consent page in a tab and reads the result from its redirect; it asks only to see your files' names and dates."
        }
    }
}

/// Opens a service's Connect sheet.
pub fn open_sheet(
    view: &mut SettingsWindow,
    source: &str,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) {
    if let Some(sheet) = view.pane_state.live_sheet.take() {
        live::accounts::cancel_flow(view.host.shell(), &sheet.source, cx);
    }
    let fields: Vec<Entity<TextInput>> = field_specs(source)
        .into_iter()
        .map(|(label, placeholder, value)| {
            let field = kit::text_field(placeholder, &value, cx);
            let secret = label.to_ascii_lowercase().contains("token")
                || label.to_ascii_lowercase().contains("secret");
            field.update(cx, |field, cx| field.set_masked(secret, cx));
            field
        })
        .collect();
    view.pane_state.live_sheet = Some(LiveSheet {
        source: source.to_owned(),
        fields,
        busy: false,
        error: None,
        request: Arc::new(()),
    });
    cx.notify();
}

fn close_sheet(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    // The sheet closing while a sign-in waits ends the sign-in, and its tab goes with it.
    if let Some(sheet) = view.pane_state.live_sheet.take() {
        live::accounts::cancel_flow(view.host.shell(), &sheet.source, cx);
    }
    cx.notify();
}

/// What a check that finished does to the sheet: closed when it connected, its error shown when not.
fn finished(this: gpui::WeakEntity<SettingsWindow>, request: Arc<()>) -> live::accounts::Done {
    Box::new(move |result, cx| {
        let _ = this.update(cx, |view, cx| {
            if !view
                .pane_state
                .live_sheet
                .as_ref()
                .is_some_and(|sheet| Arc::ptr_eq(&sheet.request, &request))
            {
                return;
            }
            match result {
                Ok(()) => view.pane_state.live_sheet = None,
                Err(error) => {
                    if let Some(sheet) = view.pane_state.live_sheet.as_mut() {
                        sheet.busy = false;
                        sheet.error = (!live::accounts::is_cancelled(&error)).then_some(error);
                    }
                }
            }
            cx.notify();
        });
    })
}

fn values(view: &SettingsWindow, cx: &Context<SettingsWindow>) -> Vec<String> {
    view.pane_state
        .live_sheet
        .as_ref()
        .map(|s| {
            s.fields
                .iter()
                .map(|f| f.read(cx).text().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn begin(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> Option<Arc<()>> {
    let sheet = view.pane_state.live_sheet.as_mut()?;
    sheet.busy = true;
    sheet.error = None;
    sheet.request = Arc::new(());
    let request = sheet.request.clone();
    cx.notify();
    Some(request)
}

/// Connect: the fields checked with the service.
pub(super) fn connect(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(source) = view
        .pane_state
        .live_sheet
        .as_ref()
        .map(|s| s.source.clone())
    else {
        return;
    };
    let mut fields = values(view, cx);
    if source == "github" {
        fields.truncate(1);
    }
    let Some(request) = begin(view, cx) else {
        return;
    };
    let done = finished(cx.entity().downgrade(), request);
    live::accounts::connect(&source, fields, cx, done);
}

/// Sign In with GitHub… (the device flow) or Sign In with Google….
fn sign_in(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    let Some(source) = view
        .pane_state
        .live_sheet
        .as_ref()
        .map(|s| s.source.clone())
    else {
        return;
    };
    let fields = values(view, cx);
    let Some(request) = begin(view, cx) else {
        return;
    };
    let done = finished(cx.entity().downgrade(), request);
    let host = view.host.clone();
    if source == "github" {
        live::accounts::start_device_flow(
            host.shell(),
            fields.get(1).map_or("", String::as_str),
            cx,
            done,
        );
    } else {
        let f = |i: usize| fields.get(i).map_or("", String::as_str).to_owned();
        live::accounts::sign_in_with_google(host.shell(), &f(0), &f(1), cx, done);
    }
}

fn connect_help(theme: &Theme, text: &str) -> AnyElement {
    div()
        .mb(px(10.))
        .text_size(px(12.))
        .line_height(px(17.))
        .text_color(bay_widgets::color(&theme.text_secondary))
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

fn connect_field(theme: &Theme, label: &str, field: &Entity<TextInput>) -> AnyElement {
    div()
        .mb(px(10.))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(12.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(bay_widgets::color(&theme.text_primary))
                .child(SharedString::from(label.to_owned())),
        )
        .child(crate::settings::controls::field_box(theme, field, None))
        .into_any_element()
}

/// The Connect sheet over Settings, when one is open.
pub(super) fn connect_sheet(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let sheet = view.pane_state.live_sheet.as_ref()?;
    let source = sheet.source.clone();
    let info = bay_live::sources::source_info(&source);
    let filled: Vec<bool> = sheet
        .fields
        .iter()
        .map(|f| !f.read(cx).text().trim().is_empty())
        .collect();
    let (busy, error) = (sheet.busy, sheet.error.clone());
    let fields = sheet.fields.clone();
    let specs = field_specs(&source);
    let icon = super::site_icon_size(&view.host, &info.site, 22., theme, cx);
    let mut body = vec![
        div()
            .mb(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon)
            .child(kit::sheet_title(format!("Connect {}", info.name)))
            .into_any_element(),
    ];
    let flow = live::with(|m| m.flow.clone())
        .flatten()
        .filter(|f| f.source == source);
    let actions = |children: Vec<AnyElement>| {
        div()
            .mt(px(6.))
            .flex()
            .justify_end()
            .gap(px(8.))
            .children(children)
            .into_any_element()
    };
    let cancel = || {
        crate::settings::controls::push_button("live-sheet-cancel", "Cancel", false, theme)
            .on_click(cx.listener(|this, _, _, cx| close_sheet(this, cx)))
            .into_any_element()
    };
    match (
        source.as_str(),
        flow.as_ref().and_then(|f| f.user_code.clone()),
    ) {
        ("github", Some(code)) => {
            let uri = flow.and_then(|f| f.verification_uri).unwrap_or_default();
            let host = view.host.clone();
            body.push(connect_help(
                theme,
                "Enter this code on GitHub (it's on your clipboard), then approve Bay. This sheet closes when you're signed in.",
            ));
            body.push(
                div()
                    .my(px(8.))
                    .flex()
                    .justify_center()
                    .text_size(px(26.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .font_family(crate::tokens::mono_font())
                    .text_color(gpui::rgb(if theme.dark { 0xffffff } else { 0x000000 }))
                    .child(SharedString::from(code))
                    .into_any_element(),
            );
            body.push(actions(vec![
                crate::settings::controls::push_button("live-sheet-cancel", "Cancel", false, theme)
                    .on_click(cx.listener(|view, _, _, cx| {
                        live::accounts::cancel_flow(view.host.shell(), "github", cx);
                        if let Some(sheet) = view.pane_state.live_sheet.as_mut() {
                            sheet.busy = false;
                            sheet.error = None;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                push_button(
                    "live-open-github",
                    "Open GitHub",
                    true,
                    false,
                    theme,
                    move |_, cx| {
                        let window = host.store(cx).resolve_window_id(None);
                        if let Some(window) = window {
                            live::open_url(host.shell(), &window, &uri, cx);
                        }
                    },
                ),
            ]));
        }
        _ => {
            body.push(connect_help(theme, help(&source)));
            // GitHub's token is the first field; its device flow's client ID comes after a divider.
            let token_fields = if source == "github" { 1 } else { fields.len() };
            for (i, field) in fields.iter().enumerate().take(token_fields) {
                body.push(connect_field(theme, specs[i].0, field));
            }
            let (primary, ready) = if source == "gdrive" {
                (
                    if busy {
                        "Waiting for Google…"
                    } else {
                        "Sign In with Google…"
                    },
                    filled.iter().all(|f| *f),
                )
            } else {
                (
                    if busy { "Checking…" } else { "Connect" },
                    filled.iter().take(token_fields).all(|f| *f),
                )
            };
            let this = cx.entity().downgrade();
            let google = source == "gdrive";
            body.push(actions(vec![
                cancel(),
                push_button(
                    "live-sheet-connect",
                    primary,
                    true,
                    !ready || busy,
                    theme,
                    move |_, cx| {
                        let _ = this.update(cx, |view, cx| {
                            if google {
                                sign_in(view, cx)
                            } else {
                                connect(view, cx)
                            }
                        });
                    },
                ),
            ]));
            if source == "github" {
                body.push(
                    div()
                        .my(px(14.))
                        .h(px(1.))
                        .bg(bay_widgets::color(&theme.divider))
                        .into_any_element(),
                );
                body.push(connect_help(
                    theme,
                    "Or sign in with your own GitHub OAuth app (Settings › Developer settings › OAuth Apps, with Device Flow enabled).",
                ));
                body.push(connect_field(theme, specs[1].0, &fields[1]));
                let this = cx.entity().downgrade();
                body.push(actions(vec![push_button(
                    "live-sheet-device",
                    "Sign In with GitHub…",
                    false,
                    !filled[1] || busy,
                    theme,
                    move |_, cx| {
                        let _ = this.update(cx, sign_in);
                    },
                )]));
            }
        }
    }
    if let Some(error) = error {
        body.push(
            div()
                .mt(px(10.))
                .text_size(px(12.))
                .text_color(bay_widgets::color("#E5534B"))
                .child(SharedString::from(error))
                .into_any_element(),
        );
    }
    Some(kit::sheet(
        "live-connect-sheet",
        460.,
        theme,
        body,
        close_sheet,
        cx,
    ))
}

fn source_row(
    view: &SettingsWindow,
    id: &str,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let info = bay_live::sources::source_info(id);
    let account = live::read(|s| s.accounts.get(id).cloned());
    let text = account.as_ref().map_or_else(
        || description(id).to_owned(),
        |a| format!("Connected as {}", connected_as(id, a)),
    );
    let source = id.to_owned();
    let control = if account.is_some() {
        push_button(
            SharedString::from(format!("live-disconnect-{id}")),
            "Disconnect",
            false,
            false,
            theme,
            move |_, cx| live::accounts::disconnect(&source, cx),
        )
    } else {
        let this = cx.entity().downgrade();
        push_button(
            SharedString::from(format!("live-connect-{id}")),
            "Connect…",
            false,
            false,
            theme,
            move |window, cx| {
                let _ = this.update(cx, |view, cx| open_sheet(view, &source, window, cx));
            },
        )
    };
    let icon = super::site_icon_size(&view.host, &info.site, 18., theme, cx);
    icon_row(theme, icon, &info.name, Some(&text), Some(control))
}

/// Settings › Live Folders (LiveFoldersPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    theme: &Theme,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let folders = live::read(|s| {
        s.folder_order
            .iter()
            .filter_map(|id| s.folders.get(id))
            .map(|f| {
                (
                    f.clone(),
                    bay_live::refresh::status_text(s, &f.id, live::now()),
                )
            })
            .collect::<Vec<_>>()
    });
    let mut out = vec![section_header(
        theme,
        "Live folders",
        Some(
            "Right-click empty space in the sidebar and choose New Live Folder to add one. Live folders refresh every few minutes; items open as tabs that stay in the folder.",
        ),
    )];
    if !folders.is_empty() {
        let host = view.host.clone();
        let rows = folders
            .iter()
            .map(|(f, status)| {
                let space = host
                    .store(cx)
                    .spaces
                    .get(&f.space_id)
                    .map_or_else(|| "Space".to_owned(), |s| s.name.clone());
                let sources: Vec<String> = f
                    .sources
                    .iter()
                    .map(|s| bay_live::sources::source_info(s).name.into_owned())
                    .collect();
                let text = format!("{space} · {} · {status}", sources.join(", "));
                let (refresh_id, delete_id, delete_host) =
                    (f.id.clone(), f.id.clone(), host.clone());
                rich_row(
                    theme,
                    SharedString::from(f.name.clone()),
                    Some(kit::description(theme, text, None)),
                    vec![
                        div()
                            .flex()
                            .gap(px(6.))
                            .children([
                                push_button(
                                    SharedString::from(format!("live-refresh-{}", f.id)),
                                    "Refresh",
                                    false,
                                    false,
                                    theme,
                                    move |_, cx| live::refresh_folder(&refresh_id, cx),
                                ),
                                kit::destructive_button(
                                    SharedString::from(format!("live-delete-{}", f.id)),
                                    "Delete",
                                    theme,
                                    move |_, cx| {
                                        live::delete_folder(delete_host.shell(), &delete_id, cx)
                                    },
                                ),
                            ])
                            .into_any_element(),
                    ],
                )
            })
            .collect();
        out.push(group(theme, rows));
    }
    out.push(section_header(theme, "Pull Requests", None));
    let prs = ["github", "gitlab", "bitbucket"].map(|id| source_row(view, id, theme, cx));
    out.push(group(theme, prs.into()));
    out.push(section_header(theme, "Documents", None));
    let docs = ["notion", "confluence", "gdrive"].map(|id| source_row(view, id, theme, cx));
    out.push(group(theme, docs.into()));
    if live::with(|m| m.endpoints.mock.is_some()) == Some(true) {
        out.push(
            div()
                .id("live-mock-note")
                .mt(px(10.))
                .text_size(px(11.))
                .text_color(gpui::rgb(0xD29922))
                .child("Development build: services are served by BAY_LIVE_MOCK.")
                .into_any_element(),
        );
    }
    out
}
