//! The app's own pages, shown in a tab in place of a web page (components/pages): History, Bookmarks and
//! Downloads so far; the Library follows. Each tab showing one keeps its page view, with its search and selection, while
//! the window lives.

pub mod bookmark_dialog;
mod bookmarks;
pub mod clear_data;
pub mod downloads;
pub mod downloads_panel;
mod history;
pub mod tidy_name;

use std::collections::HashMap;

use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::TextInput;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Div, Entity, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px,
};

use crate::app::Shell;
use crate::window::BrowserWindow;

/// The pages a window's tabs show, by tab, and which page each is.
#[derive(Default)]
pub struct Pages(HashMap<String, (&'static str, AnyView)>);

impl Pages {
    /// The view for the tab's page, made the first time it shows.
    pub fn view(
        &mut self,
        shell: &Entity<Shell>,
        window_id: &str,
        tab_id: &str,
        page: &'static str,
        window: &mut Window,
        cx: &mut Context<BrowserWindow>,
    ) -> Option<AnyView> {
        if let Some((shown, view)) = self.0.get(tab_id)
            && *shown == page
        {
            return Some(view.clone());
        }
        let view: AnyView = match page {
            "history" => cx
                .new(|cx| history::HistoryPage::new(shell.clone(), window_id, tab_id, window, cx))
                .into(),
            "bookmarks" => cx
                .new(|cx| bookmarks::BookmarksPage::new(shell.clone(), window_id, window, cx))
                .into(),
            "downloads" => cx
                .new(|cx| downloads::DownloadsPage::new(shell.clone(), window_id, window, cx))
                .into(),
            "library" => cx
                .new(|cx| {
                    crate::library::LibraryPage::new(shell.clone(), window_id, tab_id, window, cx)
                })
                .into(),
            "easel" => cx
                .new(|cx| {
                    crate::easel::EaselPage::new(shell.clone(), window_id, tab_id, window, cx)
                })
                .into(),
            _ => return None,
        };
        self.0.insert(tab_id.to_owned(), (page, view.clone()));
        Some(view)
    }

    /// The view made for the tab's page, if that page has one.
    pub fn get(&self, tab_id: &str, page: &str) -> Option<AnyView> {
        self.0
            .get(tab_id)
            .filter(|(shown, _)| *shown == page)
            .map(|(_, view)| view.clone())
    }

    /// Pages whose tab went or shows something else are let go.
    pub fn keep(&mut self, still: impl Fn(&str, &str) -> bool) {
        self.0.retain(|tab, (page, _)| still(tab, page));
    }
}

/// The window's colours, as its chrome has them.
pub fn page_theme(
    shell: &Entity<Shell>,
    window_id: &str,
    window: &Window,
    cx: &App,
) -> std::rc::Rc<Theme> {
    window_theme(shell, Some(window_id), window, cx)
}

/// The colours of a window's chrome, or of the default space's with no window.
pub fn window_theme(
    shell: &Entity<Shell>,
    window_id: Option<&str>,
    window: &Window,
    cx: &App,
) -> std::rc::Rc<Theme> {
    let look = bay_theme::LookInputs {
        contrast: crate::a11y::increase_contrast(),
        app_dark: matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        ),
        ..Default::default()
    };
    bay_theme::theme_for_rc(&bay_theme::theme_key(
        &shell.read(cx).store,
        window_id,
        None,
        &look,
    ))
}

/// A page's header (PageLayout.tsx PageHeader): its title, the search field in the middle, its actions at the end.
pub fn page_header(
    theme: &Theme,
    title: &str,
    search: AnyElement,
    actions: Vec<AnyElement>,
) -> Div {
    div()
        .h(px(64.))
        .flex_none()
        .flex()
        .items_center()
        .px(px(24.))
        .gap(px(16.))
        .child(
            div()
                .w(px(200.))
                .text_size(px(22.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_primary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .flex_1()
                .flex()
                .justify_center()
                .child(div().w_full().max_w(px(480.)).child(search)),
        )
        .child(
            div()
                .w(px(200.))
                .flex()
                .justify_end()
                .items_center()
                .gap(px(8.))
                .children(actions),
        )
}

/// A page's icon from the engine (Favicon), else its host's initial tile.
pub fn page_favicon(
    shell: &Entity<Shell>,
    profile: &str,
    url: &str,
    icon: Option<&str>,
    theme: &Theme,
    cx: &mut App,
) -> AnyElement {
    match shell.update(cx, |shell, _| shell.engine.favicon(profile, url, icon)) {
        Some(image) => gpui::img(image)
            .size(px(16.))
            .rounded(px(3.))
            .into_any_element(),
        None => favicon_fallback(url, theme),
    }
}

/// "N selected", beside a page's actions while rows are picked.
pub fn selected_count(theme: &Theme, count: usize) -> AnyElement {
    div()
        .text_size(px(12.))
        .text_color(color(&theme.text_secondary))
        .child(SharedString::from(format!("{count} selected")))
        .into_any_element()
}

/// FaviconFallback's host initial tile, while the engine has no icon for the page.
pub fn favicon_fallback(url: &str, theme: &Theme) -> AnyElement {
    if let Some(image) = crate::engine::bundled::site_icon(url, theme.dark) {
        return gpui::img(image).size(px(16.)).into_any_element();
    }
    let initial = bay_runtime::history_page::favicon_initial(url);
    if initial.is_empty() {
        return Icon::new("globe")
            .size(13.)
            .color(color(&theme.text_secondary))
            .into_any_element();
    }
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(14.))
                .rounded(px(4.48))
                .flex()
                .items_center()
                .justify_center()
                .bg(color(if theme.dark { "#F7F5FF33" } else { "#00000021" }))
                .text_size(px(9.))
                .line_height(px(14.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(initial)),
        )
        .into_any_element()
}

/// A page's search field in the window's colours (SearchField).
pub fn style_search(field: &Entity<TextInput>, theme: &Theme, cx: &mut App) {
    field.update(cx, |field, cx| {
        field.style(color(&theme.text_tertiary).into(), 13., cx);
        field.set_metrics(16., 0., cx);
        field.set_ink(
            color(&theme.text_primary).into(),
            color(&theme.selection).into(),
            cx,
        );
    });
}

/// The search field's frame (SearchField): a magnifier and the field in a rounded box.
pub fn search_box(theme: &Theme, field: AnyElement) -> AnyElement {
    let form = form_colors(theme.dark);
    div()
        .h(px(bay_theme::form::SEARCH_HEIGHT))
        .px(px(bay_theme::form::FIELD_PADDING))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(bay_theme::form::SEARCH_RADIUS))
        .bg(color(form.field))
        .border(px(1.))
        .border_color(color(form.field_border))
        .child(
            div()
                .size(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("magnifyingglass")
                        .size(12.)
                        .color(color(&theme.text_secondary)),
                ),
        )
        .child(div().flex_1().min_w_0().text_size(px(13.)).child(field))
        .into_any_element()
}

/// Nothing to list (PageLayout.tsx EmptyState).
pub fn empty_state(theme: &Theme, icon: &str, title: &str, subtitle: Option<&str>) -> AnyElement {
    empty_state_sized(theme, icon, 30., 40., title, subtitle)
}

/// EmptyState with its symbol's size and the box it sits in (History and Downloads 30 in 40, Bookmarks 26 in 36).
pub fn empty_state_sized(
    theme: &Theme,
    icon: &str,
    size: f32,
    frame: f32,
    title: &str,
    subtitle: Option<&str>,
) -> AnyElement {
    empty_lines(
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .pb(px(80.))
            .gap(px(8.))
            .line_height(gpui::relative(1.2))
            .child(
                div()
                    .size(px(frame))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(icon)
                            .size(size)
                            .color(color(&theme.text_tertiary)),
                    ),
            ),
        theme,
        title,
        subtitle,
    )
    .into_any_element()
}

/// EmptyState's title, and its subtitle under it.
pub fn empty_lines(d: Div, theme: &Theme, title: &str, subtitle: Option<&str>) -> Div {
    d.child(
        div()
            .text_size(px(15.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(color(&theme.text_secondary))
            .child(SharedString::from(title.to_owned())),
    )
    .when_some(subtitle, |d, subtitle| {
        d.child(
            div()
                .max_w(px(360.))
                .text_center()
                .text_size(px(13.))
                .text_color(color(&theme.text_tertiary))
                .child(SharedString::from(subtitle.to_owned())),
        )
    })
}

/// A push button (settings/controls.tsx Button): plain, or the accent's for the primary action.
pub fn button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<Div> {
    button_frame(id, primary, theme)
        .aria_label(SharedString::from(title.to_owned()))
        .child(SharedString::from(title.to_owned()))
}

/// A push button's box, fills and type, without its title.
fn button_frame(id: impl Into<gpui::ElementId>, primary: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    let (bg, hover, pressed, text) = if primary {
        (
            color(form.accent),
            color(form.accent),
            color("#0060D0"),
            gpui::white().into(),
        )
    } else {
        (
            color(form.control),
            color(form.control_hover),
            color(form.control_pressed),
            color(&theme.text_primary),
        )
    };
    div()
        .id(id.into())
        .flex_none()
        .h(px(22.))
        .px(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .rounded(px(5.5))
        .bg(bg)
        .when(!primary, |d| {
            d.border(px(1.)).border_color(color(form.control_border))
        })
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .text_size(px(13.))
        .text_color(text)
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
}

/// A push button with a symbol before its title (Button's `icon`).
pub fn icon_text_button(
    id: impl Into<gpui::ElementId>,
    title: &str,
    icon: &str,
    theme: &Theme,
) -> Stateful<Div> {
    let ink = color(&theme.text_primary);
    button_frame(id, false, theme)
        .child(
            div()
                .size(px(13.))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).size(11.).color(ink)),
        )
        .child(SharedString::from(title.to_owned()))
}

/// A small square button with a symbol (ui/primitives IconButton): the toolbar's hover and pressed fills.
pub fn icon_button(
    id: impl Into<SharedString>,
    icon: &str,
    size: f32,
    boxed: f32,
    radius: f32,
    tooltip: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let (hover, pressed) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    div()
        .id(id.into())
        .tooltip(bay_widgets::tooltip(tooltip))
        .flex_none()
        .size(px(boxed))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .role(gpui::Role::Button)
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .aria_label(tooltip)
        .child(Icon::new(icon).size(size).color(color(&theme.icon)))
}

/// A pop-up button (settings/controls.tsx PopUp): the chosen option's title and the accent's chevrons. The caller
/// shows the options' menu on a click.
pub fn pop_up(
    id: impl Into<gpui::ElementId>,
    title: &str,
    min_width: f32,
    theme: &Theme,
) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .min_w(px(min_width))
        .h(px(22.))
        .pl(px(9.))
        .pr(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(5.5))
        .bg(color(form.control))
        .hover(|d| d.bg(color(form.control_hover)))
        .active(|d| d.bg(color(form.control_pressed)))
        .border(px(1.))
        .border_color(color(form.control_border))
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(
            if title.is_empty() {
                "Choose an option"
            } else {
                title
            }
            .to_owned(),
        ))
        .aria_value(SharedString::from(title.to_owned()))
        .focusable()
        .tab_stop(true)
        .keyboard_click_on_key_down()
        .on_focus_visible_paint(crate::a11y::focus_ring(theme.dark))
        .child(
            div()
                .flex_1()
                .truncate()
                .text_size(px(13.))
                .text_color(color(&theme.text_primary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .size(px(16.))
                .rounded(px(4.))
                .bg(color(form.accent))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("chevron.up.chevron.down")
                        .size(8.)
                        .weight(700)
                        .color(gpui::white().into()),
                ),
        )
}

/// A checkbox (settings/controls.tsx Checkbox).
pub fn checkbox(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    checkbox_mark(id, on, theme)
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
}

/// The check's drawing when a labelled parent row owns its accessibility and input.
pub fn checkbox_mark(id: impl Into<gpui::ElementId>, on: bool, theme: &Theme) -> Stateful<Div> {
    let form = form_colors(theme.dark);
    div()
        .id(id.into())
        .size(px(14.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.5))
        .when(on, |d| d.bg(color(form.accent)))
        .when(!on, |d| {
            d.border(px(1.))
                .border_color(color(form.control_border))
                .bg(color(form.control))
        })
        .when(on, |d| {
            d.child(
                Icon::new("checkmark")
                    .size(9.)
                    .weight(700)
                    .color(gpui::white().into()),
            )
        })
}

/// Shows a menu in the window; its choice comes back while the shell and the window are still there.
pub fn window_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Entity<Shell>, &str, Option<&str>, &mut App) + 'static,
) {
    let Some(origin) = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id)
    else {
        return;
    };
    let (weak, window_id) = (shell.downgrade(), window_id.to_owned());
    origin.show(items, cx, move |answer, cx| {
        let Ok(choice) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        if shell.read(cx).store.windows.contains_key(&window_id) {
            chosen(&shell, &window_id, choice.as_deref(), cx);
        }
    });
}

/// As `window_menu`, but missing/closed parents and menu failures complete as cancellation.
pub(crate) fn window_menu_result(
    shell: &Entity<Shell>,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    chosen: impl FnOnce(&Entity<Shell>, &str, Option<&str>, &mut App) + 'static,
) {
    let origin = crate::platform::menus::MenuParent::for_browser(shell.read(cx), window_id);
    let (shell, window_id) = (shell.clone(), window_id.to_owned());
    let finish = move |answer: crate::platform::menus::MenuResult, cx: &mut App| {
        let choice = answer.ok().flatten();
        let current = shell.read(cx).store.windows.contains_key(&window_id);
        chosen(
            &shell,
            &window_id,
            choice.as_deref().filter(|_| current),
            cx,
        );
    };
    match origin {
        Some(origin) => origin.show(items, cx, finish),
        None => finish(Ok(None), cx),
    }
}

/// Opens `url` from a page as the click's modifiers ask (bookmarks/actions.ts openModeFor, openUrl).
pub fn open_from_page(
    shell: &Entity<Shell>,
    window_id: &str,
    url: &str,
    mode: bay_runtime::open::OpenMode,
    cx: &mut App,
) {
    let (w, url) = (window_id.to_owned(), url.to_owned());
    crate::app::update_store(shell, cx, |b| {
        bay_runtime::open::open_url(b, &url, Some(&w), mode)
    });
}
