//! The palette's pieces (commandBar/CommandBarSurface.tsx, CommandBarContent.tsx, Keycaps.tsx, ScopeChip.tsx,
//! CalculationAnswer.tsx): its surface, keycaps, a result row's parts and a site's icon.

use bay_runtime::bar_actions::keycap_tokens;
use bay_runtime::command_bar::presentation::highlights;
use bay_theme::Theme;
use bay_widgets::{Icon, color};
use gpui::{
    AnyElement, App, BoxShadow, FontWeight, ImageSource, IntoElement, ParentElement, RenderOnce,
    Rgba, SharedString, Styled, Window, div, hsla, img, liquid_glass, point, px,
};

/// The palette's surface (PaletteSurface): Liquid Glass in a glass window, else the theme's panel; a hairline edge and
/// a soft shadow either way.
#[derive(IntoElement)]
pub struct PaletteSurface {
    theme: Theme,
    radius: f32,
    children: Vec<AnyElement>,
}

impl PaletteSurface {
    pub fn new(theme: &Theme, radius: f32) -> Self {
        Self {
            theme: theme.clone(),
            radius,
            children: Vec::new(),
        }
    }
}

impl ParentElement for PaletteSurface {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for PaletteSurface {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let glass = cfg!(target_os = "macos") && t.glass && window.liquid_glass_available();
        let shadow = vec![BoxShadow {
            color: hsla(
                0.,
                0.,
                0.,
                match (glass, t.dark) {
                    (true, true) => 0.36,
                    (true, false) => 0.18,
                    (false, true) => 0.40,
                    _ => 0.20,
                },
            ),
            offset: point(px(0.), px(16.)),
            blur_radius: px(36.),
            spread_radius: px(0.),
            inset: false,
        }];
        let radius = px(self.radius);
        // The native Surface draws its hairline on a layer over its content without insetting it; a layout border
        // would push the content down by a whole (rounded) point.
        let edge = div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .border(px(if glass {
                1. / window.scale_factor()
            } else {
                1.
            }))
            .border_color(color(if !glass {
                &t.panel_border
            } else if t.dark {
                "#FFFFFF24"
            } else {
                "#00000020"
            }))
            .pointer_events_none();
        let mac_glass = cfg!(target_os = "macos") && t.glass;
        if glass {
            let tint = if t.dark { "#1E1C24B0" } else { "#F5F4F5B0" };
            return liquid_glass()
                .tint(color(tint))
                .corner_radius(radius)
                .rounded(radius)
                .shadow(shadow)
                .children(self.children)
                .child(edge)
                .into_any_element();
        }
        let fill = match (mac_glass, t.dark) {
            (true, true) => color("#232127D1"),
            (true, false) => color("#FAF9FCD9"),
            (false, _) => color(&t.panel),
        };
        div()
            .rounded(radius)
            .bg(fill)
            .relative()
            .shadow(shadow)
            .children(self.children)
            .child(edge)
            .into_any_element()
    }
}

/// A colour at a fraction of its opacity, as `${color}18` writes it.
fn faded(c: Rgba, alpha: f32) -> Rgba {
    Rgba { a: alpha, ..c }
}

/// A key hint as keycaps (Keycaps): one cap per key, tinted with the row's text colour on a coloured row.
pub fn keycaps(theme: &Theme, hint: &str, tint: Option<Rgba>) -> AnyElement {
    let fill = match tint {
        Some(c) => faded(c, 24. / 255.),
        None => color(if theme.dark { "#FFFFFF12" } else { "#00000009" }),
    };
    let text = tint.unwrap_or_else(|| color(&theme.text_secondary));
    div()
        .flex()
        .flex_none()
        .gap(px(3.))
        .children(keycap_tokens(hint).into_iter().map(|key| {
            div()
                .h(px(20.))
                .min_w(px(20.))
                .px(px(if key.chars().count() == 1 { 4. } else { 6. }))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .bg(fill)
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text)
                .child(SharedString::from(key.to_string()))
        }))
        .into_any_element()
}

/// A section's title over its rows ("Open Tabs", "Recent", "Frequent").
pub fn section_title(theme: &Theme, title: &str, first: bool) -> AnyElement {
    div()
        .h(px(26.))
        .flex_none()
        .px(px(10.))
        .pt(px(if first { 4. } else { 9. }))
        .text_size(px(11.))
        .line_height(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(&theme.text_tertiary))
        .child(SharedString::from(title.to_owned()))
        .into_any_element()
}

/// A site's icon (Favicon): its image, else the bundled letter tile of its host (FaviconFallback), else a globe.
pub fn site_icon(
    image: Option<impl Into<ImageSource>>,
    url: &str,
    size: f32,
    theme: &Theme,
) -> AnyElement {
    if let Some(image) = image {
        return img(image)
            .size(px(size))
            .rounded(px(if size > 18. { 4. } else { 3. }))
            .into_any_element();
    }
    let Some(initial) = host_initial(url) else {
        return div()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new("globe")
                    .size(size - 3.)
                    .color(color(&theme.text_secondary)),
            )
            .into_any_element();
    };
    let tile = (size * 14. / 16.).round();
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(tile))
                .rounded(px(tile * 0.32))
                .bg(color(if theme.dark { "#F7F5FF33" } else { "#00000021" }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px((tile * 0.64).round()))
                .line_height(px(tile))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(&theme.text_secondary))
                .child(SharedString::from(initial)),
        )
        .into_any_element()
}

/// A tab's icon (TabIcon): its own symbol or emoji, else its site's, else nothing for a tab with no page yet.
pub fn tab_icon(
    custom: Option<&str>,
    image: Option<impl Into<ImageSource>>,
    url: &str,
    size: f32,
    theme: &Theme,
) -> AnyElement {
    if let Some(custom) = custom {
        return bay_widgets::space_glyph(Some(custom), "", size, theme);
    }
    if url.is_empty() && image.is_none() {
        return div().size(px(size)).flex_none().into_any_element();
    }
    site_icon(image, url, size, theme)
}

/// The first letter of a page's host, without www., for its tile; none for an address or no host.
pub fn host_initial(url: &str) -> Option<String> {
    let lower = url.to_ascii_lowercase();
    let rest = ["http://", "https://", "ftp://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    if host.is_empty()
        || host.starts_with('[')
        || host.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let host = host.strip_prefix("www.").unwrap_or(host);
    host.chars().next().map(|c| c.to_uppercase().collect())
}

/// A calculation's answer (CalculationAnswer): its sign in a tile, the sum over the answer, and Copy at the end.
pub fn calculation(theme: &Theme, expression: &str, value: &str) -> AnyElement {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(12.))
        .child(
            div()
                .size(px(32.))
                .flex_none()
                .rounded(px(9.))
                .bg(color(&theme.toolbar_hover))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    Icon::new("equal")
                        .size(17.)
                        .color(color(&theme.text_secondary)),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(color(&theme.text_secondary))
                        .child(SharedString::from(expression.to_owned())),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(24.))
                        .line_height(px(29.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color(&theme.text_primary))
                        .child(SharedString::from(value.to_owned())),
                ),
        )
        .into_any_element()
}

pub fn styled(text: String, typed: &str, search: bool) -> gpui::StyledText {
    let ranges = highlights(&text, typed, search);
    gpui::StyledText::new(text).with_highlights(ranges.into_iter().map(|range| {
        (
            range,
            gpui::HighlightStyle {
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )
    }))
}

/// The default translucent secondary colours fall below 4.5:1 on light panels.
/// Use opaque ink on solid surfaces so row highlights cannot wash out the text.
pub fn opaque_theme(theme: &mut std::rc::Rc<Theme>) {
    let t = std::rc::Rc::make_mut(theme);
    t.glass = false;
    t.text_secondary = if t.dark { "#C1C1C6" } else { "#55555C" }.into();
}
