use super::Shell;
use crate::prompts::{ConfirmOptions, when_confirmed};
use crate::toast::{self, Toast};
use bay_runtime::{recovery::Preview, saver::LaunchProblem};
use gpui::{App, Entity};
use std::path::PathBuf;

impl Shell {
    pub(crate) fn save_warning(&self) -> Option<(&'static str, bool)> {
        let Some(saver) = &self.saver else {
            return Some((
                bay_runtime::desktop_text::label("desktop.tabsUnsaved"),
                true,
            ));
        };
        let [tabs, downloads] = saver.health();
        if tabs.warning() {
            Some((
                bay_runtime::desktop_text::label("desktop.tabsUnsaved"),
                true,
            ))
        } else if downloads.warning() {
            Some((
                bay_runtime::desktop_text::label("desktop.downloadsUnsaved"),
                false,
            ))
        } else if matches!(self.launch_problem, Some(LaunchProblem::SetAside { .. })) {
            Some((bay_runtime::desktop_text::label("desktop.review"), false))
        } else {
            None
        }
    }

    pub(crate) fn review_saving(shell: Entity<Self>, window: String, cx: &mut App) {
        let state = shell.read(cx);
        if let Some(saver) = &state.saver {
            let [tabs, downloads] = saver.health();
            if tabs.warning() || downloads.warning() {
                let last = if tabs.warning() { tabs } else { downloads }
                    .last_saved
                    .map(|time| {
                        chrono::DateTime::<chrono::Local>::from(time)
                            .format("%b %e, %H:%M")
                            .to_string()
                    })
                    .unwrap_or_else(|| {
                        bay_runtime::desktop_text::label("desktop.neverSaved").to_owned()
                    });
                let message =
                    bay_runtime::desktop_text::label("desktop.lastSaved").replace("{last}", &last);
                when_confirmed(
                    ConfirmOptions::new(
                        bay_runtime::desktop_text::label("desktop.retry"),
                        &message,
                        bay_runtime::desktop_text::label("pageError.tryAgain"),
                    )
                    .within(&window),
                    cx,
                    move |cx| {
                        shell.update(cx, |s, cx| {
                            s.save_session();
                            cx.refresh_windows();
                        });
                    },
                );
                return;
            }
        }
        if let Some(LaunchProblem::SetAside {
            kept,
            other_version,
        }) = &state.launch_problem
        {
            let path = kept.clone();
            let unknown = *other_version;
            cx.spawn(async move |cx| {
                let (preview, backup) = cx.background_executor().spawn(async move {
                    if !unknown && let Some(p) = Preview::read(&path) {
                        return (Some(p), false);
                    }
                    let fallback = path.parent().and_then(|dir| {
                        Preview::backup(&bay_state::DataDir::new(dir))
                    });
                    (fallback, true)
                }).await;
                cx.update(|cx| {
                    let note = if unknown {
                        "Open the original in a compatible version of Bay. This version can’t read it."
                    } else {
                        "The original file remains untouched."
                    };
                    let source = if backup { "Earlier snapshot" } else { "Preserved session" };
                    review(preview, window, source, note, cx);
                });
            }).detach();
        } else {
            Self::export_tabs(shell, window, cx);
        }
    }

    pub(crate) fn export_tabs(shell: Entity<Self>, window: String, cx: &mut App) {
        let state = shell.read(cx);
        let note = if state.saver.is_none() {
            "Check disk access and restart Bay to resume saving."
        } else {
            "Bay will keep retrying."
        };
        review(
            Some(Preview::current(&state.store)),
            window,
            "Open tabs",
            note,
            cx,
        );
    }
}

fn review(preview: Option<Preview>, window: String, source: &str, note: &str, cx: &mut App) {
    let Some(p) = preview.filter(|p| !p.0.is_empty()) else {
        when_confirmed(
            ConfirmOptions::notice(
                source,
                &format!("{note}\nNo public web tabs could be recovered."),
            )
            .within(&window),
            cx,
            |_| {},
        );
        return;
    };
    page(p, window, source.to_owned(), note.to_owned(), 0, cx);
}

fn page(p: Preview, window: String, source: String, note: String, start: usize, cx: &mut App) {
    const SIZE: usize = 4;
    let count: usize = p.0.values().map(Vec::len).sum();
    let examples =
        p.0.iter()
            .flat_map(|(name, urls)| {
                urls.iter().map(move |url| {
                    format!("{name} — {url}")
                        .chars()
                        .take(52)
                        .collect::<String>()
                })
            })
            .skip(start)
            .take(SIZE)
            .collect::<Vec<_>>()
            .join("\n");
    let message = format!(
        "{note}\n{count} public web tabs in {} Spaces. Only Space names and eligible web addresses will be saved.\n\n{examples}",
        p.0.len()
    );
    let mut options = ConfirmOptions::new(&source, &message, "Save a copy…").within(&window);
    if count > SIZE {
        options = options.always(if start + SIZE < count {
            "Next tabs"
        } else {
            "First tabs"
        });
    }
    crate::prompts::confirm(options, cx, move |ok, more, cx| {
        if !ok {
            return;
        }
        if more {
            page(
                p,
                window,
                source,
                note,
                if start + SIZE < count {
                    start + SIZE
                } else {
                    0
                },
                cx,
            );
            return;
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&home.join("Documents"), Some("Bay tabs.json"));
        cx.spawn(async move |cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let ok = cx
                .background_executor()
                .spawn(async move { p.save_copy(&path).is_ok() })
                .await;
            cx.update(|cx| {
                toast::show(
                    cx,
                    &window,
                    Toast::plain(if ok {
                        "Tab copy saved"
                    } else {
                        "Choose a new file in a writable folder"
                    }),
                )
            });
        })
        .detach();
    });
}
