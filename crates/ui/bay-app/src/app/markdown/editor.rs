//! The editor is a separate native window. Neither closing nor navigating the source
//! tab tears down a draft. Only a native file selection can grant write access.
use super::{Event, Inbound, Shell};
use bay_runtime::markdown::MarkdownFile;
use bay_theme::design::{Ground, TextRole, space};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{Button, ButtonKind, ink, text, typed};
use futures::channel::mpsc::UnboundedSender;
use gpui::{
    App, AppContext, Bounds, Context, Entity, Focusable, TitlebarOptions, Window, WindowAppearance,
    WindowBounds, WindowHandle, WindowOptions, div, prelude::*, px, size,
};

pub(crate) fn edit_file(shell: &Shell, owner: &str, cx: &mut App) {
    let parent = bay_platform::services::ServiceParent::capture(cx, Some(owner));
    let queue = shell.queue();
    let owner = owner.to_owned();
    bay_platform::answer(
        cx,
        |done| bay_platform::files::choose_file(parent, done),
        move |file, cx| {
            let Some(path) = file else { return };
            let read = cx
                .background_executor()
                .spawn(async move { MarkdownFile::open(path.into()) });
            cx.spawn(async move |cx| {
                let result = read.await;
                let opening = cx.update(|cx| match result {
                    Ok(file) => {
                        for handle in editors(cx) {
                            if handle
                                .read(cx)
                                .is_ok_and(|editor| editor.file.path() == file.path())
                            {
                                let _ = handle.update(cx, |_, window, _| window.activate_window());
                                return None;
                            }
                        }
                        let options = WindowOptions {
                            titlebar: Some(TitlebarOptions {
                                title: Some(
                                    file.path()
                                        .file_name()?
                                        .to_string_lossy()
                                        .into_owned()
                                        .into(),
                                ),
                                ..Default::default()
                            }),
                            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                None,
                                size(px(780.), px(620.)),
                                cx,
                            ))),
                            window_min_size: Some(size(px(580.), px(320.))),
                            ..Default::default()
                        };
                        Some(bay_platform::open_auxiliary_window(
                            cx,
                            bay_platform::AuxiliaryWindowKind::Document,
                            options,
                            move |window, cx| cx.new(|cx| Editor::new(file, queue, window, cx)),
                        ))
                    }
                    Err(message) => {
                        crate::toast::show(cx, &owner, bay_host::Toast::plain(message));
                        None
                    }
                });
                if let Some(task) = opening
                    && task.await.is_err()
                {
                    cx.update(|cx| {
                        crate::toast::show(
                            cx,
                            &owner,
                            bay_host::Toast::plain("Couldn’t open the Markdown editor."),
                        )
                    });
                }
            })
            .detach();
        },
    );
}

fn editors(cx: &App) -> Vec<WindowHandle<Editor>> {
    cx.windows()
        .iter()
        .filter_map(|w| w.downcast::<Editor>())
        .collect()
}

pub(crate) fn close_active_editor(cx: &mut App) -> bool {
    let Some(handle) = cx.active_window().and_then(|w| w.downcast::<Editor>()) else {
        return false;
    };
    let _ = handle.update(cx, |editor, window, cx| {
        if editor.can_close(cx) {
            window.remove_window();
        }
    });
    true
}

pub(crate) fn warn_before_quit(cx: &mut App) -> bool {
    for handle in editors(cx) {
        if handle
            .read(cx)
            .is_ok_and(|editor| editor.saving || editor.dirty(cx))
        {
            let _ = handle.update(cx, |editor, window, cx| {
                editor.can_close(cx);
                window.activate_window();
            });
            return true;
        }
    }
    false
}

struct Editor {
    file: MarkdownFile,
    input: Entity<TextInput>,
    queue: UnboundedSender<Inbound>,
    warning: bool,
    saving: bool,
    error: Option<&'static str>,
}

impl Editor {
    fn new(
        file: MarkdownFile,
        queue: UnboundedSender<Inbound>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            let mut field = TextInput::new("Markdown", cx);
            field.set_accessibility_label("Markdown source", cx);
            field.set_multiline(20, cx);
            field.set_metrics(22., 6., cx);
            field.set_text_size(15., cx);
            field.set_text_selected(file.text().to_owned(), 0..0, cx);
            field
        });
        cx.subscribe(&input, |this, _, _: &TextChanged, cx| {
            this.warning = false;
            this.error = None;
            cx.notify();
        })
        .detach();
        window.focus(&input.focus_handle(cx), cx);
        let editor = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            editor
                .update(cx, |editor, cx| editor.can_close(cx))
                .unwrap_or(true)
        });
        Self {
            file,
            input,
            queue,
            warning: false,
            saving: false,
            error: None,
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.file.dirty(self.input.read(cx).text())
    }

    fn can_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.saving || self.dirty(cx) {
            self.warning = true;
            cx.notify();
            return false;
        }
        true
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || !self.dirty(cx) {
            return;
        }
        self.saving = true;
        self.error = None;
        let mut file = self.file.clone();
        let text = self.input.read(cx).text().to_owned();
        let save = cx
            .background_executor()
            .spawn(async move { file.save(&text).map(|_| file) });
        let handle = WindowHandle::<Self>::new(window.window_handle().window_id());
        cx.spawn(async move |_, cx| {
            let result = save.await;
            let _ = handle.update(cx, |editor, window, cx| {
                editor.saving = false;
                match result {
                    Ok(file) => {
                        editor.file = file;
                        let _ = editor.queue.unbounded_send(Inbound::Markdown(Event::Saved(
                            editor.file.path().into(),
                        )));
                        if editor.warning && !editor.dirty(cx) {
                            window.remove_window();
                        }
                    }
                    Err(message) => editor.error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = bay_theme::LookInputs {
            contrast: bay_platform::a11y::increase_contrast(),
            app_dark: matches!(
                window.appearance(),
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
            ..Default::default()
        };
        let theme = bay_theme::theme_for_rc(&bay_theme::theme_key(
            bay_host::host(cx).store(cx),
            None,
            None,
            &look,
        ));
        let fonts = bay_theme::window_fonts(bay_host::host(cx).store(cx), None);
        bay_widgets::fonts::follow(&fonts, window, cx);
        let roles = theme.roles(Ground::Page);
        let height = f32::from(window.viewport_size().height) - 116.;
        self.input.update(cx, |field, cx| {
            field.set_multiline_height(height, height, cx)
        });
        let status = self.error.unwrap_or(if self.saving {
            "Saving…"
        } else if self.warning {
            "Save changes before closing?"
        } else if self.dirty(cx) {
            "Unsaved changes"
        } else {
            "Saved"
        });
        let status_ink = if self.error.is_some() {
            roles.problem
        } else {
            roles.text_second
        };
        typed(div(), TextRole::Body)
            .size_full()
            .flex()
            .flex_col()
            .p(px(space::BLOCK))
            .gap(px(space::SMALL))
            .bg(ink(roles.ground[0]))
            .text_color(ink(roles.text))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let keys = &event.keystroke;
                if keys.key == "s"
                    && if cfg!(target_os = "macos") {
                        keys.modifiers.platform
                    } else {
                        keys.modifiers.control
                    }
                {
                    this.save(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                text(
                    TextRole::Support,
                    roles.text_second,
                    self.file.path().to_string_lossy().into_owned(),
                )
                .truncate(),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .child(text(TextRole::Support, status_ink, status).flex_1())
                    .when(self.warning && !self.saving, |row| {
                        row.child(
                            Button::new("keep-editing", "Keep Editing", &roles).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.warning = false;
                                    window.focus(&this.input.focus_handle(cx), cx);
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            Button::new("discard", "Discard Changes", &roles).on_click(
                                cx.listener(|this, _, window, _| {
                                    if this.warning && !this.saving {
                                        window.remove_window();
                                    }
                                }),
                            ),
                        )
                    })
                    .when(!self.warning, |row| {
                        row.child(Button::new("close", "Close", &roles).on_click(cx.listener(
                            |this, _, window, cx| {
                                if this.can_close(cx) {
                                    window.remove_window();
                                }
                            },
                        )))
                    })
                    .child(
                        Button::new(
                            "save",
                            if self.warning {
                                "Save and Close"
                            } else {
                                "Save"
                            },
                            &roles,
                        )
                        .kind(ButtonKind::Main)
                        .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}
