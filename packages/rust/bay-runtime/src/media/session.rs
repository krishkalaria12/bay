//! A page's media session as the engine reports it (NowPlaying, NNCoreWebView's "nowPlaying"), and the clock the
//! players read it by (state.ts positionOf, liveBehindOf, formatTime, formatBehind).

use serde::{Deserialize, Serialize};

/// Closer than this to a live stream's end is live (NNCorePictureInPicture.mm's kLiveEdge).
pub const LIVE_EDGE_SECONDS: f64 = 30.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    Playing,
    Paused,
    #[default]
    #[serde(other)]
    None,
}

/// The page's Media Session, or what its playing media says without one.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<String>,
    pub playback_state: PlaybackState,
    /// Seconds in, at `timestamp`.
    pub position: f64,
    pub duration: Option<f64>,
    pub playback_rate: f64,
    /// When the page measured it, in milliseconds since the epoch.
    pub timestamp: f64,
    pub has_video: bool,
    /// The Media Session actions the page handles ("nexttrack", "seekto"…).
    pub actions: Vec<String>,
    /// An endless video, or one whose seekable end keeps moving (a live stream that can be rewound).
    pub live: bool,
    /// Seconds behind a live stream's end, at `timestamp`.
    pub live_behind: f64,
}

/// A tab's session, and when it last started playing (0: never, since the app heard of it).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(flatten)]
    pub now: NowPlaying,
    pub played_at: f64,
}

impl Session {
    pub fn is_playing(&self) -> bool {
        self.now.playback_state == PlaybackState::Playing
    }

    fn rate(&self) -> f64 {
        if self.now.playback_rate == 0. {
            1.
        } else {
            self.now.playback_rate
        }
    }

    /// Seconds in at `now` (ms): it moves on while playing, and stays within the media.
    pub fn position_at(&self, now: f64) -> f64 {
        let elapsed = if self.is_playing() {
            (now - self.now.timestamp) / 1000. * self.rate()
        } else {
            0.
        };
        let position = self.now.position + elapsed;
        match self.now.duration {
            Some(d) if d > 0. => position.clamp(0., d),
            _ => position.max(0.),
        }
    }

    /// How far behind its end a live stream plays at `now`, 0 when live: paused, or slower than 1×, it falls behind.
    pub fn live_behind_at(&self, now: f64) -> f64 {
        let elapsed = ((now - self.now.timestamp) / 1000.).max(0.);
        let speed = if self.is_playing() { self.rate() } else { 0. };
        let behind = self.now.live_behind + elapsed * (1. - speed);
        if self.now.live && behind >= LIVE_EDGE_SECONDS {
            behind
        } else {
            0.
        }
    }

    /// The page handles a previous or next track: the players show those in place of the skips.
    pub fn has_track_controls(&self) -> bool {
        self.now
            .actions
            .iter()
            .any(|a| a == "nexttrack" || a == "previoustrack")
    }

    pub fn can_seek_to(&self) -> bool {
        self.now.actions.iter().any(|a| a == "seekto")
    }

    /// The players' title: the session's, else the tab's.
    pub fn title_or<'a>(&'a self, tab_title: &'a str) -> &'a str {
        if self.now.title.is_empty() {
            tab_title
        } else {
            &self.now.title
        }
    }
}

/// "45s behind", "5m behind", "1h 5m behind".
pub fn format_behind(seconds: f64) -> String {
    let s = seconds.round().max(0.) as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if s < 60 {
        format!("{s}s behind")
    } else if h == 0 {
        format!("{m}m behind")
    } else if m > 0 {
        format!("{h}h {m}m behind")
    } else {
        format!("{h}h behind")
    }
}

/// "0:05", "4:20", "1:02:03".
pub fn format_time(seconds: f64) -> String {
    let s = seconds.floor().max(0.) as u64;
    let (h, m, ss) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{ss:02}")
    } else {
        format!("{m}:{ss:02}")
    }
}

#[cfg(test)]
pub(crate) fn report(state: PlaybackState, now: f64) -> NowPlaying {
    NowPlaying {
        title: "Song".into(),
        artist: "Band".into(),
        playback_state: state,
        position: 10.,
        duration: Some(200.),
        playback_rate: 1.,
        timestamp: now,
        actions: vec!["play".into(), "pause".into()],
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_engines_report_reads_as_a_session() {
        let report: NowPlaying = serde_json::from_value(json!({
            "title": "Song", "artist": "", "album": "", "artwork": null, "playbackState": "playing",
            "position": 3, "duration": null, "playbackRate": 1, "timestamp": 5, "hasVideo": true,
            "actions": ["play", "seekto"], "live": false, "liveBehind": 0
        }))
        .unwrap();
        assert_eq!(report.playback_state, PlaybackState::Playing);
        assert_eq!(report.duration, None);
        assert!(report.has_video);
        let odd: NowPlaying =
            serde_json::from_value(json!({ "playbackState": "stopped" })).unwrap();
        assert_eq!(odd.playback_state, PlaybackState::None);
    }

    #[test]
    fn a_playing_session_moves_on_and_stays_within_its_media() {
        let now = 1_000_000.;
        let s = Session {
            now: report(PlaybackState::Playing, now),
            played_at: now,
        };
        assert_eq!(s.position_at(now + 5_000.), 15.);
        assert_eq!(s.position_at(now + 500_000.), 200.);
        let paused = Session {
            now: report(PlaybackState::Paused, now),
            played_at: now,
        };
        assert_eq!(paused.position_at(now + 5_000.), 10.);
    }

    #[test]
    fn a_live_stream_reads_live_at_its_end_and_how_far_behind_once_it_falls_back() {
        let now = 1_000_000.;
        let live = Session {
            now: NowPlaying {
                live: true,
                live_behind: 4.,
                duration: Some(5400.),
                ..report(PlaybackState::Playing, now)
            },
            played_at: now,
        };
        assert_eq!(
            live.live_behind_at(now + 60_000.),
            0.,
            "playing at 1× near the end stays live"
        );
        let not_live = Session {
            now: NowPlaying {
                live_behind: 400.,
                ..report(PlaybackState::Playing, now)
            },
            played_at: now,
        };
        assert_eq!(
            not_live.live_behind_at(now),
            0.,
            "a video that isn't live is never behind"
        );
        let mut paused = live.clone();
        paused.now.playback_state = PlaybackState::Paused;
        assert_eq!(
            paused.live_behind_at(now + 20_000.),
            0.,
            "paused briefly, still within the live edge"
        );
        assert_eq!(paused.live_behind_at(now + 300_000.).round(), 304.);
        let mut slow = live.clone();
        slow.now.playback_rate = 0.5;
        assert_eq!(
            slow.live_behind_at(now + 120_000.).round(),
            64.,
            "at half speed, half as fast"
        );
        assert_eq!(format_behind(45.), "45s behind");
        assert_eq!(format_behind(304.), "5m behind");
        assert_eq!(format_behind(3600.), "1h behind");
        assert_eq!(format_behind(3900.), "1h 5m behind");
    }

    #[test]
    fn times_read_as_the_players_show_them() {
        assert_eq!(format_time(5.9), "0:05");
        assert_eq!(format_time(260.), "4:20");
        assert_eq!(format_time(3723.), "1:02:03");
        assert_eq!(format_time(-3.), "0:00");
    }
}
