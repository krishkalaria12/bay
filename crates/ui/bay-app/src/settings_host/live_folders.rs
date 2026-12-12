//! Settings › Live Folders (components/settings/panes/LiveFolders.tsx): the live folders with their status, Refresh
//! and Delete, and the services they read from with who each is connected as, Connect… (its sheet: a token, a site,
//! GitHub's device flow, Google's sign-in) and Disconnect. The state is crate::live's.

use bay_runtime::settings_panes::live_folders as live_text;
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::sync::Arc;

use crate::live;
use crate::settings::SettingsWindow;
use crate::settings::controls::{group, icon_row, section_header};
use crate::settings::kit::{self, push_button, rich_row};

/// What Live Folders keeps while Settings is open: a service's Connect sheet.
#[derive(Default)]
pub struct LivePane {
    pub sheet: Option<LiveSheet>,
}

/// A service's Connect sheet (ConnectSheet): its fields, and whether a check is running.
pub struct LiveSheet {
    pub source: String,
    pub fields: Vec<Entity<TextInput>>,
    pub busy: bool,
    pub error: Option<String>,
    request: Arc<()>,
}

/// Opens a service's Connect sheet.
pub fn open_sheet(
    view: &mut SettingsWindow,
    source: &str,
    _window: &mut Window,
    cx: &mut Context<SettingsWindow>,
) {
    end_sheet(view, cx);
    let fields: Vec<Entity<TextInput>> =
        live_text::field_specs(source, live::read(|s| s.config.clone()))
            .into_iter()
            .map(|(label, placeholder, value)| {
                let field = kit::text_field(placeholder, &value, cx);
                let secret = label.to_ascii_lowercase().contains("token")
                    || label.to_ascii_lowercase().contains("secret");
                field.update(cx, |field, cx| field.set_masked(secret, cx));
                field
            })
            .collect();
    view.slot::<LivePane>().sheet = Some(LiveSheet {
        source: source.to_owned(),
        fields,
        busy: false,
        error: None,
        request: Arc::new(()),
    });
    cx.notify();
}

fn close_sheet(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) {
    end_sheet(view, cx);
    cx.notify();
}

/// Takes the Connect sheet away; a sign-in it was waiting on ends with it, and its tab goes too.
pub(super) fn end_sheet(view: &mut SettingsWindow, cx: &mut gpui::App) {
    if let Some(sheet) = view.slot::<LivePane>().sheet.take() {
        live::accounts::cancel_flow(&super::shell(cx), &sheet.source, cx);
    }
}

/// What a check that finished does to the sheet: closed when it connected, its error shown when not.
fn finished(this: gpui::WeakEntity<SettingsWindow>, request: Arc<()>) -> live::accounts::Done {
    Box::new(move |result, cx| {
        let _ = this.update(cx, |view, cx| {
            if !view
                .slot::<LivePane>()
                .sheet
                .as_ref()
                .is_some_and(|sheet| Arc::ptr_eq(&sheet.request, &request))
            {
                return;
            }
            match result {
                Ok(()) => view.slot::<LivePane>().sheet = None,
                Err(error) => {
                    if let Some(sheet) = view.slot::<LivePane>().sheet.as_mut() {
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
    view.slot_ref::<LivePane>()
        .and_then(|pane| pane.sheet.as_ref())
        .map(|s| {
            s.fields
                .iter()
                .map(|f| f.read(cx).text().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn begin(view: &mut SettingsWindow, cx: &mut Context<SettingsWindow>) -> Option<Arc<()>> {
    let sheet = view.slot::<LivePane>().sheet.as_mut()?;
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
        .slot::<LivePane>()
        .sheet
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
        .slot::<LivePane>()
        .sheet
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
    if source == "github" {
        live::accounts::start_device_flow(
            &super::shell(cx),
            fields.get(1).map_or("", String::as_str),
            cx,
            done,
        );
    } else {
        let f = |i: usize| fields.get(i).map_or("", String::as_str).to_owned();
        live::accounts::sign_in_with_google(&super::shell(cx), &f(0), &f(1), cx, done);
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
    let sheet = view.slot::<LivePane>().sheet.as_ref()?;
    let source = sheet.source.clone();
    let info = bay_live::sources::source_info(&source);
    let filled: Vec<bool> = sheet
        .fields
        .iter()
        .map(|f| !f.read(cx).text().trim().is_empty())
        .collect();
    let (busy, error) = (sheet.busy, sheet.error.clone());
    let fields = sheet.fields.clone();
    let specs = live_text::field_specs(&source, live::read(|s| s.config.clone()));
    let icon = crate::settings::site_icon_size(&view.host, &info.site, 22., theme, cx);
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
                    .font_family(bay_widgets::tokens::mono_font())
                    .text_color(gpui::rgb(if theme.dark { 0xffffff } else { 0x000000 }))
                    .child(SharedString::from(code))
                    .into_any_element(),
            );
            body.push(actions(vec![
                crate::settings::controls::push_button("live-sheet-cancel", "Cancel", false, theme)
                    .on_click(cx.listener(|view, _, _, cx| {
                        live::accounts::cancel_flow(&super::shell(cx), "github", cx);
                        if let Some(sheet) = view.slot::<LivePane>().sheet.as_mut() {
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
                            live::open_url(&super::shell(cx), &window, &uri, cx);
                        }
                    },
                ),
            ]));
        }
        _ => {
            body.push(connect_help(theme, live_text::connect_help(&source)));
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
        || live_text::description(id).to_owned(),
        |a| format!("Connected as {}", live_text::connected_as(id, a)),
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
    let icon = crate::settings::site_icon_size(&view.host, &info.site, 18., theme, cx);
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
                let (refresh_id, delete_id) = (f.id.clone(), f.id.clone());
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
                                        live::delete_folder(&super::shell(cx), &delete_id, cx)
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

/// Return in a Connect sheet's token or site field connects, unless a check is running (GitHub's needs a token).
pub(super) fn on_return(
    view: &mut SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> bool {
    let ready = view
        .slot_ref::<LivePane>()
        .and_then(|pane| pane.sheet.as_ref())
        .is_some_and(|sheet| {
            let index = match sheet.source.as_str() {
                "github" | "notion" => 0,
                "gitlab" | "bitbucket" => 1,
                "confluence" => 2,
                _ => return false,
            };
            !sheet.busy
                && sheet.fields.get(index).is_some_and(|field| {
                    gpui::Focusable::focus_handle(field, cx).is_focused(window)
                        && (sheet.source != "github" || !field.read(cx).text().is_empty())
                })
        });
    if ready {
        connect(view, cx);
    }
    ready
}
