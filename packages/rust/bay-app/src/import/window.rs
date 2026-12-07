//! The import window's screens (components/import/ImportWindow.tsx, steps.tsx, ui.tsx): each step's content over a
//! bar of its buttons, on the window's backdrop.

use std::time::Duration;

use bay_runtime::import_flow::{
    self as logic, BrowserSource, DIA_NOT_SHARED, DiaStatus, KINDS, Status, Step, kind_symbol,
    plural,
};
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{AnimationExt, AppContext, Focusable};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
    relative,
};

use super::flow::ImportFlow;
use crate::pages::pop_up;

pub struct ImportWindow {
    _closed: gpui::Subscription,
    pub flow: Entity<ImportFlow>,
    password: Entity<bay_widgets::text_input::TextInput>,
    last_step: Option<Step>,
    pub scroll: gpui::ScrollHandle,
}

type Cx<'a> = Context<'a, ImportWindow>;

impl ImportWindow {
    pub(super) fn password_length(&self, cx: &App) -> usize {
        self.password.read(cx).text().chars().count()
    }

    pub fn new(flow: Entity<ImportFlow>, window: &mut Window, cx: &mut Cx) -> Self {
        cx.observe(&flow, |_, _, cx| cx.notify()).detach();
        let shell = flow.read(cx).shell().clone();
        cx.observe(&shell, |_, _, cx| cx.notify()).detach();
        // The app's appearance lands on the window after the setting changes; GPUI doesn't redraw for it on its own.
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
            this.flow.update(cx, |f, cx| match f.step {
                Step::Safari if !f.full_disk_access => f.recheck_access(cx),
                Step::Access => f.recheck_access(cx),
                Step::Dia if matches!(f.dia_status, DiaStatus::Denied | DiaStatus::NotRunning) => {
                    f.refresh_dia(cx)
                }
                _ => {}
            });
        })
        .detach();
        let close_flow = flow.clone();
        let id = window.window_handle().window_id();
        let closed = crate::platform::on_auxiliary_window_closed(window, cx, move |cx| {
            close_flow.update(cx, |f, _| f.cancel());
            super::closed(id, cx);
        });
        let password = cx.new(|cx| {
            let mut field = bay_widgets::text_input::TextInput::new("Primary password", cx);
            field.set_masked(true, cx);
            field
        });
        cx.observe(&password, |_, _, cx| cx.notify()).detach();
        Self {
            _closed: closed,
            flow,
            password,
            last_step: None,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        let look = bay_theme::LookInputs {
            contrast: crate::a11y::increase_contrast(),
            app_dark: matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            ..Default::default()
        };
        bay_theme::theme_for(&bay_theme::theme_key(
            &self.flow.read(cx).shell().read(cx).store,
            None,
            None,
            &look,
        ))
    }

    /// Runs `f` on the flow from a click.
    fn act(
        &self,
        f: impl Fn(&mut ImportFlow, &mut Context<ImportFlow>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let flow = self.flow.clone();
        move |_, _, cx| flow.update(cx, |flow, cx| f(flow, cx))
    }

    fn close() -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        |_, window, _| window.remove_window()
    }
}

impl Render for ImportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let theme = self.theme(window, cx);
        let step = self.flow.read(cx).step;
        if self.last_step != Some(step) {
            self.password.update(cx, |p, cx| p.set_text("", cx));
            if step == Step::PrimaryPassword {
                window.focus(&self.password.focus_handle(cx), cx);
            }
            self.last_step = Some(step);
        }
        let (content, footer) = match step {
            Step::Loading => (
                vec![
                    div()
                        .w_full()
                        .mt(px(80.))
                        .flex()
                        .justify_center()
                        .child(spinner(&theme, 20.))
                        .into_any_element(),
                ],
                Some(Vec::new()),
            ),
            Step::Choose => self.choose(&theme, cx),
            Step::Profiles => self.profiles(&theme, cx),
            Step::Unlock => self.unlock(&theme, cx),
            Step::Safari => self.safari(&theme, cx),
            Step::Access => self.access(&theme, cx),
            Step::Dia => self.dia(&theme, cx),
            Step::Progress => self.progress(&theme, cx),
            Step::PrimaryPassword => self.primary_password(&theme, cx),
            Step::Done => self.done(&theme, cx),
        };
        let error = self.flow.read(cx).error.clone();
        let caption_buttons = crate::caption::render_buttons(
            "import",
            &theme,
            f32::from(window.viewport_size().width),
            40.,
            20.,
            0.,
            false,
            window,
            |window, _| window.remove_window(),
        );
        div()
            .relative()
            .size_full()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "enter"
                    && this.flow.read(cx).step == Step::PrimaryPassword
                {
                    let text = this.password.read(cx).text().to_owned();
                    this.flow.update(cx, |f, cx| f.unlock_primary(&text, cx));
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_col()
            // React Native's Text takes the font's own line height where a style gives none.
            .line_height(gpui::relative(1.2))
            .bg(color(if theme.dark { "#1E1E1E" } else { "#F4F4F4" }))
            .text_color(color(&theme.text_primary))
            .when(cfg!(target_os = "macos"), |d| {
                d.child(
                    gpui::visual_effect(gpui::VisualEffectMaterial::WindowBackground)
                        .blending(gpui::VisualEffectBlending::BehindWindow)
                        .state(gpui::VisualEffectState::Active)
                        .absolute()
                        .inset_0(),
                )
            })
            .child(
                div()
                    .id("import-step")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(32.))
                    .pt(px(46.))
                    .pb(px(20.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(content)
                            .when_some(error.filter(|_| step != Step::Done), |d, e| {
                                d.child(error_text(&e))
                            }),
                    ),
            )
            .when_some(footer, |d, footer| {
                d.child(
                    div()
                        .h(px(56.))
                        .flex_none()
                        .px(px(20.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .border_t(px(1.))
                        .border_color(color(&theme.divider))
                        .children(footer),
                )
            })
            .child(
                div()
                    .id("import-drag-bar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(40.))
                    .on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        crate::caption::on_titlebar_right_click,
                    ),
            )
            .children(caption_buttons)
    }
}

type Screen = (Vec<AnyElement>, Option<Vec<AnyElement>>);

impl ImportWindow {
    fn target_picker(&self, theme: &Theme, cx: &mut Cx) -> AnyElement {
        let flow = self.flow.read(cx);
        let b = &flow.shell().read(cx).store;
        let spaces: Vec<(String, String)> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id).map(|s| (id.clone(), s.name.clone())))
            .collect();
        if spaces.len() < 2 {
            return div().into_any_element();
        }
        let current = spaces
            .iter()
            .find(|(id, _)| *id == flow.target)
            .map_or_else(String::new, |(_, n)| n.clone());
        let target = flow.target.clone();
        let flow = self.flow.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child("Import into"),
            )
            .child(
                pop_up("import-target", &current, 130., theme).on_click(move |_, window, cx| {
                    let items: Vec<MenuItem> = spaces
                        .iter()
                        .map(|(id, name)| {
                            MenuItem::action(id.clone(), name.clone()).checked(*id == target)
                        })
                        .collect();
                    let step = flow.read(cx).step;
                    let flow = flow.downgrade();
                    crate::platform::menus::show(window, items, cx, move |answer, cx| {
                        if let Ok(Some(id)) = answer {
                            let _ = flow.update(cx, |f, cx| {
                                if f.step == step
                                    && f.shell().read(cx).store.spaces.contains_key(&id)
                                {
                                    f.set_target(&id, cx);
                                }
                            });
                        }
                    });
                }),
            )
            .into_any_element()
    }

    fn choose(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        let source = flow.source.clone();
        let mut content = vec![title(
            theme,
            "Import from Another Browser",
            Some(
                "Import once and stay in your flow. Your tabs, passwords, bookmarks and history come with you, and you stay signed in.",
            ),
            false,
        )];
        if flow.browsers.is_empty() {
            content.push(note(
                theme,
                "No other browsers with data to import were found on this Mac.",
            ));
        } else {
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(flow.browsers.iter().map(|b| {
                        let selected = source.as_ref().is_some_and(|s| s.id == b.id);
                        let id = b.id.clone();
                        browser_row(theme, b, selected)
                            .on_click(self.act(move |f, cx| f.choose(&id, cx)))
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
        }
        if let Some(s) = source
            .as_ref()
            .filter(|s| !s.requires_export && !s.needs_full_disk_access)
        {
            let boxes = logic::offered_kinds(s).into_iter().map(|(kind, label)| {
                let on = flow.kinds.contains(kind);
                labelled_checkbox(theme, format!("kind-{kind}"), &label, on)
                    .on_click(self.act(move |f, cx| f.toggle_kind(kind, cx)))
                    .into_any_element()
            });
            content.push(
                div()
                    .mt(px(18.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .mb(px(8.))
                            .text_size(px(12.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_secondary))
                            .child("What to import"),
                    )
                    .child(div().flex().flex_wrap().gap(px(14.)).children(boxes))
                    .when_some(logic::choose_note(s, &flow.kinds), |d, text| {
                        d.child(secondary(theme, &text).line_height(px(17.)).mt(px(10.)))
                    })
                    .into_any_element(),
            );
        }
        let disabled = source.as_ref().is_none_or(|s| {
            !s.requires_export && !s.needs_full_disk_access && flow.kinds.is_empty()
        });
        let footer = vec![
            button("html", "Bookmarks HTML File…", false, theme)
                .on_click({
                    let flow = self.flow.clone();
                    move |_, window, cx| flow.update(cx, |f, cx| f.choose_html(window, cx))
                })
                .into_any_element(),
            spacer(),
            self.target_picker(theme, cx),
            button("cancel", "Cancel", false, theme)
                .on_click(Self::close())
                .into_any_element(),
            primary(theme, "continue", "Continue", disabled)
                .when(!disabled, |d| d.on_click(self.act(|f, cx| f.next(cx))))
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn profiles(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = flow.source.clone() else {
            return (Vec::new(), Some(Vec::new()));
        };
        let arc = source.is_arc();
        let mut content = Vec::new();
        if arc {
            content.push(title(
                theme,
                "Select spaces to import",
                Some("We'll import your Arc spaces, tabs, and folders to Bay."),
                false,
            ));
            content.push(secondary(theme, "Customize which spaces to bring over to Bay. Each space becomes a space in Bay.").mb(px(10.)).into_any_element());
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(source.all_spaces().into_iter().map(|(s, _)| {
                        let on = flow.spaces.contains(&s.id);
                        let id = s.id.clone();
                        let subtitle = format!(
                            "{} · {}",
                            plural(s.pinned_count as usize, "pinned tab"),
                            plural(s.tab_count as usize, "tab")
                        );
                        select_row(
                            theme,
                            format!("space-{}", s.id),
                            on,
                            space_icon(s.color.as_deref(), s.emoji.as_deref()),
                            if s.name.is_empty() { "Space" } else { &s.name },
                            Some(&subtitle),
                        )
                        .on_click(self.act(move |f, cx| f.toggle_space(&id, cx)))
                        .into_any_element()
                    }))
                    .into_any_element(),
            );
        } else {
            content.push(if source.is_dia_tabs() {
                title(
                    theme,
                    "Choose Dia profiles",
                    Some("Select the profiles whose tabs you want to bring over."),
                    false,
                )
            } else {
                title(
                    theme,
                    "Unlock your data for import",
                    Some("Select the profiles you want to import."),
                    false,
                )
            });
            content.push(secondary(theme, "Customize which profiles to bring over to Bay. The first goes into your selected space; the others become new spaces.").mb(px(10.)).into_any_element());
            content.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(source.profiles.iter().map(|p| {
                        let on = flow.source_profiles.contains(&p.id);
                        let id = p.id.clone();
                        let subtitle = p
                            .email
                            .clone()
                            .or_else(|| p.is_default.then(|| "Default profile".to_owned()));
                        select_row(
                            theme,
                            format!("profile-{}", p.id),
                            on,
                            monogram(&p.name, p.color.as_deref()),
                            &p.name,
                            subtitle.as_deref(),
                        )
                        .on_click(self.act(move |f, cx| f.toggle_profile(&id, cx)))
                        .into_any_element()
                    }))
                    .into_any_element(),
            );
        }
        let disabled = if arc {
            flow.spaces.is_empty()
        } else {
            flow.source_profiles.is_empty()
        };
        let footer = vec![
            button("back", "Back", false, theme)
                .on_click(self.act(|f, cx| f.set_step(Step::Choose, cx)))
                .into_any_element(),
            spacer(),
            self.target_picker(theme, cx),
            primary(theme, "continue", "Continue", disabled)
                .when(!disabled, |d| d.on_click(self.act(|f, cx| f.next(cx))))
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn unlock(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = flow.source.clone() else {
            return (Vec::new(), Some(Vec::new()));
        };
        let many = flow.source_profiles.len() > 1;
        let back = if source.profiles.len() > 1 || source.is_arc() {
            Step::Profiles
        } else {
            Step::Choose
        };
        let content = vec![
            title(theme, "Unlock your data for import", Some("Bay can securely import logins, cookies and cards from your previous browser, so you stay signed in and don't have to enter your passwords again."), false),
            div()
                .mt(px(10.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .child(handoff(theme, Some(&source), "lock.fill"))
                .child(centered(theme, &if many {
                    "Some data is encrypted, so macOS will ask for your computer password once for each selected profile.".to_owned()
                } else {
                    "Some data is encrypted, so macOS will ask for your computer password to bring it securely into Bay.".to_owned()
                }, 13., true))
                .child(centered(theme, &format!("macOS may ask whether Bay can use “{} Safe Storage” from your keychain: it's the key {} encrypts passwords, cookies and cards with. Click Allow. Your data stays on this Mac.", source.name, source.name), 12., false))
                .into_any_element(),
        ];
        let footer = vec![
            button("back", "Back", false, theme)
                .on_click(self.act(move |f, cx| f.set_step(back, cx)))
                .into_any_element(),
            spacer(),
            button("skip", "Skip Encrypted Data", false, theme)
                .on_click(self.act(|f, cx| f.skip_encrypted(cx)))
                .into_any_element(),
            primary(theme, "continue", "Continue", false)
                .on_click(self.act(|f, cx| f.unlock(cx)))
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn safari(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let content = if self.flow.read(cx).full_disk_access {
            self.safari_granted(theme, cx)
        } else {
            vec![
                title(
                    theme,
                    "Give Bay access to Safari",
                    Some(
                        "To import Safari's bookmarks, history and tabs directly, Bay needs Full Disk Access.",
                    ),
                    false,
                ),
                settings_steps(
                    theme,
                    &[
                        "Click “Open Full Disk Access Settings” below",
                        "Turn on Bay in the list",
                        "Come back here: we'll continue automatically",
                    ],
                    "Open Full Disk Access Settings",
                    "disk",
                    button("safari-check", "Check Again", false, theme)
                        .on_click(self.act(|f, cx| f.recheck_access(cx))),
                ),
                div()
                    .mb(px(8.))
                    .text_size(px(12.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(color(&theme.text_secondary))
                    .child("Or import everything (including passwords) from an export file:")
                    .into_any_element(),
                div()
                    .mb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .children(
                        [
                            "Open Safari",
                            "File menu › Export Browsing Data to File",
                            "Upload the .zip file to Bay",
                        ]
                        .iter()
                        .enumerate()
                        .map(|(i, t)| secondary(theme, &format!("{}. {t}", i + 1))),
                    )
                    .into_any_element(),
                file_drop(theme, self.flow.clone()),
            ]
        };
        let footer = vec![
            button("back", "Back", false, theme)
                .on_click(self.act(|f, cx| f.set_step(Step::Choose, cx)))
                .into_any_element(),
            spacer(),
            self.target_picker(theme, cx),
            button("cancel", "Cancel", false, theme)
                .on_click(Self::close())
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn safari_granted(&self, theme: &Theme, cx: &mut Cx) -> Vec<AnyElement> {
        let cookies = self.flow.read(cx).safari_cookies;
        vec![
            title(theme, "Import from Safari", Some("Bay can read Safari directly. Bring your bookmarks, history, Reading List, open tabs and sign-ins into Bay."), false),
            div().flex().items_center().gap(px(12.)).mb(px(18.))
                .when_some(self.flow.read(cx).source.as_ref().filter(|s| s.icon_path.is_some()), |d, source| d.child(source_picture(theme, Some(source), 40.)))
                .child(div().flex_1().flex().flex_col()
                    .child(div().text_size(px(13.)).font_weight(gpui::FontWeight::SEMIBOLD).child("Bookmarks, history, Reading List and tabs"))
                    .child(secondary(theme, "Full Disk Access is granted.").mt(px(1.)))
                    .child(div().mt(px(8.)).child(labelled_checkbox(theme, "safari-cookies".into(), "Cookies (stay signed in)", cookies)
                        .on_click(self.act(|f, cx| { f.safari_cookies = !f.safari_cookies; cx.notify(); })))))
                .child(button("safari-direct", "Import from Safari", true, theme).on_click(self.act(|f, cx| f.safari(None, cx))))
                .into_any_element(),
            div().text_size(px(12.)).font_weight(gpui::FontWeight::SEMIBOLD).text_color(color(&theme.text_secondary)).mb(px(8.))
                .child("Passwords and payment cards can't be read directly — import them from an export file:").into_any_element(),
            file_drop(theme, self.flow.clone()),
        ]
    }

    fn access(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let name = self
            .flow
            .read(cx)
            .source
            .as_ref()
            .map_or_else(String::new, |s| s.name.clone());
        let content = vec![
            title(
                theme,
                &format!("Give Bay access to {name}"),
                Some(&format!(
                    "macOS protects {name}'s data from other apps. To import your bookmarks, history, tabs, passwords and cookies, Bay needs Full Disk Access."
                )),
                false,
            ),
            settings_steps(
                theme,
                &[
                    "Click “Open Full Disk Access Settings” below",
                    "Turn on Bay in the list",
                    "Come back here: we'll continue automatically",
                ],
                "Open Full Disk Access Settings",
                "disk",
                button("safari-check", "Check Again", false, theme)
                    .on_click(self.act(|f, cx| f.recheck_access(cx))),
            ),
        ];
        let footer = vec![
            button("back", "Back", false, theme)
                .on_click(self.act(|f, cx| f.set_step(Step::Choose, cx)))
                .into_any_element(),
            spacer(),
            button("cancel", "Cancel", false, theme)
                .on_click(Self::close())
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn dia(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        if flow.source.is_none() {
            return (Vec::new(), Some(Vec::new()));
        }
        let (status, asking) = (flow.dia_status, flow.unlocking);
        let content = match status {
            DiaStatus::Checking | DiaStatus::Reading => vec![title(theme, "Reading Dia's tabs", Some("Asking Dia for its profiles, open tabs and pinned tabs..."), true)],
            DiaStatus::NotInstalled => vec![title(theme, "Dia isn't installed", Some("Install Dia and open it to import its tabs into Bay."), false)],
            DiaStatus::NotRunning => vec![
                title(theme, "Open Dia to import its tabs", Some("Bay asks Dia for its tabs, so Dia has to be running. Open it and this continues on its own."), false),
                div().flex().items_center().gap(px(10.))
                    .child(button("dia-open", "Open Dia", true, theme).on_click(self.act(|f, cx| f.open_dia(cx))))
                    .child(button("dia-check", "Check Again", false, theme).on_click(self.act(|f, cx| f.refresh_dia(cx))))
                    .into_any_element(),
            ],
            DiaStatus::NotDetermined => vec![
                title(theme, "Allow Bay to read Dia's tabs", Some("Dia shares its tabs through AppleScript, and macOS asks you before an app can use it."), false),
                div().mt(px(10.)).flex().flex_col().items_center().gap(px(14.))
                    .child(handoff(theme, flow.source.as_ref(), "square.on.square"))
                    .child(centered(theme, "When you continue, macOS asks whether “Bay” may control “Dia”. Click Allow, and Bay asks Dia for its profiles, open tabs and pinned tabs. It only reads them: nothing in Dia changes.", 13., true).max_w(px(440.)))
                    .child(centered(theme, DIA_NOT_SHARED, 12., false).max_w(px(440.)))
                    .into_any_element(),
            ],
            DiaStatus::Denied => vec![
                title(theme, "Bay can't read Dia's tabs", Some("macOS doesn't allow Bay to control Dia. You can allow it in System Settings › Privacy & Security › Automation."), false),
                settings_steps(theme, &["Click “Open Automation Settings” below", "Under Bay, turn on Dia", "Come back here: we'll continue automatically"], "Open Automation Settings", "automation",
                    button("dia-check", "Check Again", false, theme).on_click(self.act(|f, cx| f.refresh_dia(cx)))),
            ],
            DiaStatus::Granted => vec![
                title(theme, "Import tabs from Dia", Some(DIA_NOT_SHARED), false),
                div().flex().child(button("dia-again", "Try Again", false, theme).on_click(self.act(|f, cx| f.refresh_dia(cx)))).into_any_element(),
            ],
        };
        let mut footer = vec![
            button("back", "Back", false, theme)
                .on_click(self.act(|f, cx| f.set_step(Step::Choose, cx)))
                .into_any_element(),
            spacer(),
            self.target_picker(theme, cx),
            button("cancel", "Cancel", false, theme)
                .on_click(Self::close())
                .into_any_element(),
        ];
        if status == DiaStatus::NotDetermined {
            footer.push(
                primary(
                    theme,
                    "dia-allow",
                    if asking {
                        "Waiting for macOS..."
                    } else {
                        "Continue"
                    },
                    asking,
                )
                .when(!asking, |d| d.on_click(self.act(|f, cx| f.dia(cx))))
                .into_any_element(),
            );
        }
        (content, Some(footer))
    }

    fn progress(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        let name = if flow.is_dia_tabs() {
            "Dia".to_owned()
        } else {
            flow.source
                .as_ref()
                .map_or_else(|| "file".to_owned(), |s| s.name.clone())
        };
        let subtitle = if flow.preparing > 1 {
            format!("Preparing {} profiles", flow.preparing)
        } else {
            "Preparing your profile".to_owned()
        };
        let rows = KINDS
            .iter()
            .filter_map(|(kind, title, _)| {
                let status = flow.status.iter().find(|(k, _)| k == kind)?.1;
                Some((*kind, *title, status))
            })
            .enumerate()
            .map(|(index, (kind, title, status))| category_row(theme, kind, title, status, index));
        let content = vec![
            title(
                theme,
                &format!("Importing from {name}"),
                Some(&subtitle),
                true,
            ),
            secondary(theme, "Hold on while we fetch your data...")
                .mb(px(12.))
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(rows)
                .into_any_element(),
        ];
        let footer = vec![
            spacer(),
            button("cancel", "Cancel", false, theme)
                .on_click(Self::close())
                .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn primary_password(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        self.password.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_metrics(16., 0., cx);
            field.set_selection_color(color(&theme.selection).into(), cx);
        });
        let focus = self.password.focus_handle(cx);
        let flow = self.flow.read(cx);
        let Some(source) = flow.source.clone() else {
            return (Vec::new(), Some(Vec::new()));
        };
        let content = vec![
            title(
                theme,
                &format!("Enter {}'s primary password", source.name),
                Some(&format!(
                    "Everything else from {} is in Bay. Its saved passwords are locked with the primary password you set in {}.",
                    flow.locked
                        .iter()
                        .map(|p| p.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    source.name
                )),
                false,
            ),
            div()
                .mt(px(10.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.))
                .child(handoff(theme, Some(&source), "lock.fill"))
                .child(
                    div()
                        .w(px(280.))
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(5.))
                        .bg(color(form_colors(theme.dark).field))
                        .border(px(1.))
                        .border_color(color(form_colors(theme.dark).field_border))
                        .flex()
                        .items_center()
                        .text_size(px(13.))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                            window.focus(&focus, cx)
                        })
                        .child(self.password.clone()),
                )
                .child(centered(
                    theme,
                    "It's used once, to open the passwords on this computer, and isn't kept.",
                    12.,
                    false,
                ))
                .into_any_element(),
        ];
        let footer = vec![
            spacer(),
            button("skip", "Skip Passwords", false, theme)
                .on_click(self.act(|f, cx| f.set_step(Step::Done, cx)))
                .into_any_element(),
            primary(
                theme,
                "import",
                if flow.unlocking {
                    "Importing..."
                } else {
                    "Import Passwords"
                },
                flow.unlocking || self.password.read(cx).text().is_empty(),
            )
            .on_click({
                let flow = self.flow.clone();
                let password = self.password.clone();
                move |_, _, cx| {
                    let text = password.read(cx).text().to_owned();
                    flow.update(cx, |f, cx| f.unlock_primary(&text, cx));
                }
            })
            .into_any_element(),
        ];
        (content, Some(footer))
    }

    fn done(&self, theme: &Theme, cx: &mut Cx) -> Screen {
        let flow = self.flow.read(cx);
        let failed = !flow.failures.is_empty();
        let summary = flow.counts.summary();
        let notes = (!flow.notes.is_empty()).then(|| {
            div()
                .mt(px(10.))
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(color(&theme.text_tertiary))
                .when(!failed, |d| d.text_center())
                .child(SharedString::from(flow.notes.join(" ")))
        });
        let content = if failed {
            let mut items = vec![
                title(
                    theme,
                    if summary.is_empty() {
                        "Import failed"
                    } else {
                        "Partially imported"
                    },
                    Some("Only some of your data imported. Please try again!"),
                    false,
                ),
                div()
                    .mb(px(6.))
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Some import steps failed:")
                    .into_any_element(),
            ];
            items.extend(
                logic::failure_lines(&flow.failures)
                    .into_iter()
                    .map(|line| {
                        div()
                            .mb(px(3.))
                            .text_size(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(line))
                            .into_any_element()
                    }),
            );
            if !summary.is_empty() {
                items.push(
                    secondary(theme, &format!("Imported {}.", summary.join(", ")))
                        .mt(px(12.))
                        .into_any_element(),
                );
            }
            items.extend(notes.map(IntoElement::into_any_element));
            items.push(
                div()
                    .mt(px(12.))
                    .text_size(px(12.))
                    .text_color(color(&theme.text_tertiary))
                    .child("You can retry the import later from the app menu.")
                    .into_any_element(),
            );
            items
        } else {
            vec![
                div()
                    .mt(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .child(success_mark())
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("You're all set"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(color(&theme.text_secondary))
                            .text_center()
                            .child(SharedString::from(if summary.is_empty() {
                                "There was nothing new to import.".to_owned()
                            } else {
                                format!("Imported {}.", summary.join(", "))
                            })),
                    )
                    .children(notes)
                    .into_any_element(),
            ]
        };
        let mut footer = vec![spacer()];
        if failed {
            footer.push(
                button("again", "Try Again", false, theme)
                    .on_click(self.act(|f, cx| f.set_step(Step::Choose, cx)))
                    .into_any_element(),
            );
        }
        footer.push(
            primary(
                theme,
                "finish",
                if failed {
                    "Continue"
                } else {
                    "Finish importing"
                },
                false,
            )
            .on_click(Self::close())
            .into_any_element(),
        );
        (content, Some(footer))
    }
}

// MARK: Pieces (ui.tsx)

fn spacer() -> AnyElement {
    div().flex_1().into_any_element()
}

fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id)
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.5))
        .bg(color(if primary { form.accent } else { form.control }))
        .when(!primary, |d| {
            d.border(px(1.))
                .border_color(color(form.control_border))
                .hover(|s| s.bg(color(form.control_hover)))
        })
        .active(move |s| {
            s.bg(color(if primary {
                "#0060D0"
            } else {
                form.control_pressed
            }))
        })
        .text_size(px(13.))
        .text_color(if primary {
            gpui::white().into()
        } else {
            color(&theme.text_primary)
        })
        .role(gpui::Role::Button)
        .child(SharedString::from(title.to_owned()))
}

fn primary(
    theme: &Theme,
    id: &'static str,
    title: &str,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    button(id, title, true, theme).when(disabled, |d| d.opacity(0.45))
}

fn secondary(theme: &Theme, text: &str) -> gpui::Div {
    div()
        .text_size(px(12.))
        .line_height(gpui::relative(1.2))
        .text_color(color(&theme.text_secondary))
        .child(SharedString::from(text.to_owned()))
}

fn centered(theme: &Theme, text: &str, size: f32, primary: bool) -> gpui::Div {
    div()
        .max_w(px(420.))
        .text_center()
        .text_size(px(size))
        .line_height(px(size + 5.))
        .text_color(color(if primary {
            &theme.text_primary
        } else {
            &theme.text_secondary
        }))
        .child(SharedString::from(text.to_owned()))
}

fn title(theme: &Theme, title: &str, subtitle: Option<&str>, spinning: bool) -> AnyElement {
    div()
        .mb(px(20.))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(22.))
                .font_weight(gpui::FontWeight::BOLD)
                .child(SharedString::from(title.to_owned())),
        )
        .when_some(subtitle, |d, subtitle| {
            d.child(
                div()
                    .mt(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(spinning, |d| d.child(spinner(theme, 14.)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(subtitle.to_owned())),
                    ),
            )
        })
        .into_any_element()
}

fn note(theme: &Theme, text: &str) -> AnyElement {
    div()
        .mt(px(20.))
        .text_center()
        .text_size(px(13.))
        .text_color(color(&theme.text_secondary))
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

fn error_text(text: &str) -> AnyElement {
    div()
        .mt(px(12.))
        .text_size(px(12.))
        .text_color(color("#FF9F0A"))
        .child(SharedString::from(text.to_owned()))
        .into_any_element()
}

/// The activity indicator: eight dots round a circle, each brightening in turn.
pub fn spinner(theme: &Theme, size: f32) -> gpui::Div {
    let tint = color(&theme.text_secondary);
    let dot = (size / 5.).max(2.);
    let radius = (size - dot) / 2.;
    div()
        .relative()
        .size(px(size))
        .flex_none()
        .children((0..8).map(move |i| {
            let angle = i as f32 / 8. * std::f32::consts::TAU;
            div()
                .absolute()
                .left(px(radius + radius * angle.sin()))
                .top(px(radius - radius * angle.cos()))
                .size(px(dot))
                .rounded(px(dot / 2.))
                .bg(tint)
                .with_animation(
                    ("spinner-dot", i as usize),
                    gpui::Animation::new(Duration::from_millis(800)).repeat(),
                    move |d, t| {
                        let behind = (t - i as f32 / 8.).rem_euclid(1.);
                        d.opacity(0.25 + 0.75 * (1. - behind))
                    },
                )
        }))
}

fn source_picture(theme: &Theme, source: Option<&BrowserSource>, size: f32) -> AnyElement {
    if let Some(path) = source
        .and_then(|s| s.icon_path.as_deref())
        .filter(|p| std::path::Path::new(p).is_file())
    {
        return img(std::path::PathBuf::from(path))
            .size(px(size))
            .into_any_element();
    }
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new("globe")
                .size((size * 0.7).round())
                .color(color(&theme.icon)),
        )
        .into_any_element()
}

/// The browser hands data to the keychain or to AppleScript.
fn handoff(theme: &Theme, source: Option<&BrowserSource>, symbol: &str) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(16.))
        .child(source_picture(theme, source, 56.))
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("arrow.right")
                        .size(16.)
                        .color(color(&theme.text_tertiary)),
                ),
        )
        .child(
            div()
                .size(px(56.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(symbol).size(30.).color(color(&theme.icon))),
        )
        .into_any_element()
}

fn radio(theme: &Theme, on: bool) -> gpui::Div {
    let form = form_colors(theme.dark);
    div()
        .size(px(16.))
        .rounded(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .bg(color(if on { form.accent } else { form.control }))
        .when(!on, |d| {
            d.border(px(1.)).border_color(color(form.control_border))
        })
        .when(on, |d| {
            d.child(div().size(px(6.)).rounded(px(3.)).bg(gpui::white()))
        })
}

fn browser_row(theme: &Theme, b: &BrowserSource, selected: bool) -> gpui::Stateful<gpui::Div> {
    let form = form_colors(theme.dark);
    let detail = logic::row_detail(b);
    div()
        .id(SharedString::from(format!("browser-{}", b.id)))
        .h(px(52.))
        .rounded(px(10.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .bg(color(&if selected {
            format!("{}26", form.accent)
        } else {
            form.group.to_owned()
        }))
        .when(!selected, |d| d.hover(|d| d.bg(color(form.selected))))
        .border(px(if selected { 1.5 } else { 1. }))
        .border_color(color(if selected {
            form.accent
        } else {
            form.group_border
        }))
        .role(gpui::Role::RadioButton)
        .child(radio(theme, selected))
        .child(source_picture(theme, Some(b), 32.))
        .child(
            div()
                .flex_1()
                .text_size(px(14.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(SharedString::from(b.name.clone())),
        )
        .when(!detail.is_empty(), |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(detail)),
            )
        })
        .when(b.needs_keychain, |d| {
            d.child(
                Icon::new("lock")
                    .size(11.)
                    .color(color(&theme.text_tertiary)),
            )
        })
}

fn labelled_checkbox(
    theme: &Theme,
    id: String,
    label: &str,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id.clone()))
        .flex()
        .items_center()
        .gap(px(6.))
        .role(gpui::Role::CheckBox)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .aria_label(SharedString::from(label.to_owned()))
        .child(crate::pages::checkbox_mark(
            SharedString::from(format!("{id}-box")),
            on,
            theme,
        ))
        .child(
            div()
                .text_size(px(13.))
                .child(SharedString::from(label.to_owned())),
        )
}

fn select_row(
    theme: &Theme,
    id: String,
    on: bool,
    icon: AnyElement,
    title: &str,
    subtitle: Option<&str>,
) -> gpui::Stateful<gpui::Div> {
    let form = form_colors(theme.dark);
    div()
        .id(SharedString::from(id.clone()))
        .min_h(px(48.))
        .rounded(px(10.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .bg(color(form.group))
        .border(px(1.))
        .border_color(color(form.group_border))
        .role(gpui::Role::CheckBox)
        .aria_toggled(if on {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .aria_label(SharedString::from(title.to_owned()))
        .child(crate::pages::checkbox_mark(
            SharedString::from(format!("{id}-box")),
            on,
            theme,
        ))
        .child(icon)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.5))
                        .child(SharedString::from(title.to_owned())),
                )
                .when_some(subtitle, |d, s| {
                    d.child(
                        div()
                            .mt(px(1.))
                            .text_size(px(11.5))
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from(s.to_owned())),
                    )
                }),
        )
}

fn monogram(name: &str, tint: Option<&str>) -> AnyElement {
    let letter = name
        .trim()
        .chars()
        .next()
        .map_or("?".to_owned(), |c| c.to_uppercase().to_string());
    div()
        .size(px(28.))
        .rounded(px(14.))
        .bg(color(tint.unwrap_or("#8E8E93")))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(gpui::white())
        .child(SharedString::from(letter))
        .into_any_element()
}

fn space_icon(tint: Option<&str>, emoji: Option<&str>) -> AnyElement {
    div()
        .size(px(28.))
        .rounded(px(8.))
        .bg(color(tint.unwrap_or("#8E8E93")))
        .flex()
        .items_center()
        .justify_center()
        .map(|d| match emoji {
            Some(e) => d.text_size(px(15.)).child(SharedString::from(e.to_owned())),
            None => d.child(
                Icon::new("square.stack")
                    .size(12.)
                    .color(gpui::white().into()),
            ),
        })
        .into_any_element()
}

fn category_row(
    theme: &Theme,
    kind: &str,
    title: &str,
    status: Status,
    index: usize,
) -> AnyElement {
    let form = form_colors(theme.dark);
    let active = status == Status::Active;
    let pending = status == Status::Pending;
    let trace = format!("import-category-{kind}");
    div()
        .h(px(44.))
        .rounded(px(10.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(12.))
        .bg(color(&if active {
            format!("{}1F", form.accent)
        } else {
            form.group.to_owned()
        }))
        .border(px(1.))
        .border_color(color(&if active {
            format!("{}66", form.accent)
        } else {
            form.group_border.to_owned()
        }))
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new(kind_symbol(kind))
                        .size(13.)
                        .color(color(if pending {
                            &theme.text_tertiary
                        } else {
                            &theme.icon
                        })),
                ),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(13.))
                .text_color(color(if pending {
                    &theme.text_secondary
                } else {
                    &theme.text_primary
                }))
                .child(SharedString::from(title.to_owned())),
        )
        .map(|d| match status {
            Status::Active => d.child(spinner(theme, 16.)),
            Status::Pending => d,
            Status::Done | Status::Failed => d.child(
                div()
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(if status == Status::Done {
                            "checkmark.circle.fill"
                        } else {
                            "exclamationmark.triangle.fill"
                        })
                        .size(15.)
                        .color(color(if status == Status::Done {
                            "#30D158"
                        } else {
                            "#FF9F0A"
                        })),
                    )
                    .with_animation(
                        gpui::ElementId::Name(format!("import-check-{kind}").into()),
                        gpui::Animation::new(Duration::from_millis(900)).with_easing(|t| {
                            bay_runtime::motion::Spring::tension(160., 5.)
                                .progress(f64::from(t) * 0.9) as f32
                        }),
                        |d, t| {
                            crate::motion::probe::sample("import-status", t);
                            d.scale(t)
                        },
                    ),
            ),
        })
        .with_animation(
            gpui::ElementId::Name(format!("import-category-{kind}").into()),
            gpui::Animation::new(Duration::from_millis(index as u64 * 70 + 260)),
            move |d, t| {
                let delay = index as f32 * 70.;
                let progress = ((t * (delay + 260.) - delay) / 260.).clamp(0., 1.);
                let shown = 1. - (1. - progress).powi(3);
                crate::motion::probe::sample(&trace, shown);
                d.opacity(shown).relative().top(px((1. - shown) * 8.))
            },
        )
        .into_any_element()
}

fn success_mark() -> AnyElement {
    div()
        .size(px(60.))
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new("checkmark.circle.fill")
                .size(46.)
                .color(color("#30D158")),
        )
        // Animated's spring (tension 120, friction 5) from 0.4 of its size.
        .with_animation(
            "success-mark",
            gpui::Animation::new(Duration::from_millis(900)).with_easing(|t| {
                bay_runtime::motion::Spring::tension(120., 5.).progress(f64::from(t) * 0.9) as f32
            }),
            |d, t| d.scale(0.4 + 0.6 * t),
        )
        .into_any_element()
}

/// Numbered steps toward a System Settings pane, with its button and Check Again (SettingsSteps). Opening System
/// Settings buttons use the guarded native import adapter.
fn settings_steps(
    theme: &Theme,
    steps: &[&str],
    open_title: &str,
    pane: &'static str,
    check_again: gpui::Stateful<gpui::Div>,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(div().mb(px(16.)).flex().flex_col().gap(px(10.)).children(
            steps.iter().enumerate().map(|(i, t)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(20.))
                            .rounded(px(10.))
                            .bg(color(&theme.row_hover))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(11.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_secondary))
                            .child(SharedString::from((i + 1).to_string())),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .child(SharedString::from((*t).to_owned())),
                    )
            }),
        ))
        .child(
            div()
                .mb(px(18.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    button("open-settings", open_title, true, theme).on_click(move |_, _, _| {
                        crate::platform::services::call(
                            "import.settings",
                            &serde_json::json!({"pane": pane}),
                            |_| {},
                        );
                    }),
                )
                .child(check_again),
        )
        .into_any_element()
}

/// Where Safari's export goes (FileDrop).
fn file_drop(theme: &Theme, flow: Entity<ImportFlow>) -> AnyElement {
    let form = form_colors(theme.dark);
    let drop_flow = flow.clone();
    div()
        .id("safari-file-drop")
        .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| {
            s.border_color(color(form.accent))
                .bg(color(&format!("{}1A", form.accent)))
        })
        .on_drop(move |paths: &gpui::ExternalPaths, _, cx| {
            if let Some(path) = paths.paths().first() {
                drop_flow.update(cx, |f, cx| {
                    f.safari(Some(path.to_string_lossy().into_owned()), cx)
                });
            }
        })
        .h(px(130.))
        .rounded(px(12.))
        .border(px(1.5))
        .border_dashed()
        .border_color(color(if theme.dark {
            "rgba(255,255,255,0.25)"
        } else {
            "rgba(0,0,0,0.2)"
        }))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(10.))
        .child(
            div()
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("doc.zipper")
                        .size(24.)
                        .color(color(&theme.text_secondary)),
                ),
        )
        .child(secondary(theme, "Choose .zip file or drag it here").text_size(px(13.)))
        .child(
            button("choose-zip", "Choose .zip file", false, theme).on_click(move |_, _, cx| {
                flow.update(cx, |f, cx| f.choose_safari(cx));
            }),
        )
        .w(relative(1.))
        .into_any_element()
}
