//! Opt-in observers on a desktop page. The renderer keeps DOM and pointer ownership.
//! Only distances and outcomes cross the bridge, tagged with the originating document.
use crate::media::MediaState;
use crate::media::state::auto_pip_at;
use bay_state::Browser;

/// The loaded Chromium framework is fixed for this process. The shell verifies
/// the isolated callback before installing either observer. Never trust a page
/// global on an older renderer, whose evaluate wrapper takes only one argument.
pub static CHROMIUM_INPUT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
pub const INPUT_PROBE: &str = "/*bay:page-interactions*/\npost('result', arguments.length === 2 && typeof pageInput === 'function' ? 'yes' : 'no');";

const SLOP: f64 = 16.0;
const DISTANCE: f64 = 60.0;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub scroll: bool,
    pub drag: bool,
    /// The native host also sees PiP windows in child frames, which the top
    /// document cannot detect. Continue watching an owned window for return.
    pub occupied: bool,
}

impl Options {
    pub fn for_tab(b: &Browser, media: &MediaState, id: &str, background: bool) -> Self {
        let Some(tab) = b.tabs.get(id) else {
            return Self::default();
        };
        if !(tab.url.starts_with("https://") || tab.url.starts_with("http://")) {
            return Self::default();
        }
        Self {
            scroll: !background
                && b.settings.flag("scrollPictureInPicture") == Some(true)
                && auto_pip_at(b, &tab.url)
                && !tab.muted
                && !media.access.contains_key(id)
                && media.pip_open.keys().all(|other| other == id)
                && !media.sessions.get(id).is_some_and(|session| {
                    session
                        .now
                        .actions
                        .iter()
                        .any(|action| action == "enterpictureinpicture")
                }),
            drag: b.tab_engine_str(id) != bay_state::store::WEBKIT
                && b.settings.flag("rightDragNavigation") == Some(true),
            occupied: media.pip_open.contains_key(id),
        }
    }

    pub fn script(self, epoch: u64, webkit: bool) -> String {
        // NNPageObserver runs this particular observer in its own world. Older engines
        // lack the synchronous menu hook, so the script leaves their pointer input alone.
        format!(
            "/*bay:page-interactions*/\nconst config = {{epoch:{epoch},scroll:{},drag:{},occupied:{},webkit:{webkit},slop:{SLOP}}};\n{}",
            self.scroll,
            self.drag,
            self.occupied,
            include_str!("page_interactions.js")
        )
    }
}

#[derive(Debug, Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollOutcome {
    Opened,
    Returned,
    Dismissed,
    Denied,
}

#[derive(Debug, Clone, Copy)]
pub struct StrokeMetrics {
    dx: f64,
    left: f64,
    right: f64,
    vertical: f64,
}

impl StrokeMetrics {
    pub fn classify(self) -> Stroke {
        classify(self.dx, self.left, self.right, self.vertical)
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Interaction {
    Start,
    Move(StrokeMetrics),
    End(StrokeMetrics),
    Cancel,
    ScrollOutcome(ScrollOutcome),
}

impl Interaction {
    /// Each page_interactions.js message has exactly one tag. Only move and
    /// end carry the four extrema and displacement fields.
    pub fn decode(data: &serde_json::Value) -> Option<(u64, Self)> {
        let fields = data.as_object()?;
        let epoch = fields.get("epoch")?.as_u64()?;
        let action = match (fields.get("phase"), fields.get("outcome"), fields.len()) {
            (None, Some(outcome), 2) if outcome.is_string() => {
                Self::ScrollOutcome(serde::Deserialize::deserialize(outcome).ok()?)
            }
            (Some(phase), None, 2) => match phase.as_str()? {
                "start" => Self::Start,
                "cancel" => Self::Cancel,
                _ => return None,
            },
            (Some(phase), None, 6) => {
                let metrics = StrokeMetrics {
                    dx: fields.get("dx")?.as_f64()?,
                    left: fields.get("left")?.as_f64()?,
                    right: fields.get("right")?.as_f64()?,
                    vertical: fields.get("vertical")?.as_f64()?,
                };
                if !valid_metrics(metrics.dx, metrics.left, metrics.right, metrics.vertical) {
                    return None;
                }
                match phase.as_str()? {
                    "move" => Self::Move(metrics),
                    "end" => Self::End(metrics),
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some((epoch, action))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Stroke {
    Menu,
    Cancelled,
    Back,
    Forward,
}

fn valid_metrics(dx: f64, left: f64, right: f64, vertical: f64) -> bool {
    [dx, left, right, vertical].iter().all(|v| v.is_finite())
        && left >= 0.
        && right >= 0.
        && vertical >= 0.
        && dx >= -left
        && dx <= right
}

/// Keep the entire excursion, so returning to the start after a long drag isn't
/// mistaken for a click. A reversal or a large vertical excursion cancels.
pub fn classify(dx: f64, left: f64, right: f64, vertical: f64) -> Stroke {
    if !valid_metrics(dx, left, right, vertical) {
        return Stroke::Cancelled;
    }
    let peak = left.max(right);
    if peak.max(vertical) <= SLOP {
        Stroke::Menu
    } else if dx.abs() < DISTANCE
        || vertical * 2. > dx.abs()
        || peak - dx.abs() > SLOP
        || left.min(right) > SLOP
    {
        Stroke::Cancelled
    } else if dx < 0. {
        Stroke::Back
    } else {
        Stroke::Forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::state::set_auto_pip_for_site;
    use crate::media::state::tests::{browser, tab};
    use crate::media::{MediaAccess, PipKind};
    use serde_json::json;

    #[test]
    fn both_opt_in_and_scroll_obeys_global_site_call_and_host_restrictions() {
        let (mut b, w) = browser();
        let id = tab(&mut b, &w, "https://player.test/watch");
        let mut media = MediaState::default();
        let options = |b: &Browser, media: &MediaState| Options::for_tab(b, media, &id, false);
        assert!(!options(&b, &media).scroll && !options(&b, &media).drag);
        b.update_settings([
            ("scrollPictureInPicture".into(), json!(true)),
            ("rightDragNavigation".into(), json!(true)),
        ]);
        assert!(options(&b, &media).scroll && options(&b, &media).drag);
        assert!(!Options::for_tab(&b, &media, &id, true).scroll);
        set_auto_pip_for_site(&mut b, &id, false);
        assert!(!options(&b, &media).scroll && options(&b, &media).drag);
        set_auto_pip_for_site(&mut b, &id, true);
        media.set_access(
            &id,
            MediaAccess {
                camera: true,
                ..Default::default()
            },
        );
        assert!(!options(&b, &media).scroll);
        media.set_access(&id, MediaAccess::default());
        media.set_pip_state("elsewhere", PipKind::Video, true);
        assert!(!options(&b, &media).scroll);
        media.set_pip_state("elsewhere", PipKind::Video, false);
        media.set_pip_state(&id, PipKind::Video, true);
        assert!(options(&b, &media).scroll && options(&b, &media).occupied);
        b.update_settings([("autoPictureInPicture".into(), json!(false))]);
        assert!(!options(&b, &media).scroll);
    }

    #[test]
    fn horizontal_strokes_tolerate_jitter_but_never_fire_for_a_click_or_a_reversal() {
        use Stroke::*;
        assert_eq!(classify(0., 0., 0., 0.), Menu);
        assert_eq!(classify(-9., 15., 16., 16.), Menu);
        assert_eq!(classify(-60., 62., 5., 8.), Back);
        assert_eq!(classify(65., 12., 68., 22.), Forward);
        assert_eq!(classify(-59., 59., 0., 0.), Cancelled);
        assert_eq!(classify(71., 0., 71., 36.), Cancelled);
        assert_eq!(classify(0., 0., 75., 0.), Cancelled);
        assert_eq!(classify(70., 32., 70., 0.), Cancelled);
        assert_eq!(classify(70., 0., 95., 0.), Cancelled);
        assert_eq!(classify(f64::NAN, 0., 0., 0.), Cancelled);
        assert_eq!(classify(90., 0., 0., 0.), Cancelled);
    }

    #[test]
    fn only_complete_unambiguous_interactions_decode() {
        use Interaction::*;
        let mut stroke = json!({"epoch":7,"phase":"end","dx":-95,"left":95,"right":0,"vertical":0});
        assert!(
            matches!(Interaction::decode(&stroke), Some((7, End(m))) if m.classify() == Stroke::Back)
        );
        stroke["phase"] = json!("move");
        assert!(matches!(Interaction::decode(&stroke), Some((7, Move(_)))));
        for key in ["epoch", "dx", "left", "right", "vertical"] {
            let mut partial = stroke.clone();
            partial.as_object_mut().unwrap().remove(key);
            assert!(Interaction::decode(&partial).is_none());
        }
        stroke["left"] = json!(20);
        for bad in [
            stroke,
            json!({"epoch":7,"phase":"unknown"}),
            json!({"epoch":7,"phase":"cancel","outcome":"opened"}),
            json!({"epoch":7,"phase":"start","dx":0}),
            json!({"epoch":7,"phase":"end","dx":-95}),
            json!({"epoch":7,"outcome":"unknown"}),
            json!({"epoch":7,"outcome":{"opened":null}}),
            json!({"epoch":7.5,"phase":"start"}),
        ] {
            assert!(Interaction::decode(&bad).is_none(), "{bad}");
        }
        assert!(matches!(
            Interaction::decode(&json!({"epoch":7,"phase":"start"})),
            Some((7, Start))
        ));
        assert!(matches!(
            Interaction::decode(&json!({"epoch":7,"phase":"cancel"})),
            Some((7, Cancel))
        ));
        for outcome in ["opened", "returned", "dismissed", "denied"] {
            assert!(matches!(
                Interaction::decode(&json!({"epoch":7,"outcome":outcome})),
                Some((7, ScrollOutcome(_)))
            ));
        }
    }
}
