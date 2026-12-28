//! The import window's screens: each step's content over a bar of its buttons. Return presses the step's main button
//! and Escape its way out, wherever the keyboard is but on a control of its own.

use std::rc::Rc;
use std::time::Duration;

use bay_host::HostExt;
use bay_runtime::import_flow::{
    self as logic, BrowserSource, DIA_NOT_SHARED, DiaStatus, KINDS, Status, Step, kind_symbol,
    kind_title, listed,
};
use bay_runtime::settings_panes::plural;
use bay_theme::Theme;
use bay_theme::design::{Ground, Roles, TextRole, corner, motion, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, Checkbox, Field, Row, Select, Spinner, group, ink, letter_tile,
    section_header, style_field, text,
};
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnimationExt, AnyElement, App, AppContext, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px, relative,
};

use bay_parts::import::ImportFlow;

/// The strip along the top that moves the window.
const DRAG_BAR: f32 = 40.;
/// A profile's or a space's picture, and the one over a step's title.
const PICTURE: f32 = 28.;
const HEAD_PICTURE: f32 = 56.;
/// The widest what's said in the middle gets.
const MESSAGE: f32 = 460.;
/// How large the symbol of how things stand is.
const SYMBOL: f32 = 46.;
/// How wide the primary password's field is.
const PASSWORD: f32 = 280.;
/// How many kinds of data stand side by side.
const KINDS_ACROSS: f32 = 3.;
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

/// One step: its content, in the middle of the window; its bar of buttons, which leads back at its start and on at its
/// end; and what Return and Escape do in it.
struct Screen {
    content: Vec<AnyElement>,
    footer: Vec<AnyElement>,
    main: Option<Press>,
    leave: Press,
    /// Its content starts at the top, so what a choice adds under it doesn't move it.
    grows: bool,
}

impl Screen {
    /// A step with no main button, which Escape closes.
    fn new(content: Vec<AnyElement>, footer: Vec<AnyElement>) -> Self {
        Self {
            content,
            footer,
            main: None,
            leave: close(),
            grows: false,
        }
    }

    fn main(mut self, main: Option<Press>) -> Self {
        self.main = main;
        self
    }

    fn grows(mut self) -> Self {
        self.grows = true;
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
        let fonts = bay_theme::window_fonts(self.flow.read(cx).host.store(cx), None);
        bay_widgets::fonts::follow(&fonts, window, cx);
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
                vec![head(
                    &roles,
                    Some(busy(&roles)),
                    "Looking for other browsers",
                    "",
                )],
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
                centered(text(TextRole::Body, roles.problem, problem))
                    .id("import-problem")
                    .role(gpui::Role::Alert)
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
                    .pt(px(DRAG_BAR))
                    .pb(px(space::GROUP))
                    .child(
                        div()
                            .w_full()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .map(|d| {
                                if screen.grows {
                                    d.pt(px(space::GROUP))
                                } else {
                                    d.justify_center()
                                }
                            })
                            .gap(px(space::GROUP))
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
        let choose_file = |kind| {
            let flow = self.flow.clone();
            let press: Press =
                Rc::new(move |window, cx| flow.update(cx, |f, cx| f.choose_html(window, cx)));
            (
                button(roles, "html", "Open Bookmarks File…", kind, press.clone()),
                press,
            )
        };
        if flow.browsers.is_empty() {
            let head = match &flow.error {
                Some(problem) => head(
                    roles,
                    Some(symbol("exclamationmark.triangle.fill", roles.problem)),
                    "Couldn’t look for other browsers",
                    problem.clone(),
                ),
                None => head(
                    roles,
                    Some(symbol("globe", roles.text_faint)),
                    "No other browsers found",
                    "You can still bring in bookmarks from an HTML file.",
                ),
            };
            let (file, press) = choose_file(ButtonKind::Main);
            let mut footer = vec![spacer()];
            footer.extend(self.target_picker(roles, cx));
            footer.extend([cancel(roles), file.into_any_element()]);
            return Screen::new(vec![head], footer).main(Some(press));
        }
        let rows = flow.browsers.iter().map(|b| {
            let chosen = flow.source.as_ref().is_some_and(|s| s.id == b.id);
            self.browser_row(roles, b, chosen)
        });
        let mut content = vec![
            head(
                roles,
                None,
                "Import from another browser",
                "Bring your tabs, passwords, bookmarks and history, and stay signed in.",
            ),
            group(roles, rows)
                .id("import-browsers")
                .role(gpui::Role::RadioGroup)
                .aria_label("Browser")
                .into_any_element(),
        ];
        if let Some(s) = flow
            .source
            .as_ref()
            .filter(|s| !s.requires_export && !s.needs_full_disk_access)
        {
            let boxes = logic::offered_kinds(s).into_iter().map(|(kind, label)| {
                div().flex_none().w(relative(1. / KINDS_ACROSS)).child(
                    Checkbox::new(
                        SharedString::from(format!("kind-{kind}")),
                        label,
                        flow.kinds.contains(kind),
                        roles,
                    )
                    .on_click(self.pick(move |f, cx| f.toggle_kind(kind, cx))),
                )
            });
            content.push(
                div()
                    .px(px(space::ROW))
                    .flex()
                    .flex_col()
                    .gap(px(space::ITEM))
                    .child(text(TextRole::Section, roles.text, "What to import"))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_y(px(space::SMALL))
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
        let (file, _) = choose_file(ButtonKind::Normal);
        let mut footer = vec![file.into_any_element(), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.extend([cancel(roles), next.into_any_element()]);
        Screen::new(content, footer).main(main).grows()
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
                    div()
                        .id("encrypted")
                        .tooltip(bay_widgets::tooltip(
                            "Some of it is encrypted, so your system may ask for your password",
                        ))
                        .child(
                            Icon::new("lock")
                                .size(TextRole::Badge.size())
                                .color(ink(roles.icon)),
                        ),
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
        let target = flow
            .host
            .store(cx)
            .spaces
            .get(&flow.target)
            .map_or("this space", |space| space.name.as_str());
        let (title, about) = if arc {
            (
                "Choose spaces to import",
                "Each one becomes a space in Bay, with its tabs and folders.".to_owned(),
            )
        } else if source.profiles.len() > 1 {
            (
                "Choose profiles to import",
                format!("The first goes into {target}. Each of the others becomes a new space."),
            )
        } else {
            (
                "Choose profiles to import",
                format!("What’s in it goes into {target}."),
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
            head(
                roles,
                Some(source_picture(roles, Some(source), HEAD_PICTURE)),
                title,
                about,
            ),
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
                format!(
                    "{name} encrypts your passwords, cookies and cards. macOS asks for your computer password{} before Bay can bring them over.",
                    if flow.source_profiles.len() > 1 {
                        ", once for each profile,"
                    } else {
                        ""
                    }
                ),
                format!(
                    "It may ask about “{name} Safe Storage”, the key they’re encrypted with. Click Allow. Your data stays on this Mac."
                ),
            )
        } else {
            (
                format!(
                    "{name} encrypts your passwords, cookies and cards. Bay opens them with the key {name} keeps on this device."
                ),
                "Your system may ask for your password first. Your data stays on this device."
                    .to_owned(),
            )
        };
        let content = vec![
            head(
                roles,
                Some(handoff(roles, source, "lock.fill")),
                "Unlock your data",
                why,
            ),
            fine_print(roles, what),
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
        let back = self.step_to(Step::Choose);
        let mut footer = vec![back_button(roles, &back), spacer()];
        footer.extend(self.target_picker(roles, cx));
        let flow = self.flow.read(cx);
        let picture = source_picture(roles, flow.source.as_ref(), HEAD_PICTURE);
        if flow.full_disk_access {
            let (import, main) = main_button(
                roles,
                "safari-direct",
                "Import",
                true,
                self.press(|f, cx| f.safari(None, cx)),
            );
            footer.push(import.into_any_element());
            let cookies = Row::new("Cookies", roles)
                .detail("Keep you signed in")
                .check(flow.safari_cookies)
                .on_click(
                    "safari-cookies",
                    self.pick(|f, cx| {
                        f.safari_cookies = !f.safari_cookies;
                        cx.notify();
                    }),
                );
            let content = vec![
                head(
                    roles,
                    Some(picture),
                    "Import from Safari",
                    "Full Disk Access is on, so Bay can read Safari directly.",
                ),
                group(
                    roles,
                    [
                        Row::new("Bookmarks, history, Reading List and tabs", roles)
                            .into_any_element(),
                        cookies.into_any_element(),
                    ],
                )
                .into_any_element(),
                self.export_file(roles, "Passwords and cards come from an export file"),
            ];
            return Screen::new(content, footer).main(main).leave(back);
        }
        let (open, main) = open_settings(roles, "disk");
        footer.extend([self.check_disk_access(roles), open]);
        let content = vec![
            head(
                roles,
                Some(picture),
                "Give Bay access to Safari",
                "macOS protects Safari’s data from other apps, so Bay needs Full Disk Access to read it.",
            ),
            numbered(roles, &DISK_ACCESS),
            self.export_file(
                roles,
                "Or bring it all in an export file, passwords included",
            ),
        ];
        Screen::new(content, footer).main(main).leave(back)
    }

    fn access(&self, roles: &Roles, cx: &App) -> Screen {
        let source = self.flow.read(cx).source.as_ref();
        let name = source.map_or("your browser", |s| s.name.as_str());
        let content = vec![
            head(
                roles,
                Some(source_picture(roles, source, HEAD_PICTURE)),
                format!("Give Bay access to {name}"),
                format!(
                    "macOS protects {name}’s data from other apps, so Bay needs Full Disk Access to read it."
                ),
            ),
            numbered(roles, &DISK_ACCESS),
        ];
        let back = self.step_to(Step::Choose);
        let (open, main) = open_settings(roles, "disk");
        let footer = vec![
            back_button(roles, &back),
            spacer(),
            self.check_disk_access(roles),
            open,
        ];
        Screen::new(content, footer).main(main).leave(back)
    }

    fn check_disk_access(&self, roles: &Roles) -> AnyElement {
        button(
            roles,
            "safari-check",
            "Check Again",
            ButtonKind::Normal,
            self.press(|f, cx| f.recheck_access(cx)),
        )
        .into_any_element()
    }

    fn dia(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = &flow.source else {
            return Screen::new(Vec::new(), Vec::new());
        };
        let picture = || Some(source_picture(roles, Some(source), HEAD_PICTURE));
        let again = |title: &'static str| {
            button(
                roles,
                "dia-check",
                title,
                ButtonKind::Normal,
                self.press(|f, cx| f.refresh_dia(cx)),
            )
            .into_any_element()
        };
        let (content, buttons, main) = match flow.dia_status {
            DiaStatus::Checking | DiaStatus::Reading => (
                vec![head(
                    roles,
                    Some(busy(roles)),
                    "Reading Dia’s tabs",
                    "Asking Dia for its profiles, open tabs and pinned tabs",
                )],
                Vec::new(),
                None,
            ),
            DiaStatus::NotInstalled => (
                vec![head(
                    roles,
                    picture(),
                    "Dia isn’t installed",
                    "Install Dia and open it to import its tabs into Bay.",
                )],
                Vec::new(),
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
                (
                    vec![head(
                        roles,
                        picture(),
                        "Open Dia to import its tabs",
                        "Bay asks Dia for its tabs, so Dia has to be open. The import then goes on by itself.",
                    )],
                    vec![again("Check Again"), open.into_any_element()],
                    main,
                )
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
                let next = next
                    .busy(asking)
                    .when(asking, |next| next.name("Waiting for macOS"));
                (
                    vec![
                        head(
                            roles,
                            Some(handoff(roles, source, "square.on.square")),
                            "Allow Bay to read Dia’s tabs",
                            "macOS asks whether “Bay” may control “Dia”. Click Allow. Bay only reads its profiles and tabs: nothing in Dia changes.",
                        ),
                        fine_print(roles, DIA_NOT_SHARED),
                    ],
                    vec![next.into_any_element()],
                    main.filter(|_| !asking),
                )
            }
            DiaStatus::Denied => {
                let (open, main) = open_settings(roles, "automation");
                (
                    vec![
                        head(
                            roles,
                            picture(),
                            "Bay can’t read Dia’s tabs",
                            "macOS doesn’t let Bay control Dia yet. You can allow it in System Settings.",
                        ),
                        numbered(
                            roles,
                            &[
                                "Open System Settings below",
                                "Under Automation, turn on Dia for Bay",
                                "Come back here, and Bay goes on by itself",
                            ],
                        ),
                    ],
                    vec![again("Check Again"), open],
                    main,
                )
            }
            DiaStatus::Granted => (
                vec![head(
                    roles,
                    picture(),
                    "Import tabs from Dia",
                    DIA_NOT_SHARED,
                )],
                vec![again("Try Again")],
                None,
            ),
        };
        let back = self.step_to(Step::Choose);
        let mut footer = vec![back_button(roles, &back), spacer()];
        footer.extend(self.target_picker(roles, cx));
        footer.extend(buttons);
        Screen::new(content, footer).main(main).leave(back)
    }

    fn progress(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let title = if flow.is_dia_tabs() {
            "Importing from Dia".to_owned()
        } else {
            flow.source.as_ref().map_or_else(
                || "Importing your bookmarks".to_owned(),
                |source| format!("Importing from {}", source.name),
            )
        };
        let rows: Vec<AnyElement> = KINDS
            .iter()
            .filter_map(|(kind, title, _)| {
                let status = flow.status.iter().find(|(k, _)| k == kind)?.1;
                Some((*kind, *title, status))
            })
            .enumerate()
            .map(|(index, (kind, title, status))| category_row(roles, kind, title, status, index))
            .collect();
        // Until it says what it's on, the picture says that it works.
        let picture = match &flow.source {
            Some(source) if !rows.is_empty() => source_picture(roles, Some(source), HEAD_PICTURE),
            _ => busy(roles),
        };
        let mut content = vec![head(
            roles,
            Some(picture),
            title,
            "Keep this window open until it’s done.",
        )];
        if !rows.is_empty() {
            content.push(group(roles, rows).into_any_element());
        }
        Screen::new(content, vec![spacer(), cancel(roles)])
    }

    fn primary_password(&self, roles: &Roles, cx: &App) -> Screen {
        let flow = self.flow.read(cx);
        let Some(source) = &flow.source else {
            return Screen::new(Vec::new(), Vec::new());
        };
        let locked: Vec<String> = flow.locked.iter().map(|p| p.name.clone()).collect();
        let content = vec![
            head(
                roles,
                Some(handoff(roles, source, "lock.fill")),
                format!("Enter {}’s primary password", source.name),
                format!(
                    "Everything else from {} is in Bay. Its saved passwords are locked with the primary password you set in {}.",
                    listed(&locked),
                    source.name
                ),
            ),
            div()
                .flex()
                .justify_center()
                .child(
                    div().w(px(PASSWORD)).child(
                        Field::new(&self.password, roles)
                            .problem(flow.error.clone().map(SharedString::from)),
                    ),
                )
                .into_any_element(),
            fine_print(
                roles,
                "It’s used once, to open the passwords on this device, and isn’t kept.",
            ),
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
        let brought = (!summary.is_empty()).then(|| format!("Imported {}.", listed(&summary)));
        let mut content = if failed {
            let (title, about) = match &brought {
                Some(brought) => ("Some data wasn’t imported", brought.clone()),
                None => (
                    "Couldn’t import your data",
                    "Quit the other browser, then try again.".to_owned(),
                ),
            };
            let rows = flow.failures.iter().map(|failure| {
                Row::new(kind_title(&failure.kind).to_owned(), roles)
                    .icon(kind_picture(roles, &failure.kind))
                    .when(!failure.profiles.is_empty(), |row| {
                        row.detail(listed(&failure.profiles))
                    })
                    .status("Not imported")
                    .control(
                        Icon::new("exclamationmark.triangle.fill")
                            .size(TextRole::PanelTitle.size())
                            .color(ink(roles.problem)),
                    )
                    .into_any_element()
            });
            vec![
                head(
                    roles,
                    Some(symbol("exclamationmark.triangle.fill", roles.problem)),
                    title,
                    about,
                ),
                div()
                    .child(section_header(roles, "What wasn’t imported", None, None))
                    .child(group(roles, rows))
                    .into_any_element(),
            ]
        } else {
            let (title, about) = match brought {
                Some(brought) => ("You’re all set", brought),
                None => (
                    "Nothing new to import",
                    "What you chose is in Bay already, or there was nothing in it.".to_owned(),
                ),
            };
            vec![head(
                roles,
                Some(settling(symbol("checkmark.circle.fill", roles.text))),
                title,
                about,
            )]
        };
        if !flow.notes.is_empty() {
            content.push(fine_print(roles, flow.notes.join(" ")));
        }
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
        if let Some(tab) = flow.first_tab.clone().filter(|id| {
            bay_runtime::import_apply::can_open_imported_page(flow.host.store(cx), &flow.target, id)
        }) {
            let host = flow.host.clone();
            let target = flow.target.clone();
            footer.push(
                button(
                    roles,
                    "open-imported",
                    "Open a page",
                    ButtonKind::Normal,
                    Rc::new(move |window, cx| {
                        host.edit(cx, |b| {
                            if let Some(w) = bay_runtime::import_apply::regular_window_id(b)
                                && bay_runtime::import_apply::can_open_imported_page(
                                    b, &target, &tab,
                                )
                            {
                                b.show_tab(&tab, &w);
                            }
                        });
                        window.remove_window();
                    }),
                )
                .into_any_element(),
            );
        }
        if flow.counts.bookmarks > 0 {
            let host = flow.host.clone();
            let target = flow.target.clone();
            footer.push(
                button(
                    roles,
                    "import-bookmarks",
                    "Bookmarks",
                    ButtonKind::Normal,
                    Rc::new(move |window, cx| {
                        if let Some(w) =
                            bay_runtime::import_apply::regular_window_id(host.store(cx))
                        {
                            host.edit(cx, |b| b.switch_space(&w, &target));
                            host.run_command(&w, "manageBookmarks", cx);
                            window.remove_window();
                        }
                    }),
                )
                .into_any_element(),
            );
        }
        let (finish, main) = main_button(roles, "finish", "Done", true, close());
        footer.push(finish.into_any_element());
        Screen::new(content, footer).main(main)
    }

    /// Where Safari's export goes, and what for.
    fn export_file(&self, roles: &Roles, title: &'static str) -> AnyElement {
        let r = *roles;
        let flow = self.flow.clone();
        let drop = div()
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
            .p(px(space::BLOCK))
            .rounded(px(corner::CARD))
            .border(px(1.))
            .border_dashed()
            .border_color(ink(r.field_edge))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(space::ITEM))
            .child(Icon::new("doc.zipper").size(24.).color(ink(r.icon)))
            .child(centered(text(
                TextRole::Body,
                r.text_second,
                "In Safari, choose File › Export Browsing Data to File, then drag the .zip here.",
            )))
            .child(button(
                roles,
                "choose-zip",
                "Choose .zip File…",
                ButtonKind::Normal,
                self.press(|f, cx| f.choose_safari(cx)),
            ));
        div()
            .child(section_header(roles, title, None, None))
            .child(drop)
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

/// What a step is about, in the middle: a picture, its title and a sentence.
fn head(
    roles: &Roles,
    picture: Option<AnyElement>,
    title: impl Into<SharedString>,
    about: impl Into<SharedString>,
) -> AnyElement {
    let about = about.into();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::LABEL))
        .children(picture.map(|picture| div().mb(px(space::SMALL)).child(picture)))
        .child(text(TextRole::Welcome, roles.text, title).text_center())
        .when(!about.is_empty(), |d| {
            d.child(centered(text(TextRole::Body, roles.text_second, about)))
        })
        .into_any_element()
}

fn centered(words: Div) -> Div {
    div()
        .flex()
        .justify_center()
        .child(words.max_w(px(MESSAGE)).text_center())
}

/// What's good to know, under what a step asks for.
fn fine_print(roles: &Roles, words: impl Into<SharedString>) -> AnyElement {
    centered(text(TextRole::Support, roles.text_second, words)).into_any_element()
}

/// The picture of a step that's at work.
fn busy(roles: &Roles) -> AnyElement {
    Spinner::new(roles.icon)
        .size(space::WIDE)
        .into_any_element()
}

/// The picture of how things stand.
fn symbol(name: &'static str, tint: bay_theme::Rgba) -> AnyElement {
    Icon::new(name)
        .size(SYMBOL)
        .color(ink(tint))
        .into_any_element()
}

/// A browser's icon: its app's, the one Bay has for it, or a globe.
fn source_picture(roles: &Roles, source: Option<&BrowserSource>, size: f32) -> AnyElement {
    let Some(source) = source else {
        return letter_tile(roles, "", size).into_any_element();
    };
    let installed = source
        .icon_path
        .as_deref()
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_file());
    let icon = match (installed, bay_parts::import::browser_icon(&source.id)) {
        (Some(path), _) => img(path),
        (None, Some(image)) => img(image),
        (None, None) => return letter_tile(roles, "", size).into_any_element(),
    };
    icon.flex_none().size(px(size)).into_any_element()
}

/// The browser hands data to the keychain or to AppleScript.
fn handoff(roles: &Roles, source: &BrowserSource, symbol: &'static str) -> AnyElement {
    let icon = |name: &'static str, size: f32| Icon::new(name).size(size).color(ink(roles.icon));
    div()
        .flex()
        .items_center()
        .gap(px(space::BLOCK))
        .child(source_picture(roles, Some(source), HEAD_PICTURE))
        .child(icon("arrow.right", space::BLOCK))
        .child(
            div()
                .size(px(HEAD_PICTURE))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(symbol, 30.)),
        )
        .into_any_element()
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

/// The symbol of a kind of data, in the room every row's has.
fn kind_picture(roles: &Roles, kind: &str) -> Div {
    div()
        .size(px(space::GROUP))
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(kind_symbol(kind))
                .size(TextRole::Body.size())
                .color(ink(roles.icon)),
        )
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
    let row = Row::new(title, roles)
        .icon(kind_picture(roles, kind))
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

/// `mark` grows into place.
fn settling(mark: AnyElement) -> AnyElement {
    div()
        .child(mark)
        .with_animation(
            "success-mark",
            gpui::Animation::new(Duration::from_secs_f64(motion::TRAVEL))
                .with_easing(gpui::ease_out_quint()),
            |d, t| d.scale(0.4 + 0.6 * t),
        )
        .into_any_element()
}

/// The way to Full Disk Access, for Safari's data or a protected browser's.
const DISK_ACCESS: [&str; 3] = [
    "Open System Settings below",
    "Under Full Disk Access, turn on Bay",
    "Come back here, and Bay goes on by itself",
];

/// What to do, step by step.
fn numbered(roles: &Roles, steps: &[&'static str]) -> AnyElement {
    let rows = steps.iter().enumerate().map(|(index, step)| {
        Row::new(*step, roles)
            .icon(letter_tile(roles, &(index + 1).to_string(), space::GROUP))
            .into_any_element()
    });
    group(roles, rows).into_any_element()
}

/// The main button that opens one of System Settings' panes, and what Return does.
fn open_settings(roles: &Roles, pane: &'static str) -> (AnyElement, Option<Press>) {
    let (open, main) = main_button(
        roles,
        "open-settings",
        "Open System Settings",
        true,
        Rc::new(move |_, _| {
            bay_platform::services::call(
                "import.settings",
                &serde_json::json!({"pane": pane}),
                |_| {},
            );
        }),
    );
    (open.into_any_element(), main)
}
