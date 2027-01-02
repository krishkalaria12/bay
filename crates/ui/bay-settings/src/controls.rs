//! The settings' form pieces over the shared controls (bay_widgets::ui): headings, groups and rows that can be searched
//! for, and rows that change one of the store's settings.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use bay_runtime::settings_nav::{Page, Setting};
use bay_theme::Rgba;
use bay_theme::design::{Roles, TextRole, space};
use bay_widgets::text_input::TextInput;
use bay_widgets::ui::{
    self, ButtonSize, IconButton, IconButtonSize, LongRows, Row, Select, Switch, ink,
};
use bay_widgets::{Icon, MenuItem};
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement,
    Pixels, SharedString, Styled, Window, div, prelude::FluentBuilder, px,
};
use serde_json::Value;

use crate::{Host, SettingsWindow, kit};

thread_local! {
    /// The setting a search led to, and where its row was last drawn.
    static MARK: Cell<Option<Mark>> = const { Cell::new(None) };
    static BOUNDS: RefCell<BTreeMap<String, Bounds<Pixels>>> = const { RefCell::new(BTreeMap::new()) };
    /// The long group's top, its rows' height and the rows.
    static LONG_ROWS: RefCell<Option<(Pixels, f32, Rc<LongRows>)>> = const { RefCell::new(None) };
    static FIELDS: RefCell<Vec<gpui::WeakEntity<TextInput>>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy)]
struct Mark {
    setting: Setting,
    /// How strong its tint is, from 0 to 1.
    strength: f32,
    row: Option<Bounds<Pixels>>,
}

/// What a row or section is called. Named by its setting, a search can lead to it.
pub struct Title {
    words: SharedString,
    setting: Option<Setting>,
}

impl Title {
    /// A setting whose row goes by other words for now.
    pub fn named(setting: Setting, words: impl Into<SharedString>) -> Self {
        Self {
            words: words.into(),
            setting: Some(setting),
        }
    }

    fn mark(&self) -> Option<Mark> {
        MARK.get().filter(|mark| self.setting == Some(mark.setting))
    }
}

impl From<Setting> for Title {
    fn from(setting: Setting) -> Self {
        Self::named(setting, setting.title())
    }
}

impl From<SharedString> for Title {
    fn from(words: SharedString) -> Self {
        Self {
            words,
            setting: None,
        }
    }
}

impl From<&str> for Title {
    fn from(words: &str) -> Self {
        SharedString::from(words.to_owned()).into()
    }
}

impl From<&String> for Title {
    fn from(words: &String) -> Self {
        words.as_str().into()
    }
}

impl From<String> for Title {
    fn from(words: String) -> Self {
        SharedString::from(words).into()
    }
}

pub fn remember_field(field: &Entity<TextInput>) {
    FIELDS.with_borrow_mut(|fields| fields.push(field.downgrade()));
}

/// Gives every field made in Settings this look.
pub fn style_fields(roles: &Roles, cx: &mut App) {
    FIELDS.with_borrow_mut(|fields| {
        fields.retain(|field| {
            let Some(field) = field.upgrade() else {
                return false;
            };
            ui::style_field(&field, roles, cx);
            field.update(cx, |field, cx| field.set_tab_navigation(true, cx));
            true
        })
    });
}

/// Layout measurements for the background harness, with no input or field contents.
pub fn geometry() -> Value {
    BOUNDS.with_borrow(|bounds| Value::Object(bounds.iter().map(|(id, b)| {
        (id.clone(), serde_json::json!({"x": f32::from(b.left()), "y": f32::from(b.top()), "width": f32::from(b.size.width), "height": f32::from(b.size.height)}))
    }).collect()))
}

/// Translate the same probes used by search into the pane's unscrolled coordinates.
pub fn row_tops(scroll: &gpui::ScrollHandle) -> Vec<(RowKey, f32)> {
    let origin = scroll.bounds().top() + scroll.offset().y;
    let mut rows = BOUNDS.with_borrow(|bounds| {
        bounds
            .iter()
            .filter(|(id, _)| id.starts_with("row-") || id.starts_with("section-"))
            .map(|(id, bounds)| (RowKey::Named(id.clone()), f32::from(bounds.top() - origin)))
            .collect::<Vec<_>>()
    });
    // All of a long group's rows have a place, made or not: the scroll may be kept by one that isn't yet.
    LONG_ROWS.with_borrow(|long| {
        if let Some((top, height, listed)) = long {
            // The original row probe measures inside the button's outer margin.
            let top = f32::from(*top - origin) + space::TIGHT;
            let place = |at| top + at as f32 * ui::stride(*height);
            let listed = listed.keys().iter().enumerate();
            rows.extend(listed.map(|(at, key)| (RowKey::Listed(*key), place(at))));
        }
    });
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    rows
}

/// What tells a row from the pane's others.
#[derive(Hash)]
pub enum RowKey {
    Named(String),
    Listed(u64),
}

/// A new frame measures its own rows.
pub fn forget_geometry() {
    BOUNDS.with_borrow_mut(BTreeMap::clear);
    LONG_ROWS.set(None);
}

pub fn probe(id: impl Into<String>) -> AnyElement {
    let id = id.into();
    measured(move |bounds| {
        BOUNDS.with_borrow_mut(|all| all.insert(id.clone(), bounds));
    })
}

fn measured(record: impl Fn(Bounds<Pixels>) + 'static) -> AnyElement {
    gpui::canvas(move |bounds, _, _| record(bounds), |_, (), _, _| {})
        .absolute()
        .inset_0()
        .into_any_element()
}

/// Marks a setting's row or heading (None: none), which hasn't been drawn since.
pub fn set_mark(setting: Option<Setting>) {
    MARK.set(setting.map(|setting| Mark {
        setting,
        strength: 1.,
        row: None,
    }));
}

/// How strong the mark's tint is from now on, from 0 to 1.
pub fn fade_mark(strength: f32) {
    MARK.set(MARK.get().map(|mark| Mark { strength, ..mark }));
}

/// Where the marked setting was drawn, once it has been.
pub fn mark_bounds() -> Option<Bounds<Pixels>> {
    MARK.get().and_then(|mark| mark.row)
}

/// The marked setting, for the development harness.
pub fn marked() -> Option<(Setting, f32)> {
    MARK.get().map(|mark| (mark.setting, mark.strength))
}

/// Measures what carries `title`, for the scrolling and the mark.
fn placed(kind: &str, title: &Title, shown: impl IntoElement) -> Div {
    div()
        .relative()
        .child(probe(format!("{kind}-{}", title.words)))
        .when(title.mark().is_some(), |d| {
            d.child(measured(|bounds| {
                MARK.set(MARK.get().map(|mark| Mark {
                    row: Some(bounds),
                    ..mark
                }));
            }))
        })
        .child(shown)
}

/// Text in a role and colour, for elements beside words.
pub fn text_in(role: TextRole, color: Rgba) -> Div {
    ui::typed(div(), role).text_color(ink(color))
}

/// A box that centres what it holds.
pub fn centered() -> Div {
    div().flex().items_center().justify_center()
}

/// A section's title over its group, with what it's for under it.
pub fn section_header(
    roles: &Roles,
    title: impl Into<Title>,
    description: Option<&str>,
) -> AnyElement {
    let text = description.map(|text| SharedString::from(text.to_owned()).into_any_element());
    section_header_action(roles, title, text, None)
}

/// A section's title over a description that's more than plain text, with an action at its end.
pub fn section_header_action(
    roles: &Roles,
    title: impl Into<Title>,
    description: Option<AnyElement>,
    action: Option<AnyElement>,
) -> AnyElement {
    let title = title.into();
    let shown = ui::section_header(roles, title.words.clone(), description, action);
    let tint = title.mark().map(|mark| {
        ui::found_tint(roles, 0., mark.strength)
            .top(px(-space::TIGHT))
            .bottom(px(space::TIGHT))
    });
    placed("section", &title, shown)
        .mt(px(FIRST))
        .children(tint)
        .into_any_element()
}

/// How far what a page starts with is from its top, and a heading from the group before it.
const FIRST: f32 = space::PAGE;

/// Rows in a rounded box, a hairline between each.
pub fn group(roles: &Roles, rows: Vec<AnyElement>) -> AnyElement {
    ui::group(roles, rows).into_any_element()
}

/// A group of many rows of one height, of which only those in view are made. The page has at most one.
pub fn long_group(
    roles: &Roles,
    rows: Rc<LongRows>,
    height: f32,
    row: impl Fn(usize, &mut Window, &mut App) -> AnyElement + 'static,
) -> AnyElement {
    let listed = rows.clone();
    ui::long_group(roles, rows, height, row)
        .relative()
        .child(measured(move |bounds| {
            LONG_ROWS.set(Some((bounds.top(), height, listed.clone())));
        }))
        .into_any_element()
}

/// A group that comes straight after another, or after cards, with no title between.
pub fn next_group(roles: &Roles, rows: Vec<AnyElement>) -> AnyElement {
    ui::group(roles, rows).mt(px(space::ROW)).into_any_element()
}

/// What a page starts with when it isn't a heading.
pub fn first(shown: Div) -> Div {
    shown.mt(px(FIRST))
}

/// What a group says when it has nothing to list, and how it comes to have something.
pub fn empty_row(roles: &Roles, words: &str, detail: Option<&str>) -> AnyElement {
    div()
        .px(px(space::ROW))
        .py(px(space::BLOCK))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(space::HAIR))
        .text_center()
        .child(ui::text(
            TextRole::Body,
            roles.text_second,
            words.to_owned(),
        ))
        .children(
            detail.map(|detail| ui::text(TextRole::Support, roles.text_second, detail.to_owned())),
        )
        .into_any_element()
}

/// What a group says until what it lists has been read.
pub fn loading_row(roles: &Roles) -> AnyElement {
    empty_row(roles, "Loading…", None)
}

/// A group of rows, or its empty state when `items` is empty.
pub fn list_group<T>(
    roles: &Roles,
    items: Vec<T>,
    empty: (&str, Option<&str>),
    row: impl FnMut(T) -> AnyElement,
) -> AnyElement {
    let rows = if items.is_empty() {
        vec![empty_row(roles, empty.0, empty.1)]
    } else {
        items.into_iter().map(row).collect()
    };
    group(roles, rows)
}

/// A group backed by an async load: loading, retry on failure, empty state, or rows.
pub fn loaded_list_group<T>(
    roles: &Roles,
    loaded: Option<Option<Vec<T>>>,
    empty: (&str, Option<&str>),
    cx: &mut Context<SettingsWindow>,
    retry: impl FnOnce(&mut Context<SettingsWindow>) -> AnyElement,
    mut row: impl FnMut(T, &mut Context<SettingsWindow>) -> AnyElement,
) -> AnyElement {
    match loaded {
        None => group(roles, vec![loading_row(roles)]),
        Some(None) => group(roles, vec![retry(cx)]),
        Some(Some(items)) => list_group(roles, items, empty, |item| row(item, cx)),
    }
}

/// Controls laid side by side with the standard small gap.
pub fn action_row(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(space::SMALL))
        .children(children)
        .into_any_element()
}

/// A symbol centered in a fixed box so row titles align.
pub fn icon_box(width: f32, height: f32, name: &str, size: f32, color: Rgba) -> AnyElement {
    centered()
        .w(px(width))
        .h(px(height))
        .flex_none()
        .child(Icon::new(name).size(size).color(ink(color)))
        .into_any_element()
}

/// A sheet's title, optionally preceded by an icon or followed by an action.
pub fn sheet_header(
    title: impl Into<SharedString>,
    leading: Option<AnyElement>,
    trailing: Option<AnyElement>,
) -> AnyElement {
    let title = kit::sheet_title(title);
    if leading.is_none() && trailing.is_none() {
        return title;
    }
    let gap = if trailing.is_some() {
        space::SMALL
    } else {
        space::ITEM
    };
    div()
        .flex()
        .items_center()
        .gap(px(gap))
        .children(leading)
        .child(if trailing.is_some() {
            div().flex_1().min_w_0().child(title).into_any_element()
        } else {
            title
        })
        .children(trailing)
        .into_any_element()
}

/// A support or problem note in a sheet, spaced `top` below what's above it.
pub fn sheet_note(roles: &Roles, text: &str, problem: bool, top: f32) -> AnyElement {
    let color = if problem {
        roles.problem
    } else {
        roles.text_second
    };
    kit::note(text, color).mt(px(top)).into_any_element()
}

/// A problem note when `error` is present and non-empty.
pub fn sheet_error(roles: &Roles, error: Option<&str>, top: f32) -> Option<AnyElement> {
    error
        .filter(|e| !e.is_empty())
        .map(|e| sheet_note(roles, e, true, top))
}

/// Builds sheet footer buttons bound to `roles` and `cx`.
pub struct SheetActions<'a, 'b, 'c> {
    pub roles: &'a Roles,
    pub cx: &'b mut Context<'c, SettingsWindow>,
}

impl<'a, 'b, 'c> SheetActions<'a, 'b, 'c> {
    pub fn new(roles: &'a Roles, cx: &'b mut Context<'c, SettingsWindow>) -> Self {
        Self { roles, cx }
    }

    pub fn btn(
        &mut self,
        id: &'static str,
        title: &str,
        kind: kit::Kind,
        enabled: bool,
        press: impl Fn(&mut SettingsWindow, &mut Context<SettingsWindow>) + 'static,
    ) -> AnyElement {
        let on_click = self.cx.listener(move |v, _, _, cx| press(v, cx));
        kit::sheet_action(id, title, kind, enabled, self.roles, on_click)
    }
}

/// Shows a native menu and delivers the chosen item ID back to SettingsWindow.
pub fn menu_in_view(
    window: &Window,
    items: Vec<MenuItem>,
    cx: &mut Context<SettingsWindow>,
    chosen: impl FnOnce(&mut SettingsWindow, &str, &mut Context<SettingsWindow>) + 'static,
) {
    let this = cx.weak_entity();
    bay_platform::menus::show(window, items, cx, move |answer, cx| {
        if let Ok(Some(choice)) = answer {
            let _ = this.update(cx, |view, cx| chosen(view, &choice, cx));
        }
    });
}

/// A row that opens one of Settings' pages, named as the page is: what it's for, and how it's set at its end.
pub fn page_row(
    roles: &Roles,
    page: &'static str,
    detail: Option<&str>,
    value: Option<String>,
    cx: &mut Context<SettingsWindow>,
) -> AnyElement {
    let title = Page::of(page).title;
    let value = value.map(SharedString::from);
    row_with(roles, title, |row| {
        described(row, detail, None)
            .when_some(value, |row, value| {
                row.status(value.clone()).control(
                    text_in(TextRole::Body, roles.text_second)
                        .flex_none()
                        .child(value),
                )
            })
            .opens()
            .on_click(
                SharedString::from(format!("open-{page}")),
                cx.listener(move |this, _, _, cx| this.go(page, cx)),
            )
    })
}

/// How many of a page's switches are on, for the row that opens it.
pub fn count_on(on: impl IntoIterator<Item = bool>) -> String {
    match on.into_iter().filter(|on| *on).count() {
        0 => "Off".to_owned(),
        count => format!("{count} on"),
    }
}

/// A row made with `build`: its words, its control, or what a click on it does.
pub fn row_with(
    roles: &Roles,
    title: impl Into<Title>,
    build: impl FnOnce(Row) -> Row,
) -> AnyElement {
    let title = title.into();
    let strength = title.mark().map_or(0., |mark| mark.strength);
    let row = build(Row::new(title.words.clone(), roles)).found(strength);
    placed("row", &title, row).into_any_element()
}

fn described(row: Row, description: Option<&str>, control: Option<AnyElement>) -> Row {
    row.when_some(description, |row, text| {
        row.detail(SharedString::from(text.to_owned()))
    })
    .when_some(control, Row::control)
}

/// A row: its title and what it does on the left, its control on the right.
pub fn row(
    roles: &Roles,
    title: impl Into<Title>,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    row_with(roles, title, |row| described(row, description, control))
}

/// Expose a status even when there is no interactive control to carry its label.
pub fn status_row(
    roles: &Roles,
    title: impl Into<Title>,
    status: &str,
    control: Option<AnyElement>,
) -> AnyElement {
    row_with(roles, title, |row| {
        described(row, Some(status), control).status(status.to_owned())
    })
}

/// A row with an icon before its title.
pub fn icon_row(
    roles: &Roles,
    icon: AnyElement,
    title: impl Into<Title>,
    description: Option<&str>,
    control: Option<AnyElement>,
) -> AnyElement {
    row_with(roles, title, |row| {
        described(row, description, control).icon(centered().flex_none().min_w(px(16.)).child(icon))
    })
}

/// A row whose switch, labelled with the row's title, hears clicks while it's on.
pub fn switch_row(
    roles: &Roles,
    id: impl Into<gpui::ElementId>,
    title: impl Into<Title>,
    description: Option<&str>,
    on: bool,
    enabled: bool,
    click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut App) + 'static,
) -> AnyElement {
    let title = title.into();
    let switch = Switch::new(id, title.words.clone(), on, roles)
        .about(description.map(|text| SharedString::from(text.to_owned())))
        .disabled(!enabled)
        .on_click(click)
        .into_any_element();
    row(roles, title, description, Some(switch))
}

/// A setting's value as a switch reads it.
pub fn setting_on(host: &Host, key: &str, cx: &App) -> bool {
    host.store(cx).settings.flag(key) == Some(true)
}

/// Writes a setting (updateSettings).
pub fn set_setting(host: &Host, key: &str, value: Value, cx: &mut App) {
    let key = key.to_owned();
    host.edit(cx, |b| b.update_settings([(key, value)]));
}

/// A row whose switch turns a setting on and off.
pub fn setting_toggle(
    host: &Host,
    roles: &Roles,
    key: &'static str,
    title: impl Into<Title>,
    description: Option<&str>,
    cx: &App,
) -> AnyElement {
    let on = setting_on(host, key, cx);
    let host = host.clone();
    let id = SharedString::from(format!("setting-{key}"));
    switch_row(roles, id, title, description, on, true, move |_, _, cx| {
        set_setting(&host, key, Value::Bool(!on), cx)
    })
}

/// A row with a pop-up of choices for a setting: `options` are (value, title).
pub fn setting_pop_up(
    host: &Host,
    roles: &Roles,
    key: &'static str,
    title: impl Into<Title>,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    cx: &App,
) -> AnyElement {
    let current = host
        .store(cx)
        .settings
        .str(key)
        .unwrap_or_default()
        .to_owned();
    let host = host.clone();
    pop_up_row(
        roles,
        title,
        description,
        options,
        &current,
        move |value, cx| set_setting(&host, key, Value::String(value.to_owned()), cx),
    )
}

/// A row with a pop-up of `options`, `current` chosen; `chosen` hears a different one.
pub fn pop_up_row(
    roles: &Roles,
    title: impl Into<Title>,
    description: Option<&str>,
    options: &'static [(&'static str, &'static str)],
    current: &str,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> AnyElement {
    let title = title.into();
    let options = options
        .iter()
        .map(|(value, title)| Choice::Option((*value).to_owned(), (*title).to_owned()))
        .collect();
    let control = pop_up_control(
        format!("popup-{}", title.words),
        title.words.clone(),
        options,
        current,
        roles,
        chosen,
    )
    .about(description.map(|text| SharedString::from(text.to_owned())))
    .into_any_element();
    row(roles, title, description, Some(control))
}

/// An option of a pop-up made at run time: (value, title), or a line between options.
pub enum Choice {
    Option(String, String),
    Separator,
}

impl From<(String, String)> for Choice {
    fn from((value, title): (String, String)) -> Self {
        Self::Option(value, title)
    }
}

/// A pop-up of `options` in a row, `current` chosen; `chosen` hears a different one. `name` says what it chooses.
pub fn pop_up_control(
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    options: Vec<Choice>,
    current: &str,
    roles: &Roles,
    chosen: impl Fn(&str, &mut App) + 'static,
) -> Select {
    let chosen = std::rc::Rc::new(chosen);
    let titles = |wanted: Option<&str>| -> Vec<SharedString> {
        options
            .iter()
            .filter_map(|choice| match choice {
                Choice::Option(value, title) if wanted.is_none_or(|wanted| wanted == value) => {
                    Some(title.clone().into())
                }
                _ => None,
            })
            .collect()
    };
    let shown = titles(Some(current)).pop().unwrap_or_default();
    let all = titles(None);
    let current = current.to_owned();
    Select::new(id.into(), name, shown, roles)
        .size(ButtonSize::Small)
        .choices(all)
        .on_click(move |_, window, cx| {
            let items: Vec<MenuItem> = options
                .iter()
                .map(|choice| match choice {
                    Choice::Option(value, title) => {
                        MenuItem::action(value.clone(), title.clone()).checked(*value == current)
                    }
                    Choice::Separator => MenuItem::separator(),
                })
                .collect();
            let (chosen, current) = (chosen.clone(), current.clone());
            bay_platform::menus::show(window, items, cx, move |answer, cx| {
                if let Ok(Some(choice)) = answer
                    && choice != current
                {
                    chosen(&choice, cx);
                }
            });
        })
}

/// A text field's box, `width` wide or the row's.
pub fn field_box(roles: &Roles, field: &Entity<TextInput>, width: Option<f32>) -> AnyElement {
    let field = ui::Field::new(field, roles);
    match width {
        Some(width) => div().w(px(width)).child(field).into_any_element(),
        None => field.into_any_element(),
    }
}

/// A search field with its clear button; Escape clears it too.
pub fn search_field(roles: &Roles, field: &Entity<TextInput>, cx: &mut App) -> AnyElement {
    ui::style_field(field, roles, cx);
    let empty = field.read(cx).text().is_empty();
    let clear = (!empty).then(|| {
        let field = field.clone();
        IconButton::new(
            SharedString::from(format!("settings-search-clear-{:?}", field.entity_id())),
            "xmark.circle.fill",
            "Clear",
            roles,
        )
        .size(IconButtonSize::Small)
        .on_click(move |_, _, cx| field.update(cx, |field, cx| field.set_text("", cx)))
    });
    let escape = field.clone();
    div()
        .on_key_down(move |event: &gpui::KeyDownEvent, _, cx| {
            if event.keystroke.key == "escape" && !escape.read(cx).text().is_empty() {
                escape.update(cx, |field, cx| field.set_text("", cx));
                cx.stop_propagation();
            }
        })
        .child(
            ui::Field::search(field, roles).when_some(clear, |field, clear| field.trailing(clear)),
        )
        .into_any_element()
}
