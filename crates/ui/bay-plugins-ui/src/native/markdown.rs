//! A local, non-interactive Markdown subset. Links, HTML and image references
//! stay literal. A single styled run tree bounds GPUI elements independently
//! of the number of lines.
use bay_theme::design::Roles;
use bay_widgets::ui::ink;
use gpui::{FontWeight, HighlightStyle, StyledText};

pub(super) fn styled(source: &str, r: &Roles) -> StyledText {
    let (out, highlights) = parse(source, r);
    StyledText::new(out).with_highlights(highlights)
}

type Span = (std::ops::Range<usize>, HighlightStyle);

fn parse(source: &str, r: &Roles) -> (String, Vec<Span>) {
    let mut out = String::with_capacity(source.len());
    let mut highlights = Vec::new();
    let strong = HighlightStyle {
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    let code = HighlightStyle {
        background_color: Some(ink(r.control).into()),
        ..Default::default()
    };
    let quote = HighlightStyle {
        color: Some(ink(r.text_second).into()),
        ..Default::default()
    };
    for (i, line) in source.lines().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let mut rest = line;
        let heading = line.trim_start_matches('#');
        if (1..=6).contains(&(line.len() - heading.len())) && heading.starts_with(' ') {
            let start = out.len();
            out.push_str(heading.trim_start());
            if start < out.len() {
                highlights.push((start..out.len(), strong));
            }
            continue;
        }
        if let Some(block) = line.strip_prefix("> ") {
            let start = out.len();
            out.push_str("│ ");
            out.push_str(block);
            highlights.push((start..out.len(), quote));
            continue;
        }
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push_str("• ");
            rest = item;
        }
        while let Some(i) = rest.find(['*', '`']) {
            out.push_str(&rest[..i]);
            rest = &rest[i..];
            let (marker, style) = if rest.starts_with("**") {
                ("**", strong)
            } else if rest.starts_with('`') {
                ("`", code)
            } else {
                out.push('*');
                rest = &rest[1..];
                continue;
            };
            let after = &rest[marker.len()..];
            let Some((span, tail)) = after.split_once(marker) else {
                out.push_str(marker);
                rest = after;
                continue;
            };
            let start = out.len();
            out.push_str(span);
            if start < out.len() {
                highlights.push((start..out.len(), style));
            }
            rest = tail;
        }
        out.push_str(rest);
    }
    (out, highlights)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multibyte_spans_are_disjoint_and_external_content_is_literal() {
        let source =
            "# Café\n- **二** and `🔑`\n> text\n![icon](https://example.org) <b>unclosed **";
        let (out, spans) = parse(
            source,
            &bay_theme::theme_for("plum:dark").roles(bay_theme::design::Ground::Window),
        );
        assert_eq!(
            out,
            "Café\n• 二 and 🔑\n│ text\n![icon](https://example.org) <b>unclosed **"
        );
        assert_eq!(
            spans
                .into_iter()
                .map(|(range, _)| &out[range])
                .collect::<Vec<_>>(),
            ["Café", "二", "🔑", "│ text"]
        );
    }
}
