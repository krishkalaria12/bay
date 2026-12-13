//! A report is sent only on an explicit click. Its private text and attachments
//! never become telemetry properties. A retry retains the original submission.
mod recording;
mod send;
use crate::{
    settings::{
        SettingsWindow, controls,
        kit::{self, Kind},
    },
    telemetry,
};
use bay_telemetry::{
    archive, disclosure,
    feedback::{Attachment, Report},
};
use bay_theme::Theme;
use bay_widgets::text_input::TextInput;
use gpui::{
    AnyElement, App, Context, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use send::Submission;
use serde_json::json;
use std::{
    io::Read,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
type Cx<'a> = Context<'a, SettingsWindow>;

#[derive(Clone)]
struct File {
    meta: Attachment,
    data: Arc<[u8]>,
    label: String,
    preview: Option<Arc<gpui::Image>>,
}

impl File {
    fn new(name: &str, kind: &str, data: Vec<u8>, label: String) -> Self {
        Self {
            meta: Attachment {
                name: name.into(),
                kind: kind.into(),
                bytes: data.len() as u64,
            },
            data: data.into(),
            label,
            preview: None,
        }
    }
}

struct Draft {
    title: Entity<TextInput>,
    description: Entity<TextInput>,
    contact: Entity<TextInput>,
    kind: &'static str,
    files: Vec<File>,
    watch: bool,
    busy: bool,
    include_pages: bool,
    recording: bool,
    blocked: bool,
    status: Option<&'static str>,
    retry: Option<Submission>,
    sent: Option<(String, String)>,
}

type Pane = Option<Draft>;

pub fn open(view: &mut SettingsWindow, window: &mut Window, cx: &mut Cx) {
    if view.slot::<Pane>().is_some() {
        return;
    }
    let mut field = |placeholder| {
        let input = kit::text_field(placeholder, "", cx);
        input.update(cx, |field, cx| {
            field.set_accessibility_label(placeholder, cx);
            field.set_tab_navigation(true, cx);
        });
        input
    };
    let title = field("Title");
    let description = field("What happened?");
    let contact = field("Contact (optional)");
    description.update(cx, |f, cx| f.set_multiline(4, cx));
    window.focus(&title.focus_handle(cx), cx);
    *view.slot::<Pane>() = Some(Draft {
        title,
        description,
        contact,
        kind: "bug",
        files: vec![],
        watch: false,
        busy: false,
        recording: false,
        include_pages: false,
        blocked: false,
        status: None,
        retry: None,
        sent: None,
    });
    telemetry::record("report_sheet_opened", json!({}));
    cx.notify();
}

/// Harness state deliberately excludes report text, identifiers, paths and tokens.
pub fn describe(view: &SettingsWindow) -> serde_json::Value {
    let Some(draft) = view.slot_ref::<Pane>().and_then(Option::as_ref) else {
        return serde_json::Value::Null;
    };
    json!({
        "busy": draft.busy,
        "recording": draft.recording,
        "blocked": draft.blocked,
        "retry": draft.retry.is_some(),
        "attachments": draft.files.len(),
        "sent": draft.sent.is_some()
    })
}

pub fn dismiss(view: &mut SettingsWindow, cx: &mut Cx) -> bool {
    let pane = view.slot::<Pane>();
    if pane.is_none() {
        return false;
    }
    if !pane.as_ref().is_some_and(|d| d.busy) {
        *pane = None;
        cx.notify();
    }
    true
}

pub fn export(cx: &mut App) {
    let source = telemetry::local_copy_dir();
    let epoch = telemetry::choice_epoch();
    let task = cx.background_executor().spawn(async move {
        let dir = std::env::var_os("BAY_DOWNLOADS_DIR")
            .map(PathBuf::from)
            .or_else(|| std::env::home_dir().map(|home| home.join("Downloads")))
            .ok_or("Couldn’t find Downloads.")?;
        std::fs::create_dir_all(&dir).map_err(|_| "Couldn’t create Downloads.")?;
        let path = crate::library::free_path(&dir, "Bay diagnostics", "zip");
        archive::zip(&source.ok_or("Local data is unavailable.")?, &path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "No local events to export."
            } else {
                "Couldn’t save the local copy."
            }
        })?;
        Ok::<_, &'static str>(path)
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(path) => {
                if telemetry::choice_epoch() == epoch {
                    telemetry::record("local_copy_exported", json!({"format":"zip"}));
                }
                bay_platform::files::perform(
                    bay_platform::files::FileAction::Reveal,
                    &path.to_string_lossy(),
                    |_| {},
                );
            }
            Err(error) => {
                if let Some(window) = bay_host::host(cx).store(cx).resolve_window_id(None) {
                    crate::toast::show(cx, &window, bay_host::Toast::plain(error));
                }
            }
        });
    })
    .detach();
}

fn read_file(path: PathBuf, number: usize) -> Result<File, &'static str> {
    let (kind, max, ext) = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" => ("recording", 100, "mp4"),
        "mov" => ("recording", 100, "mov"),
        "webm" => ("recording", 100, "webm"),
        "ips" => ("crash", 10, "ips"),
        "dmp" => ("crash", 10, "dmp"),
        "trace" | "perfetto-trace" => ("trace", 50, "trace"),
        _ => ("other", 10, "bin"),
    };
    let limit = max * 1_000_000;
    let file = std::fs::File::open(&path).map_err(|_| "Can’t open this file.")?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && (1..=limit).contains(&m.len()))
    {
        return Err(
            "Choose a nonempty file up to 100 MB for recordings, 50 MB for traces or 10 MB otherwise.",
        );
    }
    let mut data = vec![];
    file.take(limit + 1)
        .read_to_end(&mut data)
        .map_err(|_| "Can’t read this file.")?;
    if data.is_empty() || data.len() as u64 > limit {
        return Err("File changed while reading.");
    }
    let label = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(File::new(
        &format!("attachment-{number}.{ext}"),
        kind,
        data,
        label,
    ))
}

fn attach(view: &mut SettingsWindow, local: bool, cx: &mut Cx) {
    let Some(draft) = view.slot::<Pane>().as_mut() else {
        return;
    };
    let number = (1..=8)
        .find(|n| {
            !draft
                .files
                .iter()
                .any(|f| f.meta.name.starts_with(&format!("attachment-{n}.")))
        })
        .unwrap_or(1);
    let source = local.then(telemetry::local_copy_dir).flatten();
    let picker = (!local).then(|| {
        cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        })
    });
    let id = draft.title.entity_id();
    let epoch = telemetry::choice_epoch();
    draft.busy = true;
    draft.status = None;
    cx.notify();
    cx.spawn(async move |this, cx| {
        let path = if let Some(picker) = picker {
            picker
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
                .and_then(|p| p.into_iter().next())
        } else {
            None
        };
        let file = cx
            .background_executor()
            .spawn(async move {
                if local {
                    Some(
                        source
                            .and_then(|dir| archive::gzip(&dir).ok())
                            .map(|data| {
                                File::new("events.jsonl.gz", "events", data, "Local events".into())
                            })
                            .ok_or("No local events are available."),
                    )
                } else {
                    path.map(|p| read_file(p, number))
                }
            })
            .await;
        let _ = this.update(cx, |view, cx| {
            if let Some(draft) = view.slot::<Pane>().as_mut()
                && draft.title.entity_id() == id
            {
                draft.busy = false;
                if local && epoch != telemetry::choice_epoch() {
                    draft.status = Some("Sharing changed. Select the local copy again.");
                } else {
                    match file {
                        Some(Ok(file)) => draft.files.push(file),
                        Some(Err(error)) => draft.status = Some(error),
                        None => {}
                    }
                }
                cx.notify();
            }
        });
    })
    .detach();
}

/// Measure main-loop delays for 30 seconds without collecting actions or page data.
fn trace(view: &mut SettingsWindow, cx: &mut Cx) {
    let Some(draft) = view.slot::<Pane>().as_mut() else {
        return;
    };
    let id = draft.title.entity_id();
    draft.busy = true;
    draft.status = Some("Recording UI delays for 30 seconds. Reproduce the slowdown now.");
    cx.notify();
    cx.spawn(async move |this, cx| {
        let start = Instant::now();
        let mut deltas = vec![];
        while start.elapsed() < Duration::from_secs(30) {
            let tick = Instant::now();
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            deltas.push(tick.elapsed().as_millis());
        }
        let _ = this.update(cx, |view, cx| {
            if let Some(draft) = view.slot::<Pane>().as_mut()
                && draft.title.entity_id() == id
            {
                let data = json!({"target_ms":100,"intervals_ms":deltas})
                    .to_string()
                    .into_bytes();
                draft.files.push(File::new(
                    "ui-trace.json",
                    "trace",
                    data,
                    "UI timing trace (30 seconds)".into(),
                ));
                draft.busy = false;
                draft.status = None;
                cx.notify();
            }
        });
    })
    .detach();
}

fn submit(view: &mut SettingsWindow, cx: &mut Cx) {
    let Some(draft) = view.slot::<Pane>().as_mut() else {
        return;
    };
    if draft.busy {
        return;
    }
    let mut job = if let Some(mut job) = draft.retry.take() {
        job.retries += 1;
        job
    } else {
        let text = |field: &Entity<TextInput>| field.read(cx).text().trim().to_owned();
        let contact = text(&draft.contact);
        let watch = telemetry::sharing() || draft.watch;
        let mut report = Report {
            title: text(&draft.title),
            description: text(&draft.description),
            kind: draft.kind.into(),
            contact: (!contact.is_empty()).then_some(contact),
            install_id: None,
            watch,
            attachments: draft.files.iter().map(|file| file.meta.clone()).collect(),
        };
        if let Err(error) = report.validate() {
            draft.status = Some(error);
            draft.blocked = true;
            telemetry::record("report_send_blocked", json!({}));
            cx.notify();
            return;
        }
        if watch {
            report.install_id = telemetry::report_id();
        }
        Submission::new(report, draft.files.clone(), telemetry::choice_epoch())
    };
    if job.epoch != telemetry::choice_epoch() {
        draft.status = Some("Sharing changed. Review your report before sending again.");
        draft.watch = false;
        cx.notify();
        return;
    }
    draft.busy = true;
    draft.status = Some("Sending report…");
    let id = draft.title.entity_id();
    cx.notify();
    cx.spawn(async move |this, cx| {
        let start = Instant::now();
        let result = job.submit(cx.background_executor()).await;
        let elapsed = start.elapsed().as_millis() as u64;
        cx.update(|cx| {
            if telemetry::choice_epoch() != job.epoch {
                return;
            }
            match &result {
                Ok(reference) => {
                    if job.report.watch {
                        telemetry::start_watch(reference, cx);
                    }
                    let bytes = job.files.iter().map(|f| f.meta.bytes).sum::<u64>();
                    telemetry::record(
                        "report_sent",
                        json!({
                            "kind":job.report.kind,
                            "attachments":job.files.len(),
                            "bytes":bytes,
                            "upload_ms":elapsed,
                            "retries":job.retries,
                            "watch":job.report.watch
                        }),
                    );
                }
                Err(error) => telemetry::record("report_failed", json!({"error_class":error})),
            }
        });
        let _ = this.update(cx, |view, cx| {
            if let Some(draft) = view.slot::<Pane>().as_mut()
                && draft.title.entity_id() == id
            {
                draft.busy = false;
                match result {
                    Ok(reference) => {
                        let seed = job
                            .report
                            .install_id
                            .unwrap_or_else(|| reference.trim_start_matches("FB-").to_owned());
                        draft.sent = Some((reference, seed));
                        draft.files.clear();
                    }
                    Err(error) => {
                        draft.status = Some(failure_message(error));
                        if !matches!(error, "rejected" | "expired" | "unsupported") {
                            draft.retry = Some(job);
                        }
                    }
                }
                cx.notify();
            }
        });
    })
    .detach();
}

fn failure_message(error: &str) -> &'static str {
    match error {
        "expired" => "This upload expired. Send again to start a new report.",
        "unsupported" => "Feedback requires a release build or an isolated local test server.",
        "rejected" => "Bay couldn’t accept this report. Check the fields and attachments.",
        "rate_limited" => "Too many requests. Wait a minute, then retry.",
        _ => "Couldn’t finish sending. Retry to continue the same report.",
    }
}

fn field(
    theme: &Theme,
    label: &str,
    input: &Entity<TextInput>,
    limit: usize,
    blocked: bool,
    cx: &App,
) -> AnyElement {
    let length = input.read(cx).text().trim().chars().count();
    let invalid = blocked && (length > limit || (limit != 200 && length == 0));
    let form = bay_theme::form::form_colors(theme.dark);
    let control = if limit == 4000 {
        div()
            .h(px(83.))
            .p(px(4.))
            .rounded(px(6.))
            .bg(bay_widgets::color(form.field))
            .border_1()
            .border_color(bay_widgets::color(form.field_border))
            .child(input.clone())
            .into_any_element()
    } else {
        controls::field_box(theme, input, None)
    };
    let control = div()
        .when(invalid, |d| {
            d.rounded(px(6.))
                .border_1()
                .border_color(gpui::rgb(0xd34444))
        })
        .child(control)
        .into_any_element();
    kit::labelled(
        theme,
        &format!("{label}   {length} / {limit}"),
        control,
        None,
    )
}

fn form(draft: &Draft, theme: &Theme, cx: &mut Cx) -> AnyElement {
    let mut form = div()
        .id("feedback-form")
        .min_h_0()
        .overflow_y_scroll()
        .mt(px(12.))
        .flex()
        .flex_col();
    let kinds = [
        ("bug", "Bug"),
        ("slow", "Slow"),
        ("idea", "Idea"),
        ("other", "Other"),
    ];
    form = form
        .child(
            div()
                .flex()
                .gap(px(6.))
                .children(kinds.map(|(kind, label)| {
                    kit::action(
                        kind,
                        label,
                        if draft.kind == kind {
                            Kind::Primary
                        } else {
                            Kind::Default
                        },
                        !draft.busy,
                        theme,
                        cx.listener(move |view, _, _, cx| {
                            if let Some(draft) = view.slot::<Pane>().as_mut() {
                                draft.kind = kind;
                                cx.notify();
                            }
                        }),
                    )
                })),
        )
        .child(field(theme, "Title", &draft.title, 67, draft.blocked, cx))
        .child(field(
            theme,
            "What happened?",
            &draft.description,
            4000,
            draft.blocked,
            cx,
        ))
        .child(field(
            theme,
            "Contact (optional)",
            &draft.contact,
            200,
            draft.blocked,
            cx,
        ));
    let can_add = draft.files.len() < 8 && !draft.busy;
    let has = |kind: &str| draft.files.iter().any(|f| f.meta.kind == kind);
    let mut buttons = div()
        .mt(px(12.))
        .flex()
        .gap(px(6.))
        .child(kit::action(
            "feedback-attach",
            "Attach file…",
            Kind::Default,
            can_add,
            theme,
            cx.listener(|view, _, _, cx| attach(view, false, cx)),
        ))
        .child(kit::action(
            "feedback-local",
            "Add local events",
            Kind::Default,
            can_add && !has("events"),
            theme,
            cx.listener(|view, _, _, cx| attach(view, true, cx)),
        ));
    if draft.kind == "slow" {
        buttons = buttons.child(kit::action(
            "feedback-trace",
            "Trace 30 seconds",
            Kind::Default,
            can_add && !has("trace"),
            theme,
            cx.listener(|view, _, _, cx| trace(view, cx)),
        ));
    }
    form = form.child(buttons);
    if !has("recording") {
        let warning =
            "The page area is hidden by default. Tab titles and controls can still appear.";
        let label = if draft.recording {
            "Stop recording"
        } else {
            "Record Bay window (up to 60 s)"
        };
        form = form
            .child(controls::switch_row(
                theme,
                "feedback-pages",
                "Include page contents",
                Some(warning),
                draft.include_pages,
                !draft.busy,
                cx.listener(|view, _, _, cx| {
                    if let Some(draft) = view.slot::<Pane>().as_mut() {
                        draft.include_pages = !draft.include_pages;
                        cx.notify();
                    }
                }),
            ))
            .child(kit::action(
                "feedback-record",
                label,
                Kind::Default,
                can_add || draft.recording,
                theme,
                cx.listener(|view, _, _, cx| recording::toggle(view, cx)),
            ));
    }
    for (i, file) in draft.files.iter().enumerate() {
        if let Some(image) = &file.preview {
            form = form.child(
                gpui::img(image.clone())
                    .w(px(360.))
                    .h(px(202.))
                    .flex_none()
                    .mt(px(10.)),
            );
        }
        form = form.child(controls::row(
            theme,
            &file.label,
            Some(&format!("{} · {} bytes", file.meta.kind, file.meta.bytes)),
            Some(kit::action(
                ("remove-report-file", i),
                "Remove",
                Kind::Default,
                !draft.busy,
                theme,
                cx.listener(move |view, _, _, cx| {
                    if let Some(draft) = view.slot::<Pane>().as_mut()
                        && i < draft.files.len()
                    {
                        draft.files.remove(i);
                        cx.notify();
                    }
                }),
            )),
        ));
    }
    let privacy = "Files are sent as selected. Review crash files and recordings for private details. Bay keeps attachments for 180 days and report text indefinitely.";
    form = form.child(kit::note(privacy, 11.5, &theme.text_secondary).mt(px(8.)));
    if telemetry::sharing() {
        form = form.child(
            kit::note(
                "For 14 days your shared diagnostics will include the report reference.",
                11.5,
                &theme.text_secondary,
            )
            .mt(px(8.)),
        );
    } else {
        form = form.child(controls::switch_row(
            theme,
            "feedback-watch",
            "Help confirm the fix",
            Some("Share crash reports and usage with this report reference for 14 days."),
            draft.watch,
            !draft.busy,
            cx.listener(|view, _, _, cx| {
                if let Some(draft) = view.slot::<Pane>().as_mut() {
                    draft.watch = !draft.watch;
                    cx.notify();
                }
            }),
        ));
    }
    form.into_any_element()
}

pub fn sheet(view: &mut SettingsWindow, theme: &Theme, cx: &mut Cx) -> Option<AnyElement> {
    let draft = view.slot_ref::<Pane>()?.as_ref()?;
    let mut body = vec![kit::sheet_title("Report a Problem")];
    let finished = draft.sent.is_some();
    if let Some((reference, seed)) = &draft.sent {
        body.push(controls::icon_row(
            theme,
            kit::diagnostic_avatar(seed),
            &disclosure::name(seed),
            Some(&format!("Report sent. Your reference is {reference}.")),
            None,
        ));
    } else {
        if draft.retry.is_none() && !(draft.busy && draft.status == Some("Sending report…")) {
            body.push(form(draft, theme, cx));
        }
        if let Some(status) = draft.status {
            body.push(
                kit::note(status, 12., &theme.text_secondary)
                    .mt(px(10.))
                    .into_any_element(),
            );
        }
    }
    let mut buttons = vec![kit::action(
        "feedback-close",
        if finished { "Done" } else { "Cancel" },
        Kind::Default,
        !draft.busy,
        theme,
        cx.listener(|view, _, _, cx| {
            dismiss(view, cx);
        }),
    )];
    if !finished {
        buttons.push(kit::action(
            "feedback-send",
            if draft.retry.is_some() {
                "Retry"
            } else {
                "Send"
            },
            Kind::Primary,
            !draft.busy,
            theme,
            cx.listener(|view, _, _, cx| submit(view, cx)),
        ));
    }
    body.push(kit::buttons(vec![], buttons));
    Some(kit::sheet(
        "report-problem",
        500.,
        theme,
        body,
        |view, cx| {
            dismiss(view, cx);
        },
        cx,
    ))
}
