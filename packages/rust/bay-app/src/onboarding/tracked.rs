//! Single-line onboarding labels with the React source's letter spacing.

use std::sync::Arc;

use gpui::{
    App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId, Pixels,
    ShapedLine, SharedString, Style, TextAlign, Window, px,
};

pub fn label(text: &str, spacing: f32) -> TrackedLabel {
    TrackedLabel {
        text: text.to_owned().into(),
        spacing,
    }
}

pub struct TrackedLabel {
    text: SharedString,
    spacing: f32,
}

impl Element for TrackedLabel {
    type RequestLayoutState = (ShapedLine, Pixels);
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name(self.text.clone()))
    }
    fn a11y_role(&self) -> Option<gpui::Role> {
        Some(gpui::Role::Label)
    }
    fn write_a11y_info(&self, node: &mut gpui::accesskit::Node) {
        node.set_value(self.text.to_string());
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let height = style.line_height_in_pixels(window.rem_size());
        let mut line = window.text_system().shape_line(
            self.text.clone(),
            font_size,
            &[style.to_run(self.text.len())],
            None,
        );
        let mut runs = line.runs.clone();
        for run in &mut runs {
            for glyph in &mut run.glyphs {
                glyph.position.x +=
                    px(self.spacing * self.text[..glyph.index].chars().count() as f32);
            }
        }
        let layout = gpui::LineLayout {
            font_size: line.font_size,
            width: (line.width + px(self.spacing * self.text.chars().count() as f32)).max(px(0.)),
            ascent: line.ascent,
            descent: line.descent,
            runs,
            len: line.len,
        };
        let destination: &mut Arc<gpui::LineLayout> = &mut line;
        *destination = Arc::new(layout);
        let mut layout_style = Style::default();
        layout_style.size.width = line.width.into();
        layout_style.size.height = height.into();
        (window.request_layout(layout_style, [], cx), (line, height))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = state
            .0
            .paint(bounds.origin, state.1, TextAlign::Left, None, window, cx);
    }
}
