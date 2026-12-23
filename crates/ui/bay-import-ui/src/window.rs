//! The import window's screens: each step's content over a bar of its buttons. Return presses the step's main button
//! and Escape its way out, wherever the keyboard is but on a control of its own.

use std::rc::Rc;
use std::time::Duration;

use bay_host::HostExt;
use bay_runtime::import_flow::{
    self as logic, BrowserSource, DIA_NOT_SHARED, DiaStatus, KINDS, Status, Step, kind_symbol,
    plural,
};
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, Checkbox, Field, Notice, Row, Select, Spinner, group, ink,
    letter_tile, style_field, text,
};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnimationExt, AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};

use bay_parts::import::ImportFlow;

/// The strip along the top that moves the window.
const DRAG_BAR: f32 = 40.;
/// A profile's or a space's picture, and a browser's where it hands its data over.
const PICTURE: f32 = 28.;
const HANDOFF: f32 = 56.;
/// The widest a centered message gets.
const MESSAGE: f32 = 420.;
/// How much later each row of the progress list comes in than the one over it, in seconds.
const STAGGER: f64 = motion::HOVER / 2.;

/// What a button does, for its click and its key.
type Press = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct ImportWindow {
    _closed: gpui::Subscription,
    pub flow: Entity<ImportFlow>,
    password: Entity<TextInput>,
    last_step: Option<Step>,
    pub scroll: gpui::ScrollHandle,
    /// The window itself, which has the keyboard until Tab gives it to a control.
    focus: FocusHandle,
    /// What Return does, while the main button can be pressed.
    main: Option<Press>,
    /// What Escape does.
    leave: Press,
}

type Cx<'a> = Context<'a, ImportWindow>;

/// One step: its content, its bar of buttons, and what Return and Escape do in it.
struct Screen {
    content: Vec<AnyElement>,
    footer: Vec<AnyElement>,
    main: Option<Press>,
    leave: Press,
}

impl Screen {
    /// A step with no main button, which Escape closes.
    fn new(content: Vec<AnyElement>, footer: Vec<AnyElement>) -> Self {
        Self {
            content,
            footer,
            main: None,
            leave: close(),
        }
    }

    fn main(mut self, main: Option<Press>) -> Self {
        self.main = main;
        self
    }

    fn leave(mut self, leave: Press) -> Self {
        self.leave = leave;
        self
    }
}

/// A profile or a space to bring along.
struct Choice {
    id: String,
    title: String,
    detail: Option<String>,
    on: bool,
    picture: Div,
}

impl ImportWindow {
    pub(super) fn password_length(&self, cx: &App) -> usize {
        self.password.read(cx).text().chars().count()
    }

    pub fn new(flow: Entity<ImportFlow>, window: &mut Window, cx: &mut Cx) -> Self {
        cx.observe(&flow, |_, _, cx| cx.notify()).detach();
        let host = flow.read(cx).host.clone();
        host.observe(cx).detach();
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
        // A button that goes away with the keyboard on it leaves the keyboard to the window.
        cx.on_focus_lost(window, |this, window, cx| window.focus(&this.focus, cx))
            .detach();
        let close_flow = flow.clone();
        let id = window.window_handle().window_id();
        let closed = bay_platform::on_auxiliary_window_closed(window, cx, move |cx| {
            close_flow.update(cx, |f, _| f.cancel());
            super::closed(id, cx);
        });
        let password = cx.new(|cx| {
            let mut field = TextInput::new("Primary password", cx);
            field.set_masked(true, cx);
            field.set_accessibility_label("Primary password", cx);
            field
        });
        cx.observe(&password, |_, _, cx| cx.notify()).detach();
        Self {
            _closed: closed,
            flow,
            password,
            last_step: None,
            scroll: gpui::ScrollHandle::new(),
            focus: cx.focus_handle(),
            main: None,
            leave: close(),
        }
    }

    fn theme(&self, window: &Window, cx: &App) -> Theme {
        let look = bay_theme::LookInputs {
            contrast: bay_platform::a11y::increase_contrast(),
            app_dark: matches!(
                window.appearance(),
                gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
            ),
            ..Default::default()
        };
        bay_theme::theme_for(&bay_theme::theme_key(
            self.flow.read(cx).host.store(cx),
            None,
            None,
            &look,
        ))
    }

    /// A button's press that runs `f` on the flow.
    fn press(&self, f: impl Fn(&mut ImportFlow, &mut Context<ImportFlow>) + 'static) -> Press {
        let flow = self.flow.clone();
        Rc::new(move |_, cx| flow.update(cx, |flow, cx| f(flow, cx)))
    }

    /// A row's or a checkbox's click that runs `f` on the flow. The pointer leaves the keyboard with the window, so
    /// Return goes on to the main button.
    fn pick(
        &self,
        f: impl Fn(&mut ImportFlow, &mut Context<ImportFlow>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        let (flow, focus) = (self.flow.clone(), self.focus.clone());
        move |event, window, cx| {
            if !event.is_keyboard() {
                window.focus(&focus, cx);
            }
            flow.update(cx, |flow, cx| f(flow, cx));
        }
    }

    fn step_to(&self, step: Step) -> Press {
        self.press(move |f, cx| f.set_step(step, cx))
    }

    /// Return and Escape. A row, checkbox or button that has the keyboard answers Return itself.
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        if event.is_held || event.keystroke.modifiers.modified() {
            return;
        }
        let press = match event.keystroke.key.as_str() {
            "enter"
                if self.focus.is_focused(window)
                    || self.password.focus_handle(cx).is_focused(window) =>
            {
                self.main.clone()
            }
            "escape" => Some(self.leave.clone()),
            _ => None,
        };
        if let Some(press) = press {
            cx.stop_propagation();
            press(window, cx);
        }
    }
}

impl Render for ImportWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let theme = self.theme(window, cx);
        bay_widgets::theme_tooltips(&theme, window, cx);
        let roles = theme.roles(Ground::Page);
        let step = self.flow.read(cx).step;
        style_field(&self.password, &roles, cx);
        if self.last_step != Some(step) {
            self.password.update(cx, |p, cx| p.set_text("", cx));
            if step == Step::PrimaryPassword {
                window.focus(&self.password.focus_handle(cx), cx);
            } else {
                window.focus(&self.focus, cx);
            }
            self.last_step = Some(step);
        }
        let screen = match step {
            Step::Loading => Screen::new(
                vec![Notice::loading("Looking for other browsers", &roles).into_any_element()],
                vec![spacer(), cancel(&roles)],
            ),
            Step::Choose => self.choose(&roles, cx),
            Step::Profiles => self.profiles(&roles, cx),
            Step::Unlock => self.unlock(&roles, cx),
            Step::Safari => self.safari(&roles, cx),
            Step::Access => self.access(&roles, cx),
            Step::Dia => self.dia(&roles, cx),
            Step::Progress => self.progress(&roles, cx),
            Step::PrimaryPassword => self.primary_password(&roles, cx),
            Step::Done => self.done(&roles, cx),
        };
        self.main = screen.main;
        self.leave = screen.leave;
        let flow = self.flow.read(cx);
        let problem = flow
            .error
            .clone()
            .filter(|_| match step {
                // These say it in their own place.
                Step::Done | Step::PrimaryPassword => false,
                Step::Choose => !flow.browsers.is_empty(),
                _ => true,
            })
            .map(|problem| {
                text(TextRole::Body, roles.problem, problem)
                    .id("import-problem")
                    .role(gpui::Role::Alert)
                    .mt(px(space::ROW))
            });
        let caption_buttons = bay_platform::caption::render_buttons(
            "import",
            &theme,
            f32::from(window.viewport_size().width),
            DRAG_BAR,
            DRAG_BAR / 2.,
            0.,
            false,
            window,
            |window, _| window.remove_window(),
        );
        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_key_down(bay_platform::a11y::tab_navigation)
            .flex()
            .flex_col()
            .line_height(px(TextRole::Body.line()))
            .bg(color(theme.page_color()))
            .text_color(ink(roles.text))
            .child(
                div()
                    .id("import-step")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(space::WIDE))
                    .pt(px(DRAG_BAR + space::LABEL))
                    .pb(px(space::GROUP))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .children(screen.content)
                            .children(problem),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(space::GROUP))
                    .py(px(space::ROW))
                    .flex()
                    .items_center()
                    .gap(px(space::SMALL))
                    .border_t(px(1.))
                    .border_color(ink(roles.separator))
                    .children(screen.footer),
            )
            .child(
                div()
                    .id("import-drag-bar")
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(DRAG_BAR))
                    .on_mouse_down(gpui::MouseButton::Left, |event, window, _| {
                        if event.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        bay_platform::caption::on_titlebar_right_click,
                    ),
            )
            .children(caption_buttons)
    }
}

impl ImportWindow {
    /// The space the first profile's data goes into, when there's more than one.
    fn target_picker(&self, roles: &Roles, cx: &App) -> Option<AnyElement> {
        let flow = self.flow.read(cx);
        let b = flow.host.store(cx);
        let spaces: Vec<(String, String)> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id).map(|s| (id.clone(), s.name.clone())))
            .collect();
        if spaces.len() < 2 {
            return None;
        }
        let current = spaces
            .iter()
            .find(|(id, _)| *id == flow.target)
            .map_or_else(String::new, |(_, n)| n.clone());
        let target = flow.target.clone();
        let flow = self.flow.clone();
        let select = Select::new("import-target", "Import into", current, roles)
            .size(ButtonSize::Large)
            .on_click(move |_, window, cx| {
                let items: Vec<MenuItem> = spaces
                    .iter()
                    .map(|(id, name)| {
                        MenuItem::action(id.clone(), name.clone()).checked(*id == target)
                    })
                    .collect();
                let step = flow.read(cx).step;
                let flow = flow.downgrade();
                bay_platform::menus::show(window, items, cx, move |answer, cx| {
                    if let Ok(Some(id)) = answer {
                        let _ = flow.update(cx, |f, cx| {
                            if f.step == step && f.host.store(cx).spaces.contains_key(&id) {
                                f.set_target(&id, cx);
                            }
                        });
                    }
                });
            });
        Some(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .child(
                    text(TextRole::Body, roles.text_second, "Import into")
                        .flex_none()
                        .whitespace_nowrap(),
                )
                .child(select)
                .into_any_element(),
        )
    }

    fn choose(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let mut content = vec![heading(
            roles,
            "Import from another browser",
            "Import once and stay in your flow. Your tabs, passwords, bookmarks and history come with you, and you stay signed in.",
            false,
        )];
        if flow.browsers.is_empty() {
            let notice = match &flow.error {
                Some(problem) => Notice::error(problem.clone(), roles),
                None => Notice::empty("globe", "No other browsers found", roles).detail(
                    "There’s nothing to import on this device. You can still open a bookmarks HTML file.",
                ),
            };
            content.push(notice.into_any_element());
        } else {
            let rows = flow.browsers.iter().map(|b| {
                let chosen = flow.source.as_ref().is_some_and(|s| s.id == b.id);
                self.browser_row(roles, b, chosen)
            });
            content.push(
                group(roles, rows)
                    .id("import-browsers")
                    .role(gpui::Role::RadioGroup)
                    .aria_label("Browser")
                    .into_any_element(),
            );
        }
        if let Some(s) = flow
            .source
            .as_ref()
            .filter(|s| !s.requires_export && !s.needs_full_disk_access)
        {
            let boxes = logic::offered_kinds(s).into_iter().map(|(kind, label)| {
                Checkbox::new(
                    SharedString::from(format!("kind-{kind}")),
                    label,
                    flow.kinds.contains(kind),
                    roles,
                )
                .on_click(self.pick(move |f, cx| f.toggle_kind(kind, cx)))
            });
            content.push(
                div()
                    .mt(px(space::GROUP))
                    .flex()
                    .flex_col()
                    .gap(px(space::ITEM))
                    .child(text(TextRole::Section, roles.text, "What to import"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(space::GROUP))
                            .gap_y(px(space::ITEM))
                            .children(boxes),
                    )
                    .children(
                        logic::choose_note(s, &flow.kinds)
                            .map(|note| text(TextRole::Support, roles.text_second, note)),
                    )
                    .into_any_element(),
            );
        }
        let ready = flow.source.as_ref().is_some_and(|s| {
            s.requires_export || s.needs_full_disk_access || !flow.kinds.is_empty()
        });
        let (next, main) = main_button(
            roles,
            "continue",
            "Continue",
            ready,
            self.press(|f, cx| f.next(cx)),
        );
        let html = button(
            roles,
            "html",
            "Bookmarks HTML File…",
            ButtonKind::Normal,
            Rc::new({
                let flow = self.flow.clone();
                move |window, cx| flow.update(cx, |f, cx| f.choose_html(window, cx))
            }),
        );
        let mut footer = vec![html.into_any_element(), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.extend([cancel(roles), next.into_any_element()]);
        Screen::new(content, footer).main(main)
    }

    fn browser_row(&self, roles: &Roles, b: &BrowserSource, chosen: bool) -> AnyElement {
        let detail = logic::row_detail(b);
        let id = b.id.clone();
        let about = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(space::SMALL))
            .when(!detail.is_empty(), |d| {
                d.child(text(TextRole::Support, roles.text_second, detail.clone()))
            })
            .when(b.needs_keychain, |d| {
                d.child(
                    Icon::new("lock")
                        .size(TextRole::Badge.size())
                        .color(ink(roles.icon)),
                )
            });
        Row::new(b.name.clone(), roles)
            .icon(source_picture(roles, Some(b), space::WIDE))
            .control(about)
            .when(!detail.is_empty(), |row| row.status(detail))
            .choice(chosen)
            .on_click(
                SharedString::from(format!("browser-{}", b.id)),
                self.pick(move |f, cx| f.choose(&id, cx)),
            )
            .into_any_element()
    }

    /// A row that's ticked to come along.
    fn choice_row(
        &self,
        roles: &Roles,
        choice: Choice,
        toggle: impl Fn(&mut ImportFlow, &mut Context<ImportFlow>) + 'static,
    ) -> AnyElement {
        Row::new(choice.title, roles)
            .icon(choice.picture)
            .when_some(choice.detail, |row, detail| {
                row.detail(SharedString::from(detail))
            })
            .check(choice.on)
            .on_click(SharedString::from(choice.id), self.pick(toggle))
            .into_any_element()
    }

    fn profiles(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = &flow.source else {
            return Screen::new(Vec::new(), Vec::new());
        };
        let arc = source.is_arc();
        let (title, about, more) = if arc {
            (
                "Select spaces to import",
                "We’ll import your Arc spaces, tabs and folders to Bay.",
                "Customize which spaces to bring over to Bay. Each space becomes a space in Bay.",
            )
        } else {
            (
                if source.is_dia_tabs() {
                    "Choose Dia profiles"
                } else {
                    "Choose profiles to import"
                },
                if source.is_dia_tabs() {
                    "Select the profiles whose tabs you want to bring over."
                } else {
                    "Select the profiles you want to import."
                },
                "The first profile goes into your selected space. The others become new spaces.",
            )
        };
        let rows: Vec<AnyElement> = if arc {
            source
                .all_spaces()
                .into_iter()
                .map(|(s, _)| {
                    let choice = Choice {
                        id: format!("space-{}", s.id),
                        detail: Some(format!(
                            "{} · {}",
                            plural(s.pinned_count as usize, "pinned tab"),
                            plural(s.tab_count as usize, "tab")
                        )),
                        on: flow.spaces.contains(&s.id),
                        picture: space_picture(roles, s.color.as_deref(), s.emoji.as_deref()),
                        title: if s.name.is_empty() {
                            "Space".to_owned()
                        } else {
                            s.name
                        },
                    };
                    let id = s.id;
                    self.choice_row(roles, choice, move |f, cx| f.toggle_space(&id, cx))
                })
                .collect()
        } else {
            source
                .profiles
                .iter()
                .map(|p| {
                    let choice = Choice {
                        id: format!("profile-{}", p.id),
                        title: p.name.clone(),
                        detail: p
                            .email
                            .clone()
                            .or_else(|| p.is_default.then(|| "Default profile".to_owned())),
                        on: flow.source_profiles.contains(&p.id),
                        picture: profile_picture(roles, &p.name, p.color.as_deref()),
                    };
                    let id = p.id.clone();
                    self.choice_row(roles, choice, move |f, cx| f.toggle_profile(&id, cx))
                })
                .collect()
        };
        let content = vec![
            heading(roles, title, about, false),
            text(TextRole::Support, roles.text_second, more)
                .mb(px(space::ITEM))
                .into_any_element(),
            group(roles, rows).into_any_element(),
        ];
        let ready = if arc {
            !flow.spaces.is_empty()
        } else {
            !flow.source_profiles.is_empty()
        };
        let (next, main) = main_button(
            roles,
            "continue",
            "Continue",
            ready,
            self.press(|f, cx| f.next(cx)),
        );
        let back = self.step_to(Step::Choose);
        let mut footer = vec![back_button(roles, &back), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.push(next.into_any_element());
        Screen::new(content, footer).main(main).leave(back)
    }

    fn unlock(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = &flow.source else {
            return Screen::new(Vec::new(), Vec::new());
        };
        let name = &source.name;
        let (why, what) = if cfg!(target_os = "macos") {
            (
                if flow.source_profiles.len() > 1 {
                    "Some data is encrypted, so macOS will ask for your computer password once for each selected profile."
                } else {
                    "Some data is encrypted, so macOS will ask for your computer password to bring it securely into Bay."
                }
                .to_owned(),
                format!(
                    "macOS may ask whether Bay can use “{name} Safe Storage” from your keychain: it’s the key {name} encrypts passwords, cookies and cards with. Click Allow. Your data stays on this Mac."
                ),
            )
        } else {
            (
                format!(
                    "Some data is encrypted. Bay opens it with the key {name} keeps on this device."
                ),
                "Your system may ask for your password first. Your data stays on this device."
                    .to_owned(),
            )
        };
        let content = vec![
            heading(
                roles,
                "Unlock your data for import",
                "Bay can securely import logins, cookies and cards from your previous browser, so you stay signed in and don’t have to enter your passwords again.",
                false,
            ),
            div()
                .mt(px(space::ITEM))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::BLOCK))
                .child(handoff(roles, Some(source), "lock.fill"))
                .child(centered(text(TextRole::Body, roles.text, why)))
                .child(centered(text(TextRole::Support, roles.text_second, what)))
                .into_any_element(),
        ];
        let back = self.step_to(if source.profiles.len() > 1 || source.is_arc() {
            Step::Profiles
        } else {
            Step::Choose
        });
        let (next, main) = main_button(
            roles,
            "continue",
            "Continue",
            true,
            self.press(|f, cx| f.unlock(cx)),
        );
        let skip = button(
            roles,
            "skip",
            "Skip Encrypted Data",
            ButtonKind::Normal,
            self.press(|f, cx| f.skip_encrypted(cx)),
        );
        let footer = vec![
            back_button(roles, &back),
            spacer(),
            skip.into_any_element(),
            next.busy(flow.unlocking).into_any_element(),
        ];
        Screen::new(content, footer)
            .main(main.filter(|_| !flow.unlocking))
            .leave(back)
    }

    fn safari(&self, roles: &Roles, cx: &App) -> Screen {
        let (content, main) = if self.flow.read(cx).full_disk_access {
            self.safari_granted(roles, cx)
        } else {
            let (steps, main) = self.disk_access_steps(roles);
            let content = vec![
                heading(
                    roles,
                    "Give Bay access to Safari",
                    "To import Safari’s bookmarks, history and tabs directly, Bay needs Full Disk Access.",
                    false,
                ),
                steps,
                text(
                    TextRole::Section,
                    roles.text,
                    "Or import everything, passwords included, from an export file",
                )
                .mb(px(space::SMALL))
                .into_any_element(),
                numbered(
                    roles,
                    &[
                        "Open Safari",
                        "Choose File › Export Browsing Data to File",
                        "Bring the .zip file here",
                    ],
                )
                .mb(px(space::ROW))
                .into_any_element(),
                self.file_drop(roles),
            ];
            (content, main)
        };
        let back = self.step_to(Step::Choose);
        let mut footer = vec![back_button(roles, &back), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.push(cancel(roles));
        Screen::new(content, footer).main(main).leave(back)
    }

    fn safari_granted(&self, roles: &Roles, cx: &App) -> (Vec<AnyElement>, Option<Press>) {
        let flow = self.flow.read(cx);
        let (direct, main) = main_button(
            roles,
            "safari-direct",
            "Import from Safari",
            true,
            self.press(|f, cx| f.safari(None, cx)),
        );
        let picture = flow
            .source
            .as_ref()
            .filter(|s| s.icon_path.is_some())
            .map(|source| source_picture(roles, Some(source), space::WIDE));
        let data = Row::new("Bookmarks, history, Reading List and tabs", roles)
            .detail("Full Disk Access is on.")
            .when_some(picture, Row::icon)
            .control(direct);
        let cookies = Checkbox::new(
            "safari-cookies",
            "Cookies (stay signed in)",
            flow.safari_cookies,
            roles,
        )
        .on_click(self.pick(|f, cx| {
            f.safari_cookies = !f.safari_cookies;
            cx.notify();
        }));
        let content = vec![
            heading(
                roles,
                "Import from Safari",
                "Bay can read Safari directly. Bring your bookmarks, history, Reading List, open tabs and sign-ins into Bay.",
                false,
            ),
            group(
                roles,
                [
                    data.into_any_element(),
                    Row::new("Cookies", roles)
                        .content(cookies)
                        .into_any_element(),
                ],
            )
            .mb(px(space::GROUP))
            .into_any_element(),
            text(
                TextRole::Support,
                roles.text_second,
                "Bay can’t read Safari’s passwords and payment cards directly. Import them from an export file:",
            )
            .mb(px(space::SMALL))
            .into_any_element(),
            self.file_drop(roles),
        ];
        (content, main)
    }

    fn access(&self, roles: &Roles, cx: &App) -> Screen {
        let name = self
            .flow
            .read(cx)
            .source
            .as_ref()
            .map_or("your browser", |s| s.name.as_str());
        let (steps, main) = self.disk_access_steps(roles);
        let content = vec![
            heading(
                roles,
                format!("Give Bay access to {name}"),
                format!(
                    "macOS protects {name}’s data from other apps. To import your bookmarks, history, tabs, passwords and cookies, Bay needs Full Disk Access."
                ),
                false,
            ),
            steps,
        ];
        let back = self.step_to(Step::Choose);
        let footer = vec![back_button(roles, &back), spacer(), cancel(roles)];
        Screen::new(content, footer).main(main).leave(back)
    }

    fn dia(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        if flow.source.is_none() {
            return Screen::new(Vec::new(), Vec::new());
        }
        let again = |id: &'static str, title: &'static str| {
            button(
                roles,
                id,
                title,
                ButtonKind::Normal,
                self.press(|f, cx| f.refresh_dia(cx)),
            )
        };
        let mut allow = None;
        let (content, main) = match flow.dia_status {
            DiaStatus::Checking | DiaStatus::Reading => (
                vec![heading(
                    roles,
                    "Reading Dia’s tabs",
                    "Asking Dia for its profiles, open tabs and pinned tabs…",
                    true,
                )],
                None,
            ),
            DiaStatus::NotInstalled => (
                vec![heading(
                    roles,
                    "Dia isn’t installed",
                    "Install Dia and open it to import its tabs into Bay.",
                    false,
                )],
                None,
            ),
            DiaStatus::NotRunning => {
                let (open, main) = main_button(
                    roles,
                    "dia-open",
                    "Open Dia",
                    true,
                    self.press(|f, cx| f.open_dia(cx)),
                );
                let content = vec![
                    heading(
                        roles,
                        "Open Dia to import its tabs",
                        "Bay asks Dia for its tabs, so Dia has to be open. Open it and the import goes on by itself.",
                        false,
                    ),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::ITEM))
                        .child(open)
                        .child(again("dia-check", "Check Again"))
                        .into_any_element(),
                ];
                (content, main)
            }
            DiaStatus::NotDetermined => {
                let asking = flow.unlocking;
                let (next, main) = main_button(
                    roles,
                    "dia-allow",
                    "Continue",
                    true,
                    self.press(|f, cx| f.dia(cx)),
                );
                allow = Some(
                    next.busy(asking)
                        .when(asking, |next| next.name("Waiting for macOS"))
                        .into_any_element(),
                );
                let content = vec![
                    heading(
                        roles,
                        "Allow Bay to read Dia’s tabs",
                        "Dia shares its tabs through AppleScript, and macOS asks you before an app can use it.",
                        false,
                    ),
                    div()
                        .mt(px(space::ITEM))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(space::BLOCK))
                        .child(handoff(roles, flow.source.as_ref(), "square.on.square"))
                        .child(centered(text(
                            TextRole::Body,
                            roles.text,
                            "When you continue, macOS asks whether “Bay” may control “Dia”. Click Allow, and Bay asks Dia for its profiles, open tabs and pinned tabs. It only reads them: nothing in Dia changes.",
                        )))
                        .child(centered(text(
                            TextRole::Support,
                            roles.text_second,
                            DIA_NOT_SHARED,
                        )))
                        .into_any_element(),
                ];
                (content, main.filter(|_| !asking))
            }
            DiaStatus::Denied => {
                let (steps, main) = settings_steps(
                    roles,
                    &[
                        "Click “Open Automation Settings” below",
                        "Under Bay, turn on Dia",
                        "Come back here, and Bay continues by itself",
                    ],
                    "Open Automation Settings",
                    "automation",
                    again("dia-check", "Check Again"),
                );
                let content = vec![
                    heading(
                        roles,
                        "Bay can’t read Dia’s tabs",
                        "macOS doesn’t allow Bay to control Dia. You can allow it in System Settings › Privacy & Security › Automation.",
                        false,
                    ),
                    steps,
                ];
                (content, main)
            }
            DiaStatus::Granted => (
                vec![
                    heading(roles, "Import tabs from Dia", DIA_NOT_SHARED, false),
                    div()
                        .flex()
                        .child(again("dia-again", "Try Again"))
                        .into_any_element(),
                ],
                None,
            ),
        };
        let back = self.step_to(Step::Choose);
        let mut footer = vec![back_button(roles, &back), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.push(cancel(roles));
        footer.extend(allow);
        Screen::new(content, footer).main(main).leave(back)
    }

    fn progress(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let name = if flow.is_dia_tabs() {
            "Dia"
        } else {
            flow.source.as_ref().map_or("file", |s| s.name.as_str())
        };
        let about = if flow.preparing > 1 {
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
            .map(|(index, (kind, title, status))| category_row(roles, kind, title, status, index));
        let content = vec![
            heading(roles, format!("Importing from {name}"), about, true),
            text(
                TextRole::Support,
                roles.text_second,
                "Hold on while we fetch your data…",
            )
            .mb(px(space::ROW))
            .into_any_element(),
            group(roles, rows).into_any_element(),
        ];
        Screen::new(content, vec![spacer(), cancel(roles)])
    }

    fn primary_password(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = &flow.source else {
            return Screen::new(Vec::new(), Vec::new());
        };
        let locked: Vec<&str> = flow.locked.iter().map(|p| p.name.as_str()).collect();
        let content = vec![
            heading(
                roles,
                format!("Enter {}’s primary password", source.name),
                format!(
                    "Everything else from {} is in Bay. Its saved passwords are locked with the primary password you set in {}.",
                    locked.join(", "),
                    source.name
                ),
                false,
            ),
            div()
                .mt(px(space::ITEM))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::BLOCK))
                .child(handoff(roles, Some(source), "lock.fill"))
                .child(
                    div().w(px(280.)).child(
                        Field::new(&self.password, roles)
                            .problem(flow.error.clone().map(SharedString::from)),
                    ),
                )
                .child(centered(text(
                    TextRole::Support,
                    roles.text_second,
                    "It’s used once, to open the passwords on this device, and isn’t kept.",
                )))
                .into_any_element(),
        ];
        let ready = flow.unlocking || !self.password.read(cx).text().is_empty();
        let (import, main) = main_button(
            roles,
            "import",
            "Import Passwords",
            ready,
            Rc::new({
                let flow = self.flow.clone();
                let password = self.password.clone();
                move |_, cx| {
                    let text = password.read(cx).text().to_owned();
                    flow.update(cx, |f, cx| f.unlock_primary(&text, cx));
                }
            }),
        );
        let skip = self.step_to(Step::Done);
        let footer = vec![
            spacer(),
            button(
                roles,
                "skip",
                "Skip Passwords",
                ButtonKind::Normal,
                skip.clone(),
            )
            .into_any_element(),
            import.busy(flow.unlocking).into_any_element(),
        ];
        Screen::new(content, footer)
            .main(main.filter(|_| !flow.unlocking))
            .leave(skip)
    }

    fn done(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let failed = !flow.failures.is_empty();
        let summary = flow.counts.summary();
        let brought = (!summary.is_empty()).then(|| format!("Imported {}.", summary.join(", ")));
        let notes = (!flow.notes.is_empty())
            .then(|| text(TextRole::Support, roles.text_second, flow.notes.join(" ")));
        let content = if failed {
            let (title, about) = if brought.is_some() {
                (
                    "Some data wasn’t imported",
                    "Try again to bring over the rest.",
                )
            } else {
                (
                    "Couldn’t import your data",
                    "Quit the other browser, then try again.",
                )
            };
            vec![
                heading(roles, title, about, false),
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::TIGHT))
                    .child(text(TextRole::Section, roles.text, "What wasn’t imported"))
                    .children(
                        logic::failure_lines(&flow.failures)
                            .into_iter()
                            .map(|line| text(TextRole::Body, roles.text_second, line)),
                    )
                    .into_any_element(),
                div()
                    .mt(px(space::ROW))
                    .flex()
                    .flex_col()
                    .gap(px(space::ITEM))
                    .children(
                        brought.map(|brought| text(TextRole::Body, roles.text_second, brought)),
                    )
                    .children(notes)
                    .child(text(
                        TextRole::Support,
                        roles.text_second,
                        "You can import again later from the app menu.",
                    ))
                    .into_any_element(),
            ]
        } else {
            vec![
                div()
                    .mt(px(space::WIDE))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::ROW))
                    .child(success_mark(roles))
                    .child(text(TextRole::Welcome, roles.text, "You’re all set"))
                    .child(centered(text(
                        TextRole::Body,
                        roles.text_second,
                        brought.unwrap_or_else(|| "There was nothing new to import.".to_owned()),
                    )))
                    .children(notes.map(centered))
                    .into_any_element(),
            ]
        };
        let mut footer = vec![spacer()];
        if failed {
            let again = button(
                roles,
                "again",
                "Try Again",
                ButtonKind::Normal,
                self.step_to(Step::Choose),
            );
            footer.push(again.into_any_element());
        }
        let title = if failed {
            "Continue"
        } else {
            "Finish Importing"
        };
        let (finish, main) = main_button(roles, "finish", title, true, close());
        footer.push(finish.into_any_element());
        Screen::new(content, footer).main(main)
    }

    /// The steps to Full Disk Access, for Safari's data or a protected browser's.
    fn disk_access_steps(&self, roles: &Roles) -> (AnyElement, Option<Press>) {
        settings_steps(
            roles,
            &[
                "Click “Open Full Disk Access Settings” below",
                "Turn on Bay in the list",
                "Come back here, and Bay continues by itself",
            ],
            "Open Full Disk Access Settings",
            "disk",
            button(
                roles,
                "safari-check",
                "Check Again",
                ButtonKind::Normal,
                self.press(|f, cx| f.recheck_access(cx)),
            ),
        )
    }

    /// Where Safari's export goes.
    fn file_drop(&self, roles: &Roles) -> AnyElement {
        let r = *roles;
        let flow = self.flow.clone();
        div()
            .id("safari-file-drop")
            .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| {
                s.border_color(ink(r.accent)).bg(ink(r.selected))
            })
            .on_drop(move |paths: &gpui::ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    flow.update(cx, |f, cx| {
                        f.safari(Some(path.to_string_lossy().into_owned()), cx)
                    });
                }
            })
            .w_full()
            .py(px(space::GROUP))
            .rounded(px(corner::CARD))
            .border(px(1.))
            .border_dashed()
            .border_color(ink(r.field_edge))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::ITEM))
            .child(Icon::new("doc.zipper").size(24.).color(ink(r.icon)))
            .child(text(
                TextRole::Body,
                r.text_second,
                "Drag the .zip file here, or choose it",
            ))
            .child(button(
                roles,
                "choose-zip",
                "Choose .zip File…",
                ButtonKind::Normal,
                self.press(|f, cx| f.choose_safari(cx)),
            ))
            .into_any_element()
    }
}

// MARK: Pieces

fn spacer() -> AnyElement {
    div().flex_1().into_any_element()
}

fn close() -> Press {
    Rc::new(|window, _| window.remove_window())
}

fn button(
    roles: &Roles,
    id: &'static str,
    title: &'static str,
    kind: ButtonKind,
    press: Press,
) -> Button {
    Button::new(id, title, roles)
        .kind(kind)
        .size(ButtonSize::Large)
        .on_click(move |_, window, cx| press(window, cx))
}

/// The step's main button, and what Return does while it's `ready`.
fn main_button(
    roles: &Roles,
    id: &'static str,
    title: &'static str,
    ready: bool,
    press: Press,
) -> (Button, Option<Press>) {
    let main = button(roles, id, title, ButtonKind::Main, press.clone()).disabled(!ready);
    (main, ready.then_some(press))
}

fn cancel(roles: &Roles) -> AnyElement {
    button(roles, "cancel", "Cancel", ButtonKind::Plain, close()).into_any_element()
}

fn back_button(roles: &Roles, back: &Press) -> AnyElement {
    button(roles, "back", "Back", ButtonKind::Normal, back.clone()).into_any_element()
}

/// A step's title, with what it's about under it and a spinner while it's `busy`.
fn heading(
    roles: &Roles,
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
    busy: bool,
) -> AnyElement {
    div()
        .mb(px(space::GROUP))
        .flex()
        .flex_col()
        .gap(px(space::LABEL))
        .child(text(TextRole::Welcome, roles.text, title))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::SMALL))
                .when(busy, |d| d.child(Spinner::new(roles.icon)))
                .child(
                    text(TextRole::Body, roles.text_second, about)
                        .flex_1()
                        .min_w_0(),
                ),
        )
        .into_any_element()
}

fn centered(words: Div) -> Div {
    words.max_w(px(MESSAGE)).text_center()
}

/// A browser's icon, or a globe for one that has none.
fn source_picture(roles: &Roles, source: Option<&BrowserSource>, size: f32) -> AnyElement {
    match source
        .and_then(|s| s.icon_path.as_deref())
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_file())
    {
        Some(path) => img(path).flex_none().size(px(size)).into_any_element(),
        None => letter_tile(roles, "", size).into_any_element(),
    }
}

/// The browser hands data to the keychain or to AppleScript.
fn handoff(roles: &Roles, source: Option<&BrowserSource>, symbol: &'static str) -> Div {
    let icon = |name: &'static str, size: f32| Icon::new(name).size(size).color(ink(roles.icon));
    div()
        .flex()
        .items_center()
        .gap(px(space::BLOCK))
        .child(source_picture(roles, source, HANDOFF))
        .child(icon("arrow.right", 16.))
        .child(
            div()
                .size(px(HANDOFF))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(symbol, 30.)),
        )
}

/// Puts a picture on the color its owner has in the browser it comes from.
fn on_own_color(picture: Div, roles: &Roles, tint: Option<&str>) -> Div {
    picture.when_some(tint, |d, tint| {
        d.bg(color(tint)).text_color(ink(roles.on_accent))
    })
}

/// A profile's first letter.
fn profile_picture(roles: &Roles, name: &str, tint: Option<&str>) -> Div {
    let letter = name
        .trim()
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().to_string());
    on_own_color(letter_tile(roles, &letter, PICTURE), roles, tint)
}

/// A space's emoji, or the symbol of a space.
fn space_picture(roles: &Roles, tint: Option<&str>, emoji: Option<&str>) -> Div {
    if let Some(emoji) = emoji.filter(|emoji| !emoji.is_empty()) {
        return on_own_color(letter_tile(roles, emoji, PICTURE), roles, tint);
    }
    let symbol = Icon::new("square.stack")
        .size(TextRole::Body.size())
        .color(ink(if tint.is_some() {
            roles.on_accent
        } else {
            roles.icon
        }));
    let tile = div()
        .flex_none()
        .size(px(PICTURE))
        .rounded(px(corner::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .bg(ink(roles.control))
        .child(symbol);
    on_own_color(tile, roles, tint)
}

/// A kind of data in the progress list, and how far it is.
fn category_row(
    roles: &Roles,
    kind: &'static str,
    title: &'static str,
    status: Status,
    index: usize,
) -> AnyElement {
    let (state, mark) = match status {
        Status::Pending => ("Waiting", None),
        Status::Active => (
            "Importing",
            Some(Spinner::new(roles.icon).into_any_element()),
        ),
        Status::Done => (
            "Imported",
            Some(ended(kind, "checkmark.circle.fill", roles.icon)),
        ),
        Status::Failed => (
            "Not imported",
            Some(ended(kind, "exclamationmark.triangle.fill", roles.problem)),
        ),
    };
    let symbol = div()
        .size(px(space::GROUP))
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(kind_symbol(kind))
                .size(TextRole::Body.size())
                .color(ink(roles.icon)),
        );
    let row = Row::new(title, roles)
        .icon(symbol)
        .status(state)
        .disabled(status == Status::Pending)
        .when_some(mark, Row::control);
    let trace = format!("import-category-{kind}");
    let delay = index as f64 * STAGGER;
    let length = delay + motion::PANEL;
    div()
        .child(row)
        .with_animation(
            SharedString::from(trace.clone()),
            gpui::Animation::new(Duration::from_secs_f64(length)),
            move |d, t| {
                let progress = ((f64::from(t) * length - delay) / motion::PANEL).clamp(0., 1.);
                let shown = (1. - (1. - progress).powi(3)) as f32;
                bay_widgets::motion_probe::sample(&trace, shown);
                d.opacity(shown)
                    .relative()
                    .top(px((1. - shown) * space::SMALL))
            },
        )
        .into_any_element()
}

/// How a kind's import ended.
fn ended(kind: &str, symbol: &'static str, tint: bay_theme::Rgba) -> AnyElement {
    div()
        .flex_none()
        .child(
            Icon::new(symbol)
                .size(TextRole::PanelTitle.size())
                .color(ink(tint)),
        )
        .with_animation(
            SharedString::from(format!("import-check-{kind}")),
            gpui::Animation::new(Duration::from_secs_f64(motion::TRAVEL))
                .with_easing(gpui::ease_out_quint()),
            |d, t| {
                bay_widgets::motion_probe::sample("import-status", t);
                d.scale(t)
            },
        )
        .into_any_element()
}

fn success_mark(roles: &Roles) -> AnyElement {
    div()
        .child(
            Icon::new("checkmark.circle.fill")
                .size(46.)
                .color(ink(roles.text)),
        )
        .with_animation(
            "success-mark",
            gpui::Animation::new(Duration::from_secs_f64(motion::TRAVEL))
                .with_easing(gpui::ease_out_quint()),
            |d, t| d.scale(0.4 + 0.6 * t),
        )
        .into_any_element()
}

fn numbered(roles: &Roles, steps: &[&'static str]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::LABEL))
        .children(steps.iter().enumerate().map(|(i, step)| {
            div()
                .flex()
                .gap(px(space::SMALL))
                .child(text(TextRole::Body, roles.text_second, format!("{}.", i + 1)).flex_none())
                .child(text(TextRole::Body, roles.text, *step).flex_1().min_w_0())
        }))
}

/// Numbered steps toward a System Settings pane, with the button that opens it and Check Again, and what Return does.
fn settings_steps(
    roles: &Roles,
    steps: &[&'static str],
    title: &'static str,
    pane: &'static str,
    check_again: Button,
) -> (AnyElement, Option<Press>) {
    let (open, main) = main_button(
        roles,
        "open-settings",
        title,
        true,
        Rc::new(move |_, _| {
            bay_platform::services::call(
                "import.settings",
                &serde_json::json!({"pane": pane}),
                |_| {},
            );
        }),
    );
    let content = div()
        .mb(px(space::GROUP))
        .flex()
        .flex_col()
        .gap(px(space::BLOCK))
        .child(numbered(roles, steps))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::ITEM))
                .child(open)
                .child(check_again),
        );
    (content.into_any_element(), main)
}
