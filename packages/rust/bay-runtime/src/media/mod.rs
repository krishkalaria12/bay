//! Media (apps/browser components/media): the sessions the engine reports for each tab's page (state.ts), the players
//! that show them (MiniPlayer.tsx, SidebarPlayer.tsx, HoverPlayer.tsx, SessionList.tsx), Picture in Picture (pip.ts),
//! a page's request to share a screen and the tabs shared (service.ts, SharePicker.tsx, ShareBar.tsx), and casting
//! (cast.ts, CastPicker.tsx).
//!
//! This module holds the decisions: which tab a player shows, where a seek lands, what a share or cast answers and
//! when. The app runs the engine and draws the views.

pub mod cast;
pub mod player;
pub mod session;
pub mod share;
pub mod state;

pub use session::{NowPlaying, PlaybackState, Session};
pub use state::{MediaAccess, MediaCommand, MediaState, PipKind};

// MARK: Players (constants.ts)

pub const MINI_PLAYER_WIDTH: f64 = 320.;
pub const MINI_PLAYER_HEIGHT: f64 = 76.;
pub const MINI_PLAYER_INSET: f64 = 10.;
pub const MINI_PLAYER_ART: f64 = 56.;
pub const MINI_PLAYER_TEXT_X: f64 = MINI_PLAYER_INSET + MINI_PLAYER_ART + 12.;
pub const MINI_PLAYER_CONTROLS_WIDTH: f64 = 88.;
pub const SEEK_HOVER_SEGMENTS: usize = 40;
pub const SIDEBAR_PLAYER_HEIGHT: f64 = 74. + 8.;
pub const SKIP_SECONDS: f64 = 15.;

pub const MARQUEE_SPEED: f64 = 30.;
pub const MARQUEE_PAUSE_MS: f64 = 1500.;
pub const MARQUEE_FADE: f64 = 12.;

// MARK: Sharing and casting

pub const SHARE_BAR_HEIGHT: f64 = 38.;
/// A share ends when its capture does, once the capture stays off this long ("Share This Tab Instead" stops the old
/// source before it starts the new one).
pub const SHARE_END_MS: f64 = 1500.;
pub const SHARE_PICKER_WIDTH: f64 = 460.;
pub const SHARE_SOURCES_REFRESH_MS: f64 = 2500.;
pub const CAST_PICKER_WIDTH: f64 = 340.;

/// The red of a capture's badge and the share bar's dot (tokens.ts CAPTURE_RED).
pub const CAPTURE_RED: &str = "#FF453A";

/// The players' colours (tokens.ts).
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

/// A page's site for the players: its host without "www.".
pub fn host_of(url: &str) -> String {
    bay_core::input::url::host_of(url)
}
