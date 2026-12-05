//! What Apple Intelligence does for the tabs and downloads (lib/tidyTabs.ts, lib/tidyDownloads.ts): Tidy Tabs with its
//! divider (divider.rs) and what its settings say of the model (note.rs). bay-runtime decides; this asks the Mac's
//! model, waits, and shows what came of it.

pub mod divider;
pub mod downloads;
pub mod note;

use std::cell::RefCell;
use std::time::{Duration, Instant};

use bay_engine::macos::swift;
use bay_runtime::tidy_tabs::{self, MINIMUM_RUN_MS, ModelStatus, Outcome, TidyTabs};
use gpui::{App, AsyncApp, Entity};
use serde_json::{Value, json};

use crate::app::{Shell, update_store};
use crate::capture::toast::{Toast, show};

const ICON: &str = "rectangle.stack";

#[derive(Default)]
struct State {
    shell: Option<Entity<Shell>>,
    tabs: TidyTabs,
    fixture: Option<tidy_tabs::Run>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// Keeps the shell for the commands.
pub fn start(shell: &Entity<Shell>) {
    STATE.with_borrow_mut(|s| s.shell = Some(shell.clone()));
}

pub fn shell() -> Option<Entity<Shell>> {
    STATE.with_borrow(|s| s.shell.clone())
}

/// A Swift service's answer.
pub async fn ask(name: &str, args: Value) -> Value {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    swift::call(name, &args, move |answer| {
        let _ = tx.send(answer);
    });
    rx.await.unwrap_or_default()
}

/// Where the Mac's model stands now: Apple Intelligence can be turned on, or finish downloading, while Bay runs.
pub fn model_status() -> ModelStatus {
    ModelStatus::parse(&swift::ask("tidyTabs.status", &json!({})))
}

/// Tidy Tabs, from the divider, the menus and the command bar (runTidyTabs): sorts the loose tabs of the window's space,
/// once the current update is over.
pub fn tidy_tabs(window_id: &str, cx: &mut App) {
    let window_id = window_id.to_owned();
    cx.defer(move |cx| {
        if let Some(shell) = shell() {
            run(shell, &window_id, cx);
        }
    });
}

fn run(shell: Entity<Shell>, window_id: &str, cx: &mut App) {
    let run = STATE.with_borrow_mut(|s| {
        s.tabs.begin(
            &shell.read(cx).store,
            window_id,
            crate::calendar::is_meeting_group,
        )
    });
    // The window is gone, or its space is being sorted: that run owns the wave.
    let Some(run) = run else {
        return;
    };
    cx.refresh_windows();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut answer = None;
        if let Some(prompt) = &run.prompt
            && model_status() == ModelStatus::Available
        {
            let started = Instant::now();
            answer = Some(ask("tidyTabs.group", json!({ "prompt": prompt })).await);
            let left =
                Duration::from_millis(MINIMUM_RUN_MS as u64).saturating_sub(started.elapsed());
            cx.background_executor().timer(left).await;
        }
        cx.update(|cx| {
            let mut outcome = Outcome::Gone;
            update_store(&shell, cx, |b| {
                outcome = STATE.with_borrow_mut(|s| s.tabs.finish(b, &run, answer.as_ref()));
            });
            cx.refresh_windows();
            report(shell, &run.window_id, &run.space_id, &outcome, cx);
        });
    })
    .detach();
}

/// The window's toast for a run: what was sorted, with Undo, or that nothing was.
fn report(shell: Entity<Shell>, window_id: &str, space_id: &str, outcome: &Outcome, cx: &mut App) {
    let Some((title, message)) = tidy_tabs::outcome_text(outcome) else {
        return;
    };
    let mut toast = Toast::new(ICON, title).message(message);
    if matches!(outcome, Outcome::Tidied { .. }) {
        let window = window_id.to_owned();
        toast = toast
            .key(format!("tidy-tabs:{space_id}"))
            .stays_ms(6000)
            .action("Undo", move |cx| {
                update_store(&shell, cx, |b| {
                    b.undo_sidebar_edit(&window);
                });
            });
    }
    show(cx, window_id, toast);
}

/// The harness's tidy commands: `{"app": "tidy", "do": …, "window": id}`. "tabs" runs Tidy Tabs; "toast" presses the
/// window's toast's button; "offer" logs whether its divider offers Tidy, and whether it's working; "download" hands
/// the app an engine report of a download (`"download": {…}`, `"profile"`), as Chrome sends one, for a file a check
/// made in its own folder.
pub fn dev(command: &Value, cx: &mut App) {
    let text = |k: &str| command.get(k).and_then(Value::as_str).unwrap_or_default();
    let window = text("window");
    match text("do") {
        "fixtureStart" if std::env::var_os("BAY_BACKGROUND").is_some() => {
            if let Some(shell) = shell() {
                STATE.with_borrow_mut(|s| {
                    s.fixture = s.tabs.begin(
                        &shell.read(cx).store,
                        window,
                        crate::calendar::is_meeting_group,
                    );
                });
                cx.refresh_windows();
            }
        }
        "fixtureFinish" if std::env::var_os("BAY_BACKGROUND").is_some() => {
            let run = STATE.with_borrow_mut(|s| s.fixture.take());
            if let (Some(shell), Some(run)) = (shell(), run) {
                let mut outcome = Outcome::Gone;
                update_store(&shell, cx, |b| {
                    outcome =
                        STATE.with_borrow_mut(|s| s.tabs.finish(b, &run, command.get("answer")));
                });
                report(shell, &run.window_id, &run.space_id, &outcome, cx);
            }
        }
        "tabs" => tidy_tabs(window, cx),
        "toast" => {
            crate::capture::toast::press_action(cx, window);
        }
        "download" => {
            if let Some(shell) = shell() {
                let payload = json!({
                    "profile": command.get("profile").cloned().unwrap_or(json!("default")),
                    "download": command.get("download").cloned().unwrap_or_default(),
                });
                let event = bay_engine::api::Event {
                    topic: "downloads.changed".into(),
                    payload,
                };
                let _ = shell
                    .read(cx)
                    .queue()
                    .unbounded_send(crate::app::Inbound::Engine(event));
            }
        }
        "offer" => {
            if let Some(shell) = shell() {
                let b = &shell.read(cx).store;
                if let Some(w) = b.windows.get(window) {
                    eprintln!("bay-dev tidy: {:?}", divider::offer(b, &w.id, &w.space_id));
                }
            }
        }
        _ => {}
    }
}

/// What the dev harness reads: where the model stands, and the toasts.
pub fn describe(cx: &App) -> Value {
    json!({
        "model": format!("{:?}", model_status()),
        "toasts": crate::capture::describe(cx).get("toasts"),
    })
}
