//! Hover styles that fade in and out instead of switching at once.

use std::time::{Duration, Instant};

use crate::{Fill, Hsla, Rgba, Style, Visibility};

/// How far an element's hover style has faded in.
///
/// Layout moves it on, once a frame, and paint, which knows what the pointer
/// is over, sets where it is going. The phases of a frame so draw one value.
#[derive(Clone, Copy, Debug)]
pub(crate) struct HoverFade {
    hovered: bool,
    progress: f32,
    at: Instant,
}

impl HoverFade {
    /// An element that shows up under the pointer starts out hovered.
    pub fn new(hovered: bool, now: Instant) -> Self {
        Self {
            hovered,
            progress: if hovered { 1. } else { 0. },
            at: now,
        }
    }

    pub fn advance(&mut self, now: Instant, duration: Duration) {
        let step = now.saturating_duration_since(self.at).as_secs_f32()
            / duration.as_secs_f32().max(f32::EPSILON);
        self.at = now;
        self.progress = if self.hovered {
            (self.progress + step).min(1.)
        } else {
            (self.progress - step).max(0.)
        };
    }

    pub fn head_for(&mut self, hovered: bool, now: Instant) {
        if self.hovered != hovered {
            self.hovered = hovered;
            self.at = now;
        }
    }

    pub fn moving(&self) -> bool {
        self.progress != if self.hovered { 1. } else { 0. }
    }

    /// Turns `style` into what it is on the way to `hovered`, given the text
    /// color it inherits. Colors, opacity, scale and visibility fade; anything
    /// else is the hover style's from the first step.
    pub fn apply(&self, style: &mut Style, hovered: Style, inherited_text: Hsla) {
        let t = self.progress;
        if t <= 0. {
            return;
        }
        let rest = std::mem::replace(style, hovered);
        if t >= 1. {
            return;
        }
        if let Some((from, to)) = solids(&rest.background, &style.background) {
            style.background = Some(mix(from, to, t).into());
        }
        if rest.border_color != style.border_color {
            let clear = Hsla::transparent_black();
            style.border_color = Some(mix(
                rest.border_color.unwrap_or(clear),
                style.border_color.unwrap_or(clear),
                t,
            ));
        }
        if rest.text.color != style.text.color {
            style.text.color = Some(mix(
                rest.text.color.unwrap_or(inherited_text),
                style.text.color.unwrap_or(inherited_text),
                t,
            ));
        }
        if rest.scale != style.scale {
            let (from, to) = (rest.scale.unwrap_or(1.), style.scale.unwrap_or(1.));
            style.scale = Some(from + (to - from) * t);
        }
        if rest.opacity != style.opacity || rest.visibility != style.visibility {
            let (from, to) = (shown(&rest), shown(style));
            style.opacity = Some(from + (to - from) * t);
            style.visibility = Visibility::Visible;
        }
    }
}

/// An element's opacity, with one that is hidden at nothing.
fn shown(style: &Style) -> f32 {
    match style.visibility {
        Visibility::Visible => style.opacity.unwrap_or(1.),
        Visibility::Hidden => 0.,
    }
}

/// The two fills as colors, when they differ and are plain ones.
fn solids(from: &Option<Fill>, to: &Option<Fill>) -> Option<(Hsla, Hsla)> {
    let solid = |fill: &Option<Fill>| match fill {
        None => Some(Hsla::transparent_black()),
        Some(Fill::Color(color)) => color.as_solid(),
    };
    let (from, to) = (solid(from)?, solid(to)?);
    (from != to).then_some((from, to))
}

/// Mixes by what each color covers, so fading from nothing keeps the hue.
fn mix(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let (from, to) = (Rgba::from(from), Rgba::from(to));
    let a = from.a + (to.a - from.a) * t;
    if a <= 0. {
        return Hsla::transparent_black();
    }
    let channel =
        |from_c: f32, to_c: f32| (from_c * from.a + (to_c * to.a - from_c * from.a) * t) / a;
    Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{black, white};

    const FADE: Duration = Duration::from_millis(90);

    #[test]
    fn it_fades_both_ways_and_turns_round_where_it_is() {
        let start = Instant::now();
        let mut fade = HoverFade::new(false, start);
        assert!(!fade.moving());
        fade.head_for(true, start);
        assert!(fade.moving());
        fade.advance(start + FADE * 2 / 3, FADE);
        assert!((fade.progress - 2. / 3.).abs() < 1e-3);
        fade.head_for(false, start + FADE * 2 / 3);
        fade.advance(start + FADE, FADE);
        assert!((fade.progress - 1. / 3.).abs() < 1e-3);
        fade.advance(start + FADE * 2, FADE);
        assert!(!fade.moving());
    }

    #[test]
    fn a_plain_ground_fades_in_with_its_own_hue() {
        let mut fade = HoverFade::new(true, Instant::now());
        fade.progress = 0.5;
        let mut style = Style::default();
        let hovered = Style {
            background: Some(white().into()),
            ..Style::default()
        };
        fade.apply(&mut style, hovered, black());
        let Some(Fill::Color(ground)) = style.background else {
            panic!("no ground");
        };
        let ground = ground.as_solid().unwrap();
        assert!((ground.a - 0.5).abs() < 1e-3 && ground.l > 0.99);
    }

    #[test]
    fn what_a_hover_hides_or_shows_fades_through_its_opacity() {
        let mut fade = HoverFade::new(false, Instant::now());
        fade.progress = 0.25;
        let hidden = Style {
            visibility: Visibility::Hidden,
            ..Style::default()
        };
        let mut button = hidden.clone();
        fade.apply(&mut button, Style::default(), black());
        assert_eq!(
            (button.visibility, button.opacity),
            (Visibility::Visible, Some(0.25))
        );
        let mut icon = Style::default();
        fade.apply(&mut icon, hidden.clone(), black());
        assert_eq!(
            (icon.visibility, icon.opacity),
            (Visibility::Visible, Some(0.75))
        );
        fade.progress = 0.;
        let mut button = hidden;
        fade.apply(&mut button, Style::default(), black());
        assert_eq!(button.visibility, Visibility::Hidden);
    }
}
