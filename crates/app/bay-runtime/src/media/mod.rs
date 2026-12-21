//! Media: sessions, players, Picture in Picture, screen sharing, and casting.

pub mod cast;
pub mod player;
pub mod session;
pub mod share;
pub mod state;

pub use session::{NowPlaying, PlaybackState, Session};
pub use state::{MediaAccess, MediaCommand, MediaState, PipKind};

pub const MINI_PLAYER_WIDTH: f64 = 320.;
pub const MINI_PLAYER_HEIGHT: f64 = 76.;
pub const MINI_PLAYER_INSET: f64 = 10.;
pub const MINI_PLAYER_ART: f64 = 56.;
pub const MINI_PLAYER_TEXT_X: f64 = MINI_PLAYER_INSET + MINI_PLAYER_ART + 12.;
pub const MINI_PLAYER_CONTROLS_WIDTH: f64 = 88.;
pub const SEEK_HOVER_SEGMENTS: usize = 40;
pub const SIDEBAR_PLAYER_HEIGHT: f64 = 82.;
pub const SKIP_SECONDS: f64 = 15.;
pub const MARQUEE_SPEED: f64 = 30.;
pub const MARQUEE_PAUSE_MS: f64 = 1500.;
pub const MARQUEE_FADE: f64 = 12.;

pub const SHARE_BAR_HEIGHT: f64 = 38.;
pub const SHARE_END_MS: f64 = 1500.;
pub const SHARE_PICKER_WIDTH: f64 = 460.;
pub const SHARE_SOURCES_REFRESH_MS: f64 = 2500.;
pub const CAST_PICKER_WIDTH: f64 = 340.;
pub const CAPTURE_RED: &str = "#FF453A";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaTokens {
    pub background: &'static str,
    pub label: &'static str,
    pub secondary: &'static str,
    pub track: &'static str,
    pub fill: &'static str,
    pub hover_fill: &'static str,
    pub art_placeholder: &'static str,
    pub border: &'static str,
}

pub fn media_tokens(dark: bool) -> MediaTokens {
    if dark {
        MediaTokens {
            background: "#262626",
            label: "rgba(255,255,255,0.85)",
            secondary: "rgba(255,255,255,0.55)",
            track: "rgba(255,255,255,0.2)",
            fill: "rgba(255,255,255,0.5)",
            hover_fill: "rgba(255,255,255,0.8)",
            art_placeholder: "rgba(255,255,255,0.08)",
            border: "rgba(255,255,255,0.1)",
        }
    } else {
        MediaTokens {
            background: "#F4F4F4",
            label: "rgba(0,0,0,0.85)",
            secondary: "rgba(0,0,0,0.5)",
            track: "rgba(0,0,0,0.1)",
            fill: "rgba(0,0,0,0.35)",
            hover_fill: "rgba(0,0,0,0.6)",
            art_placeholder: "rgba(0,0,0,0.06)",
            border: "rgba(0,0,0,0.1)",
        }
    }
}
