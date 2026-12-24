//! `bay://design`, in development builds only: every shared control in every state, drawn by the code the app uses, in
//! any look a window can have.

use std::cell::{Cell, RefCell};

use bay_theme::Theme;
use bay_theme::design::{Depth, Ground, Roles, TextRole, corner, space};
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext, Bounds, Context, Entity, IntoElement,
    ParentElement, Pixels, Render, ScrollHandle, SharedString, Styled, WeakEntity, Window, div,
    point, prelude::*, px,
};

use super::{
    Button, ButtonKind, ButtonSize, Check, Checkbox, Field, GlassState, IconButton, IconButtonSize,
    ListRow, MenuRow, Notice, Progress, Question, RadioCard, Ring, Row, Segmented, Select, Spinner,
    Surface, SurfaceLook, SurfaceRole, Switch, Tab, Tile, focus_ring, glass_state, group,
    group_slice, icon_tile, ink, key_hint, labelled, letter_tile, page_header, panel_heading,
    section_header, separator, shadow, solid_look, style_field, surface_look, surface_presence,
    text, well,
};
use crate::Icon;
use crate::text_input::TextInput;

const COLORS: [&str; 9] = [
    "neutral", "blue", "purple", "pink", "red", "orange", "yellow", "green", "plum",
];
const GROUNDS: [&str; 3] = ["Page", "Panel", "Window"];
const WIDTHS: [&str; 2] = ["Wide", "Narrow"];
/// What glass falls back to, and why.
const MATERIALS: [&str; 4] = ["This window", "Solid", "Accessibility", "Unsupported"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Buttons,
    Choices,
    Fields,
    Rows,
    Panels,
    Prompts,
    Surfaces,
    Material,
    Pages,
    Text,
    Colors,
}

impl Part {
    const ALL: [(Self, &'static str, &'static str); 11] = [
        (Self::Buttons, "Buttons", "capsule"),
        (Self::Choices, "Choices", "switch.2"),
        (Self::Fields, "Fields", "character.cursor.ibeam"),
        (Self::Rows, "Rows", "list.bullet"),
        (Self::Panels, "Panels", "macwindow"),
        (Self::Prompts, "Prompts", "questionmark.circle"),
        (Self::Surfaces, "Surfaces", "square.on.square"),
        (Self::Material, "Material", "square.stack"),
        (Self::Pages, "Pages", "doc"),
        (Self::Text, "Text", "textformat"),
        (Self::Colors, "Colors", "paintpalette"),
    ];
}

/// How the gallery's controls look: not the window's own look, so every one can be seen in any window.
struct Look {
    color: usize,
    dark: bool,
    contrast: bool,
    ground: usize,
    width: usize,
    material: usize,
}

impl Look {
    fn theme(&self, glass: bool) -> std::rc::Rc<Theme> {
        bay_theme::theme_for_rc(&format!(
            "{}:{}{}{}",
            COLORS[self.color],
            if self.dark { "dark" } else { "light" },
            if glass && !self.contrast {
                ":glass"
            } else {
                ""
            },
            if self.contrast { "!contrast" } else { "" },
        ))
    }

    fn roles(&self) -> Roles {
        self.theme(false).roles(match self.ground {
            0 => Ground::Page,
            1 => Ground::Panel,
            _ => Ground::Window,
        })
    }
}

/// What the samples hold, so they can be tried.
struct Samples {
    on: bool,
    card: usize,
    segment: usize,
    row: usize,
    clicks: usize,
}

/// Every prompt a page can show, by name (the app draws them, so it hands them over).
pub type Prompts = fn(&SurfaceLook) -> Vec<(&'static str, AnyElement)>;

pub struct Gallery {
    prompts: Prompts,
    part: Part,
    look: Look,
    samples: Samples,
    scroll: ScrollHandle,
    /// Only the samples, to take a picture of.
    bare: bool,
    empty: Entity<TextInput>,
    filled: Entity<TextInput>,
    search: Entity<TextInput>,
    wrong: Entity<TextInput>,
}

impl Gallery {
    pub fn new(prompts: Prompts, window: &Window, cx: &mut Context<Self>) -> Self {
        let field = |placeholder: &'static str, typed: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut field = TextInput::new(placeholder, cx);
                field.set_accessibility_label(placeholder, cx);
                field.set_text(typed, cx);
                field
            })
        };
        SHOWN.set(Some((window.window_handle(), cx.weak_entity())));
        Self {
            prompts,
            scroll: ScrollHandle::new(),
            bare: false,
            part: Part::Buttons,
            look: Look {
                color: 1,
                dark: matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                ),
                contrast: false,
                ground: 0,
                width: 0,
                material: 0,
            },
            samples: Samples {
                on: true,
                card: 0,
                segment: 0,
                row: 1,
                clicks: 0,
            },
            empty: field("Name", "", cx),
            filled: field("Folder", "Reading list", cx),
            search: field("Search history", "", cx),
            wrong: field("Address", "not an address", cx),
        }
    }

    /// The looks to draw in, drawn in the look itself.
    fn switches(&self, r: &Roles, cx: &mut Context<Self>) -> impl IntoElement {
        let reduced = cx.reduce_motion();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::ROW))
            .child(
                Segmented::new(
                    "gallery-dark",
                    "Appearance",
                    ["Light", "Dark"],
                    usize::from(self.look.dark),
                    r,
                )
                .on_pick(
                    cx.processor(|view, pick, _, cx| {
                        view.look_at(cx, |look| look.dark = pick == 1)
                    }),
                ),
            )
            .child(
                Segmented::new("gallery-ground", "Behind", GROUNDS, self.look.ground, r).on_pick(
                    cx.processor(|view, pick, _, cx| view.look_at(cx, |look| look.ground = pick)),
                ),
            )
            .child(
                Segmented::new("gallery-width", "Width", WIDTHS, self.look.width, r).on_pick(
                    cx.processor(|view, pick, _, cx| view.look_at(cx, |look| look.width = pick)),
                ),
            )
            .child(
                Select::new("gallery-color", "Space color", COLORS[self.look.color], r).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.look_at(cx, |look| look.color = (look.color + 1) % COLORS.len());
                    }),
                ),
            )
            .child(
                Checkbox::new("gallery-contrast", "Contrast", self.look.contrast, r).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.look_at(cx, |look| look.contrast = !look.contrast);
                    }),
                ),
            )
            .child(
                Checkbox::new("gallery-motion", "Reduce motion", reduced, r)
                    .on_click(|_, _, cx| cx.set_reduce_motion(!cx.reduce_motion())),
            )
    }

    fn look_at(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Look)) {
        change(&mut self.look);
        cx.notify();
    }

    fn clicked(
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(|view, _, _, cx| {
            view.samples.clicks += 1;
            cx.notify();
        })
    }

    fn flip(cx: &mut Context<Self>) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(|view, _, _, cx| {
            view.samples.on = !view.samples.on;
            cx.notify();
        })
    }

    fn buttons(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kinds = [
            (ButtonKind::Main, "Save"),
            (ButtonKind::Normal, "Cancel"),
            (ButtonKind::Plain, "Reset"),
            (ButtonKind::Destructive, "Delete"),
        ];
        let sizes = [ButtonSize::Small, ButtonSize::Regular, ButtonSize::Large];
        let mut out: Vec<AnyElement> = kinds
            .into_iter()
            .map(|(kind, title)| {
                let sample = |state: &str, size: ButtonSize| {
                    Button::new(id(&format!("{title}-{state}-{size:?}")), title, r)
                        .kind(kind)
                        .size(size)
                };
                let mut row: Vec<AnyElement> = sizes
                    .iter()
                    .map(|&size| {
                        sample("on", size)
                            .on_click(Self::clicked(cx))
                            .into_any_element()
                    })
                    .collect();
                row.push(
                    sample("icon", ButtonSize::Regular)
                        .icon("arrow.down.circle")
                        .on_click(Self::clicked(cx))
                        .into_any_element(),
                );
                row.push(
                    sample("busy", ButtonSize::Regular)
                        .busy(true)
                        .into_any_element(),
                );
                row.push(
                    sample("off", ButtonSize::Regular)
                        .disabled(true)
                        .into_any_element(),
                );
                row.push(focused(
                    sample("focus", ButtonSize::Regular),
                    corner::CONTROL,
                    r,
                ));
                shown(r, &format!("{kind:?}"), row)
            })
            .collect();
        let icon = |state: &str, size: IconButtonSize| {
            IconButton::new(id(&format!("icon-{state}-{size:?}")), "plus", "New Tab", r).size(size)
        };
        out.push(shown(
            r,
            "Icon button",
            [
                icon("on", IconButtonSize::Small)
                    .on_click(Self::clicked(cx))
                    .into_any_element(),
                icon("on", IconButtonSize::Regular)
                    .on_click(Self::clicked(cx))
                    .into_any_element(),
                icon("open", IconButtonSize::Regular)
                    .open(true)
                    .into_any_element(),
                icon("off", IconButtonSize::Regular)
                    .disabled(true)
                    .into_any_element(),
                focused(icon("focus", IconButtonSize::Regular), corner::CONTROL, r),
            ],
        ));
        let select = |state: &str| {
            Select::new(
                id(&format!("select-{state}")),
                "Search engine",
                "DuckDuckGo",
                r,
            )
        };
        out.push(shown(
            r,
            "Select",
            [
                select("on").on_click(Self::clicked(cx)).into_any_element(),
                select("off").disabled(true).into_any_element(),
                focused(select("focus"), corner::CONTROL, r),
            ],
        ));
        out.push(
            text(
                TextRole::Support,
                r.text_second,
                format!("{} clicks", self.samples.clicks),
            )
            .into_any_element(),
        );
        out
    }

    fn choices(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let on = self.samples.on;
        vec![
            shown(
                r,
                "Switch",
                [
                    Switch::new("switch", "Sample", on, r)
                        .on_click(Self::flip(cx))
                        .into_any_element(),
                    Switch::new("switch-off", "Sample", false, r).into_any_element(),
                    Switch::new("switch-on", "Sample", true, r).into_any_element(),
                    Switch::new("switch-no", "Sample", false, r)
                        .disabled(true)
                        .into_any_element(),
                    Switch::new("switch-yes", "Sample", true, r)
                        .disabled(true)
                        .into_any_element(),
                    focused(
                        Switch::new("switch-focus", "Sample", true, r),
                        Switch::HEIGHT / 2.,
                        r,
                    ),
                ],
            ),
            shown(
                r,
                "Checkbox",
                [
                    Checkbox::new("check", "Passwords", on, r)
                        .on_click(Self::flip(cx))
                        .into_any_element(),
                    Checkbox::new("check-some", "Some", Check::Some, r).into_any_element(),
                    Checkbox::new("check-off", "Off", false, r).into_any_element(),
                    Checkbox::new("check-no", "Can’t", true, r)
                        .disabled(true)
                        .into_any_element(),
                    focused(
                        Checkbox::new("check-focus", "Focused", true, r),
                        corner::MARK,
                        r,
                    ),
                ],
            ),
            shown(
                r,
                "Segmented",
                [Segmented::new(
                    "segments",
                    "Sort",
                    ["Newest", "Name", "Size"],
                    self.samples.segment,
                    r,
                )
                .on_pick(cx.processor(|view, pick, _, cx| {
                    view.samples.segment = pick;
                    cx.notify();
                }))
                .into_any_element()],
            ),
            titled(
                r,
                "Tab layout",
                super::layout_picker(
                    if self.samples.on { "sidebar" } else { "top" },
                    r,
                    cx.processor(|view, layout: &'static str, _, cx| {
                        view.samples.on = layout == "sidebar";
                        cx.notify();
                    }),
                ),
            ),
            shown(
                r,
                "Color dot",
                [
                    ("blue", vec!["#3B82F6"]),
                    ("white", vec!["#FFFFFF"]),
                    ("dusk", vec!["#F97316", "#EC4899", "#6366F1"]),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (name, colors))| {
                    super::ColorDot::new(name, name, colors, self.samples.card == index, r)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.samples.card = index;
                            cx.notify();
                        }))
                        .into_any_element()
                }),
            ),
            titled(
                r,
                "Radio card",
                div().flex().gap(px(space::ROW)).children(
                    [
                        ("Solid", "The space’s color"),
                        ("Glass", "Shows what’s behind"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, (title, detail))| {
                        RadioCard::new(
                            SharedString::from(title),
                            title,
                            self.samples.card == index,
                            r,
                        )
                        .detail(detail)
                        .picture(
                            div()
                                .h(px(64.))
                                .rounded(px(corner::SMALL))
                                .bg(ink(r.control_pressed)),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.samples.card = index;
                            cx.notify();
                        }))
                    })
                    .chain([RadioCard::new("card-off", "Not here", false, r)
                        .detail("Needs macOS 26")
                        .picture(
                            div()
                                .h(px(64.))
                                .rounded(px(corner::SMALL))
                                .bg(ink(r.control_pressed)),
                        )
                        .disabled(true)]),
                ),
            ),
        ]
    }

    fn fields(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        for field in [&self.empty, &self.filled, &self.search, &self.wrong] {
            style_field(field, r, cx);
        }
        let hint = IconButton::new("field-clear", "xmark", "Clear", r)
            .size(IconButtonSize::Small)
            .on_click(cx.listener(|view, _, _, cx| {
                view.filled.update(cx, |field, cx| field.set_text("", cx));
            }));
        vec![
            titled(r, "Empty", Field::new(&self.empty, r)),
            titled(r, "Filled", Field::new(&self.filled, r).trailing(hint)),
            titled(r, "Search", Field::search(&self.search, r)),
            titled(
                r,
                "Can’t be used",
                Field::new(&self.wrong, r)
                    .problem(Some("Type an address, such as example.com".into())),
            ),
            titled(r, "Disabled", Field::new(&self.filled, r).disabled(true)),
        ]
    }

    fn rows(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let settings = group(
            r,
            [
                Row::new("Show tab previews", r)
                    .detail("Rest the pointer on a tab to see its page")
                    .control(
                        Switch::new("row-switch", "Show tab previews", self.samples.on, r)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.samples.on = !view.samples.on;
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                Row::new("Search engine", r)
                    .control(
                        Select::new("row-select", "Search engine", "Kagi", r)
                            .choices(["Google", "DuckDuckGo", "Kagi"].map(SharedString::from))
                            .size(ButtonSize::Small),
                    )
                    .into_any_element(),
                Row::new("Site rules", r)
                    .detail("Found by a search")
                    .opens()
                    .found(1.)
                    .on_click("row-found", |_, _, _| {})
                    .into_any_element(),
                Row::new("Passwords", r)
                    .icon(Icon::new("key").size(14.).color(ink(r.icon)))
                    .control(Button::new("row-button", "Open", r).size(ButtonSize::Small))
                    .into_any_element(),
                Row::new("Open Bay at login", r)
                    .detail("Automatically open Bay when you sign in")
                    .check(self.samples.on)
                    .on_click("row-check", Self::flip(cx))
                    .into_any_element(),
                Row::new("Sync", r)
                    .detail("Sign in first")
                    .disabled(true)
                    .control(Switch::new("row-off", "Sync", false, r).disabled(true))
                    .into_any_element(),
            ],
        );
        let sites = group(
            r,
            [
                ("Hacker News", "H", "9:41"),
                ("Wikipedia", "W", "9:12"),
                ("Untitled", "", "8:30"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (title, letter, time))| {
                Row::new(title, r)
                    .icon(letter_tile(r, letter, 16.))
                    .control(text(TextRole::Support, r.text_second, time))
                    .selected(self.samples.row == index)
                    .on_click(
                        SharedString::from(title),
                        cx.listener(move |view, _, _, cx| {
                            view.samples.row = index;
                            cx.notify();
                        }),
                    )
                    .into_any_element()
            }),
        );
        let heading =
            |title: &'static str, detail, action| section_header(r, title, detail, action);
        let change = Button::new("section-action", "Change", r)
            .size(ButtonSize::Small)
            .into_any_element();
        vec![
            div()
                .child(heading(
                    "Tabs",
                    Some("How tabs look and behave".into_any_element()),
                    Some(change),
                ))
                .child(settings)
                .into_any_element(),
            div()
                .child(heading("Today", None, None))
                .child(sites)
                .into_any_element(),
        ]
    }

    /// The questions and a panel of tools.
    fn panels(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = self.look.theme(false);
        let dialog = solid_look(SurfaceRole::Dialog, &theme);
        let popover = solid_look(SurfaceRole::Popover, &theme);
        let (d, p) = (&dialog.roles, &popover.roles);
        style_field(&self.filled, p, cx);
        let on = self.samples.on;
        let framed = |look: &SurfaceLook, name: &'static str, width: f32, body: AnyElement| {
            let surface = Surface::new(name, look).child(div().w(px(width)).child(body));
            titled(r, name, div().flex().child(surface))
        };
        let answers = |question: Question, r: &Roles, main: &'static str, kind: ButtonKind| {
            question
                .answer(Button::new(id(&format!("{main}-no")), "Cancel", r))
                .answer(Button::new(main, main, r).kind(kind))
        };
        let ask = answers(
            Question::new("Close 5 tabs?", &dialog)
                .message("You can open them again from History."),
            d,
            "Close 5 Tabs",
            ButtonKind::Destructive,
        );
        let ask_narrow = answers(
            Question::new("Close 120 tabs?", &dialog)
                .message("The answers go under the first button when there’s no room beside it.")
                .lead(Some(Button::new("always-close", "Always Close Tabs", d))),
            d,
            "Close 120 Tabs",
            ButtonKind::Main,
        );
        let form = answers(
            Question::new("Bookmark added", &popover)
                .icon(icon_tile(p, "bookmark"))
                .detail(labelled(p, "Name", Field::new(&self.filled, p), None))
                .detail(well(p).p(px(space::SMALL)).child(text(
                    TextRole::Body,
                    p.text,
                    "What the answer saves",
                )))
                .on_close(|_, _, _| {}),
            p,
            "Done",
            ButtonKind::Main,
        );
        let tools = div()
            .p(px(space::SMALL))
            .child(
                div()
                    .flex()
                    .gap(px(space::LABEL))
                    .child(Tile::new("tile-share", "square.and.arrow.up", "Share", p))
                    .child(
                        Tile::new("tile-on", "bookmark", "Bookmark", p)
                            .on(on)
                            .on_click(Self::flip(cx)),
                    )
                    .child(Tile::new("tile-off", "tv.and.mediabox", "Cast", p).disabled(true)),
            )
            .child(panel_heading(p, "Permissions", None))
            .child(
                MenuRow::new("panel-camera", "Camera", p)
                    .icon("video")
                    .control(
                        Switch::new("panel-camera-switch", "Camera", on, p)
                            .on_click(Self::flip(cx)),
                    ),
            )
            .child(separator(p))
            .child(MenuRow::new("panel-more", "Site Settings", p).icon("gearshape"));
        vec![
            framed(&dialog, "Dialog", 400., ask.into_any_element()),
            framed(
                &dialog,
                "Dialog in a narrow window",
                372.,
                ask_narrow.into_any_element(),
            ),
            framed(
                &popover,
                "Question in a popover",
                340.,
                form.into_any_element(),
            ),
            framed(&popover, "Panel", 280., tools.into_any_element()),
        ]
    }

    fn page_prompts(&self, r: &Roles) -> Vec<AnyElement> {
        let look = solid_look(SurfaceRole::Popover, &self.look.theme(false));
        (self.prompts)(&look)
            .into_iter()
            .map(|(name, prompt)| titled(r, name, prompt))
            .collect()
    }

    fn surfaces(&self, r: &Roles) -> Vec<AnyElement> {
        let theme = self.look.theme(false);
        let depths = Depth::ALL.into_iter().map(|depth| {
            div()
                .size(px(96.))
                .rounded(px(corner::CARD))
                .bg(ink(r.panel))
                .shadow(shadow(depth, r.dark))
                .flex()
                .items_center()
                .justify_center()
                .child(text(TextRole::Support, r.text_second, format!("{depth:?}")))
                .into_any_element()
        });
        vec![
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::WIDE))
                .children(
                    SurfaceRole::ALL.map(|role| {
                        menu("solid", &theme.surface(role, GlassState::Off), "New Tab")
                    }),
                )
                .into_any_element(),
            shown(r, "Depth", depths.collect::<Vec<_>>()),
        ]
    }

    /// Every role over plain colours, with every reason for it to be solid. Glass can't see what the app draws, so a
    /// colour here is placed behind it; `Float over pages` shows it over what's really open.
    fn materials(&self, r: &Roles, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = self.look.theme(true);
        let state = match self.look.material {
            0 => glass_state(&theme, window),
            1 => GlassState::Off,
            2 => GlassState::Accessibility,
            _ => GlassState::Unsupported,
        };
        let space = bay_theme::parse_color(&theme.backdrop.tint_color).unwrap_or(r.accent);
        let grounds = [
            ("White", WHITE),
            ("Black", BLACK),
            ("Space color", space),
            ("Page", r.ground[0]),
        ];
        let mut out = vec![
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::ROW))
                .child(
                    Segmented::new(
                        "gallery-material",
                        "Material",
                        MATERIALS,
                        self.look.material,
                        r,
                    )
                    .on_pick(cx.processor(|view, pick, _, cx| {
                        view.look_at(cx, |look| look.material = pick);
                    })),
                )
                .child(
                    Checkbox::new("gallery-float", "Float over pages", FLOAT.get().open, r)
                        .on_click(|_, _, cx| {
                            let float = FLOAT.get();
                            FLOAT.set(Float {
                                open: !float.open,
                                ..float
                            });
                            cx.refresh_windows();
                        }),
                )
                .into_any_element(),
        ];
        out.extend(SurfaceRole::ALL.map(|role| {
            let look = theme.surface(role, state);
            titled(
                r,
                &format!("{role:?}: {}", showing(&look, state)),
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::ROW))
                    .children(grounds.map(|(name, color)| {
                        div()
                            .p(px(space::GROUP))
                            .rounded(px(corner::CARD))
                            .bg(ink(color))
                            .child(sample(name, &look, name).behind(color))
                    })),
            )
        }));
        out
    }

    fn pages(&self, r: &Roles, cx: &mut Context<Self>) -> Vec<AnyElement> {
        style_field(&self.search, r, cx);
        let clear = |id: &'static str| Button::new(id, "Clear History", r).into_any_element();
        let search = || Some(Field::search(&self.search, r).into_any_element());
        let header = |width: f32, id| {
            div()
                .w(px(width))
                .max_w_full()
                .rounded(px(corner::CARD))
                .border(px(1.))
                .border_color(ink(r.group_edge))
                .child(page_header(
                    r,
                    width,
                    space::PAGE,
                    "History",
                    search(),
                    [clear(id)],
                ))
        };
        let boxed = |content: AnyElement| {
            div()
                .flex_1()
                .min_w(px(220.))
                .h(px(220.))
                .rounded(px(corner::CARD))
                .border(px(1.))
                .border_color(ink(r.group_edge))
                .child(content)
        };
        vec![
            header(700., "page-clear").into_any_element(),
            header(420., "page-clear-narrow").into_any_element(),
            shown(
                r,
                "Tabs",
                [
                    Tab::new("tab-chosen", "clock", "History", true, r).into_any_element(),
                    Tab::new("tab", "arrow.down.circle", "Downloads", false, r).into_any_element(),
                    div()
                        .w(px(64.))
                        .child(Tab::new("tab-stacked", "photo", "Media", true, r).stacked())
                        .into_any_element(),
                ],
            ),
            Self::list_rows(r),
            div()
                .flex()
                .flex_wrap()
                .gap(px(space::BLOCK))
                .child(boxed(
                    Notice::empty("clock", "No history yet", r)
                        .detail("Pages you visit show up here.")
                        .into_any_element(),
                ))
                .child(boxed(
                    Notice::loading("Loading history", r).into_any_element(),
                ))
                .child(boxed(
                    Notice::error("Couldn’t load history", r)
                        .detail("Check your connection, then try again.")
                        .action(Button::new("page-retry", "Try Again", r))
                        .into_any_element(),
                ))
                .into_any_element(),
            shown(
                r,
                "Marks",
                [
                    Spinner::new(r.icon).into_any_element(),
                    key_hint(r, "⇧⌘T").into_any_element(),
                    key_hint(r, "Ctrl+Enter").into_any_element(),
                    letter_tile(r, "B", 16.).into_any_element(),
                    letter_tile(r, "B", 32.).into_any_element(),
                    letter_tile(r, "", 16.).into_any_element(),
                ],
            ),
        ]
    }

    /// A list's rows, in each state.
    fn list_rows(r: &Roles) -> AnyElement {
        let more =
            |id| IconButton::new(id, "ellipsis", "More Actions", r).size(IconButtonSize::Small);
        let tile = || letter_tile(r, "B", space::BLOCK);
        let under_way = |paused| Some(Progress { share: 0.4, paused });
        let rows = [
            ListRow::new("list-plain", "One line", r)
                .lead(tile())
                .beside("example.com")
                .control(more("list-more-1")),
            ListRow::new("list-selected", "Selected, its controls kept", r)
                .lead(tile())
                .selected(true)
                .keep_controls(true)
                .control(more("list-more-2")),
            ListRow::new("list-aimed", "What’s dragged would land here", r).aimed(true),
            ListRow::new("list-going", "Two lines, under way", r)
                .under("example.com · 4 MB of 10 MB")
                .progress(under_way(false)),
            ListRow::new("list-paused", "Two lines, paused", r)
                .under("example.com · Paused")
                .progress(under_way(true)),
            ListRow::new("list-gone", "Its file is gone", r)
                .under("example.com · Deleted")
                .gone(true),
        ];
        let last = rows.len() - 1;
        let rows = rows.into_iter().enumerate().map(|(at, row)| {
            div().child(
                group_slice(r, at == 0, at == last, row)
                    .h_auto()
                    .py(px(space::TIGHT)),
            )
        });
        div().max_w(px(560.)).children(rows).into_any_element()
    }

    fn texts(r: &Roles) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = TextRole::ALL
            .into_iter()
            .map(|role| {
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(space::BLOCK))
                    .child(
                        text(
                            TextRole::Support,
                            r.text_second,
                            format!("{} / {} / {}", role.size(), role.line(), role.weight()),
                        )
                        .w(px(110.)),
                    )
                    .child(text(role, r.text, format!("{role:?}")))
                    .into_any_element()
            })
            .collect();
        out.push(shown(
            r,
            "Colors of text",
            [
                ("Main", r.text),
                ("Second", r.text_second),
                ("Faint", r.text_faint),
                ("Link", r.link),
                ("Problem", r.problem),
            ]
            .map(|(name, color)| text(TextRole::Body, color, name).into_any_element()),
        ));
        out
    }

    fn colors(r: &Roles) -> Vec<AnyElement> {
        let sets: [(&str, Vec<(&str, bay_theme::Rgba)>); 5] = [
            (
                "Main button",
                vec![
                    ("Rest", r.action),
                    ("Hover", r.action_hover),
                    ("Pressed", r.action_pressed),
                ],
            ),
            (
                "Destructive button",
                vec![
                    ("Rest", r.destructive),
                    ("Hover", r.destructive_hover),
                    ("Pressed", r.destructive_pressed),
                ],
            ),
            (
                "Control",
                vec![
                    ("Rest", r.control),
                    ("Hover", r.control_hover),
                    ("Pressed", r.control_pressed),
                    ("Field", r.field),
                    ("Off", r.track),
                    ("On", r.accent),
                ],
            ),
            (
                "Row",
                vec![
                    ("Group", r.group),
                    ("Hovered", r.hovered),
                    ("Selected", r.selected),
                ],
            ),
            (
                "Behind",
                vec![
                    ("Top", r.ground[0]),
                    ("Foot", r.ground[1]),
                    ("Panel", r.panel),
                ],
            ),
        ];
        sets.into_iter()
            .map(|(name, colors)| {
                shown(
                    r,
                    name,
                    colors.into_iter().map(|(name, color)| {
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(space::TIGHT))
                            .child(
                                div()
                                    .size(px(48.))
                                    .rounded(px(corner::CONTROL))
                                    .bg(ink(color))
                                    .border(px(1.))
                                    .border_color(ink(r.group_edge)),
                            )
                            .child(text(TextRole::Badge, r.text_second, name))
                            .into_any_element()
                    }),
                )
            })
            .collect()
    }
}

const WHITE: bay_theme::Rgba = bay_theme::Rgba {
    r: 1.,
    g: 1.,
    b: 1.,
    a: 1.,
};
const BLACK: bay_theme::Rgba = bay_theme::Rgba {
    r: 0.,
    g: 0.,
    b: 0.,
    a: 1.,
};

/// What a surface is really made of, in words.
fn showing(look: &SurfaceLook, state: GlassState) -> String {
    if let Some(tint) = look.tint {
        return format!("Liquid Glass, {:.0}% tint", tint.a * 100.);
    }
    if !look.role.can_be_glass() {
        return "solid, whatever is chosen".to_owned();
    }
    match state {
        GlassState::Off | GlassState::On => "solid, as chosen",
        GlassState::Unsupported => "solid, this window has no glass",
        GlassState::Accessibility => "solid, for Reduce Transparency or Increase Contrast",
    }
    .to_owned()
}

/// A short list of tools on a surface.
fn menu(place: &str, look: &SurfaceLook, first: &'static str) -> Surface {
    let r = &look.roles;
    let name = format!("{place}-{:?}", look.role);
    Surface::new(id(&name), look).child(
        div()
            .w(px(220.))
            .p(px(space::SMALL))
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .child(
                text(TextRole::PanelTitle, r.text, format!("{:?}", look.role))
                    .px(px(space::SMALL))
                    .py(px(space::TIGHT)),
            )
            .child(
                MenuRow::new(id(&format!("{name}-new")), first, r)
                    .icon("plus")
                    .keys("⌘T"),
            )
            .child(
                MenuRow::new(id(&format!("{name}-open")), "Downloads", r)
                    .icon("arrow.down.circle")
                    .detail("2 active")
                    .selected(true),
            )
            .child(
                MenuRow::new(id(&format!("{name}-off")), "Close Split", r)
                    .icon("xmark")
                    .disabled(true),
            ),
    )
}

/// A surface with a little of each text, small enough to set beside others.
fn sample(place: &str, look: &SurfaceLook, name: &'static str) -> Surface {
    let r = &look.roles;
    Surface::new(id(&format!("{place}-{:?}", look.role)), look).child(
        div()
            .w(px(116.))
            .p(px(space::ROW))
            .child(text(TextRole::Label, r.text, name))
            .child(text(TextRole::Support, r.text_second, "Second"))
            .child(text(TextRole::Support, r.text_faint, "Faint")),
    )
}

/// The glass roles floating over whatever a window shows, to judge them over real pages.
#[derive(Clone, Copy, Default)]
struct Float {
    open: bool,
    /// How far open, in place of the motion.
    shown: Option<f32>,
    /// Without anything on them, to measure what they're made of.
    bare: bool,
}

thread_local! {
    /// The gallery opened last.
    static SHOWN: RefCell<Option<(AnyWindowHandle, WeakEntity<Gallery>)>> = const { RefCell::new(None) };
    static FLOAT: Cell<Float> = const { Cell::new(Float { open: false, shown: None, bare: false }) };
}

/// What the open gallery shows of a part, for a picture of it.
pub struct Shown {
    pub window: AnyWindowHandle,
    /// Where the samples are in the window.
    pub bounds: Bounds<Pixels>,
    /// How many pictures it takes to show all of the part.
    pub pages: usize,
}

/// The names of the gallery's parts.
pub fn parts() -> impl Iterator<Item = &'static str> {
    Part::ALL.into_iter().map(|(_, name, _)| name)
}

/// Has the open gallery show nothing but one part's samples, scrolled to `page`: `{"part": "Buttons", "dark": true,
/// "page": 0}`. `None` if no gallery is open or it has no such part. `Shown` is as last drawn.
pub fn show(command: &serde_json::Value, cx: &mut App) -> Option<Shown> {
    let (window, gallery) = SHOWN.with_borrow(Clone::clone)?;
    let (part, ..) = Part::ALL
        .into_iter()
        .find(|(_, name, _)| command["part"] == *name)?;
    let dark = command["dark"].as_bool().unwrap_or(false);
    let page = command["page"].as_u64().unwrap_or(0);
    gallery
        .update(cx, |view, cx| {
            let bounds = view.scroll.bounds();
            let height = f32::from(bounds.size.height).max(1.);
            let rest = f32::from(view.scroll.max_offset().y);
            view.part = part;
            view.bare = true;
            view.look.dark = dark;
            // Glass isn't in a picture of the window.
            view.look.material = 1;
            view.scroll
                .set_offset(point(px(0.), px(-(page as f32 * height).min(rest))));
            cx.notify();
            Shown {
                window,
                bounds,
                pages: 1 + (rest / height).ceil() as usize,
            }
        })
        .ok()
}

/// Sets the floating samples: `{"open": true, "shown": 0.5, "bare": true}`.
pub fn float(command: &serde_json::Value, cx: &mut App) {
    FLOAT.set(Float {
        open: command["open"].as_bool().unwrap_or(false),
        shown: command["shown"].as_f64().map(|shown| shown as f32),
        bare: command["bare"].as_bool().unwrap_or(false),
    });
    cx.refresh_windows();
}

/// The floating samples, over a window's content.
pub fn floating(theme: &Theme, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let float = FLOAT.get();
    let samples = [SurfaceRole::Palette, SurfaceRole::Popover].map(|role| {
        let key = id(&format!("float-{role:?}"));
        let shown = surface_presence(key, role, float.open, window, cx)?;
        let look = surface_look(role, theme, window);
        let surface = if float.bare {
            Surface::new(id(&format!("float-{role:?}-bare")), &look)
                .child(div().w(px(220.)).h(px(160.)))
        } else {
            // A second surface on this one is always solid.
            let inside = surface_look(SurfaceRole::Popover, theme, window);
            menu("float", &look, "New Tab").child(
                div()
                    .p(px(space::ROW))
                    .child(sample("inner", &inside, "Inside")),
            )
        };
        let page = bay_theme::parse_color(theme.page_color()).unwrap_or(WHITE);
        Some(surface.shown(float.shown.unwrap_or(shown)).behind(page))
    });
    samples.iter().any(Option::is_some).then(|| {
        div()
            .absolute()
            .top(px(120.))
            .left(px(420.))
            .flex()
            .items_start()
            .gap(px(space::WIDE))
            .children(samples.into_iter().flatten())
            .into_any_element()
    })
}

fn id(name: &str) -> SharedString {
    SharedString::from(name.to_owned())
}

/// A name over a sample.
fn titled(r: &Roles, name: &str, sample: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(space::SMALL))
        .child(text(TextRole::Support, r.text_second, name.to_owned()))
        .child(sample)
        .into_any_element()
}

/// A name over samples side by side.
fn shown(r: &Roles, name: &str, samples: impl IntoIterator<Item = AnyElement>) -> AnyElement {
    titled(
        r,
        name,
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::BLOCK))
            .children(samples),
    )
}

/// A control as it looks with the keyboard on it.
fn focused(control: impl IntoElement, radius: f32, r: &Roles) -> AnyElement {
    let ring = focus_ring(Ring::Around(radius), r);
    div()
        .relative()
        .flex_none()
        .child(control)
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| ring(bounds, window, cx),
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_tooltips(&self.look.theme(false), window, cx);
        let r = &self.look.roles();
        let samples = match self.part {
            Part::Buttons => self.buttons(r, cx),
            Part::Choices => self.choices(r, cx),
            Part::Fields => self.fields(r, cx),
            Part::Rows => self.rows(r, cx),
            Part::Panels => self.panels(r, cx),
            Part::Prompts => self.page_prompts(r),
            Part::Surfaces => self.surfaces(r),
            Part::Material => self.materials(r, window, cx),
            Part::Pages => self.pages(r, cx),
            Part::Text => Self::texts(r),
            Part::Colors => Self::colors(r),
        };
        let parts = div()
            .flex_none()
            .w(px(168.))
            .p(px(space::ROW))
            .flex()
            .flex_col()
            .gap(px(space::HAIR))
            .child(
                text(TextRole::PanelTitle, r.text, "Design")
                    .px(px(space::SMALL))
                    .pb(px(space::SMALL)),
            )
            .children(Part::ALL.map(|(part, name, icon)| {
                MenuRow::new(id(&format!("part-{name}")), name, r)
                    .icon(icon)
                    .selected(self.part == part)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.part = part;
                        cx.notify();
                    }))
            }));
        let width = if self.look.width == 0 { 760. } else { 340. };
        let ground: gpui::Background = if self.bare {
            // A gradient's grain makes a picture many times larger.
            ink(r.ground[0]).into()
        } else {
            gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(ink(r.ground[0]), 0.),
                gpui::linear_color_stop(ink(r.ground[1]), 1.),
            )
        };
        div()
            .size_full()
            .flex()
            .bg(ground)
            .when(!self.bare, |gallery| gallery.child(parts))
            .child(
                div()
                    .id("gallery")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(space::PAGE))
                    .flex()
                    .flex_col()
                    .gap(px(space::PAGE))
                    .when(!self.bare, |samples| samples.child(self.switches(r, cx)))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(width))
                            .flex()
                            .flex_col()
                            .gap(px(space::GROUP))
                            .children(samples),
                    ),
            )
    }
}
