//! Settings › Live Folders (components/settings/panes/LiveFolders.tsx): the live folders with their status, Refresh
//! and Delete, and the services they read from with who each is connected as, Connect… (its sheet: a token, a site,
//! GitHub's device flow, Google's sign-in) and Disconnect. The state is crate::live's.

use crate::live;
use crate::settings::SettingsWindow;
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_runtime::settings_panes::live_folders as live_text;
use bay_settings::controls::{empty_row, group, icon_row, section_header};
use bay_settings::kit::{self, rich_row};
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{ink, typed};
use gpui::{AnyElement, Context, Entity, SharedString, Window, div, prelude::*, px};
use std::sync::Arc;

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
        live::accounts::cancel_flow(&live::host(cx), &sheet.source, cx);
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
            &live::host(cx),
            fields.get(1).map_or("", String::as_str),
            cx,
            done,
        );
    } else {
        let f = |i: usize| fields.get(i).map_or("", String::as_str).to_owned();
        live::accounts::sign_in_with_google(&live::host(cx), &f(0), &f(1), cx, done);
    }
}

fn connect_help(roles: &Roles, text: &str) -> AnyElement {
    kit::note(text, roles.text_second)
        .mt(px(space::ITEM))
        .into_any_element()
}

/// The Connect sheet over Settings, when one is open.
pub(super) fn connect_sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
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
    let icon = crate::settings::named_icon(&view.host, &info.site, &info.name, 22., roles, cx);
    let mut body = vec![
        div()
            .flex()
            .items_center()
            .gap(px(space::ITEM))
            .child(icon)
            .child(kit::sheet_title(format!("Connect {}", info.name)))
            .into_any_element(),
    ];
    let flow = live::sign_in().filter(|f| f.source == source);
    let actions = |children| kit::buttons(Vec::new(), children);
    let cancel = || {
        let close = cx.listener(|this, _, _, cx| close_sheet(this, cx));
        kit::sheet_action(
            "live-sheet-cancel",
            "Cancel",
            kit::Kind::Normal,
            true,
            roles,
            close,
        )
    };
    match (
        source.as_str(),
        flow.as_ref().and_then(|f| f.user_code.clone()),
    ) {
        ("github", Some(code)) => {
            let uri = flow.and_then(|f| f.verification_uri).unwrap_or_default();
            let host = view.host.clone();
            body.push(connect_help(
                roles,
                "Enter this code on GitHub (it’s on your clipboard), then approve Bay. This sheet closes when you’re signed in.",
            ));
            body.push(
                typed(div(), TextRole::Welcome)
                    .mt(px(space::BLOCK))
                    .flex()
                    .justify_center()
                    .font_family(bay_widgets::tokens::mono_font())
                    .text_color(ink(roles.text))
                    .child(SharedString::from(code))
                    .into_any_element(),
            );
            body.push(actions(vec![
                kit::sheet_action(
                    "live-sheet-cancel",
                    "Cancel",
                    kit::Kind::Normal,
                    true,
                    roles,
                    cx.listener(|view, _, _, cx| {
                        live::accounts::cancel_flow(&live::host(cx), "github", cx);
                        if let Some(sheet) = view.slot::<LivePane>().sheet.as_mut() {
                            sheet.busy = false;
                            sheet.error = None;
                        }
                        cx.notify();
                    }),
                ),
                kit::sheet_action(
                    "live-open-github",
                    "Open GitHub",
                    kit::Kind::Main,
                    true,
                    roles,
                    move |_, _, cx| {
                        let window = host.store(cx).resolve_window_id(None);
                        if let Some(window) = window {
                            live::open_url(&live::host(cx), &window, &uri, cx);
                        }
                    },
                ),
            ]));
        }
        _ => {
            body.push(connect_help(roles, live_text::connect_help(&source)));
            // GitHub's token is the first field; its device flow's client ID comes after a divider.
            let token_fields = if source == "github" { 1 } else { fields.len() };
            for (i, field) in fields.iter().enumerate().take(token_fields) {
                body.push(kit::labelled_field(roles, specs[i].0, field));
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
                kit::sheet_action(
                    "live-sheet-connect",
                    primary,
                    kit::Kind::Main,
                    ready && !busy,
                    roles,
                    move |_, _, cx| {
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
                        .mt(px(space::GROUP))
                        .h(px(1.))
                        .bg(ink(roles.separator))
                        .into_any_element(),
                );
                body.push(connect_help(
                    roles,
                    "Or sign in with your own GitHub OAuth app (Settings › Developer settings › OAuth Apps, with Device Flow enabled).",
                ));
                body.push(kit::labelled_field(roles, specs[1].0, &fields[1]));
                let this = cx.entity().downgrade();
                body.push(actions(vec![kit::sheet_action(
                    "live-sheet-device",
                    "Sign In with GitHub…",
                    kit::Kind::Normal,
                    filled[1] && !busy,
                    roles,
                    move |_, _, cx| {
                        let _ = this.update(cx, sign_in);
                    },
                )]));
            }
        }
    }
    if let Some(error) = error {
        body.push(
            kit::note(&error, roles.problem)
                .mt(px(space::ITEM))
                .into_any_element(),
        );
    }
    Some(kit::sheet(
        "live-connect-sheet",
        460.,
        roles,
        body,
        close_sheet,
        cx,
    ))
}

fn source_row(
    view: &SettingsWindow,
    id: &str,
    roles: &Roles,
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
        kit::action(
            SharedString::from(format!("live-disconnect-{id}")),
            "Disconnect",
            kit::Kind::Normal,
            true,
            roles,
            move |_, _, cx| live::accounts::disconnect(&source, cx),
        )
    } else {
        let this = cx.entity().downgrade();
        kit::action(
            SharedString::from(format!("live-connect-{id}")),
            "Connect…",
            kit::Kind::Normal,
            true,
            roles,
            move |_, window, cx| {
                let _ = this.update(cx, |view, cx| open_sheet(view, &source, window, cx));
            },
        )
    };
    let icon = crate::settings::named_icon(&view.host, &info.site, &info.name, 18., roles, cx);
    icon_row(roles, icon, info.name.as_ref(), Some(&text), Some(control))
}

/// Settings › Live Folders (LiveFoldersPane).
pub(super) fn pane(
    view: &mut SettingsWindow,
    roles: &Roles,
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
        roles,
        "Your live folders",
        Some("They refresh every few minutes. What you open in one stays in it as a tab."),
    )];
    if folders.is_empty() {
        out.push(group(
            roles,
            vec![empty_row(
                roles,
                "No live folders yet",
                Some("Right-click empty space in the sidebar and choose New Live Folder."),
            )],
        ));
    } else {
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
                let (refresh_id, delete_id, name) = (f.id.clone(), f.id.clone(), f.name.clone());
                rich_row(
                    roles,
                    SharedString::from(f.name.clone()),
                    Some(kit::description(roles, text, None)),
                    vec![
                        kit::icon_button(
                            format!("live-refresh-{}", f.id),
                            "arrow.clockwise",
                            &format!("Refresh {}", f.name),
                            false,
                            roles,
                        )
                        .on_click(move |_, _, cx| live::refresh_folder(&refresh_id, cx))
                        .into_any_element(),
                        kit::remove_button(
                            format!("live-delete-{}", f.id),
                            &format!("Delete {}", f.name),
                            roles,
                            cx.listener(move |view, _, _, cx| {
                                let id = delete_id.clone();
                                let options = ConfirmOptions::new(
                                    &format!("Delete “{name}”?"),
                                    "The tabs you opened from it close too.",
                                    "Delete",
                                )
                                .destructive();
                                view.host.confirm_in(options, cx, move |_, cx| {
                                    live::delete_folder(&live::host(cx), &id, cx);
                                    cx.notify();
                                });
                            }),
                        ),
                    ],
                )
            })
            .collect();
        out.push(group(roles, rows));
    }
    out.push(section_header(roles, "Pull requests", None));
    let prs = ["github", "gitlab", "bitbucket"].map(|id| source_row(view, id, roles, cx));
    out.push(group(roles, prs.into()));
    out.push(section_header(roles, "Documents", None));
    let docs = ["notion", "confluence", "gdrive"].map(|id| source_row(view, id, roles, cx));
    out.push(group(roles, docs.into()));
    if live::uses_mock() {
        out.push(
            kit::note(
                "Development build: services are served by BAY_LIVE_MOCK.",
                roles.text_second,
            )
            .mt(px(space::ITEM))
            .px(px(space::ROW))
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
