//! A page's media session as the engine reports it and its playback clock.

use serde::{Deserialize, Serialize};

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

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork: Option<String>,
    pub playback_state: PlaybackState,
    pub position: f64,
    pub duration: Option<f64>,
    pub playback_rate: f64,
    pub timestamp: f64,
    pub has_video: bool,
    pub actions: Vec<String>,
    pub live: bool,
    pub live_behind: f64,
}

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

    pub fn position_at(&self, now: f64) -> f64 {
        let elapsed = if self.is_playing() {
            (now - self.now.timestamp) / 1000. * self.rate()
        } else {
            0.
        };
        let pos = self.now.position + elapsed;
        match self.now.duration {
            Some(d) if d > 0. => pos.clamp(0., d),
            _ => pos.max(0.),
        }
    }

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

    pub fn has_track_controls(&self) -> bool {
        self.now
            .actions
            .iter()
            .any(|a| a == "nexttrack" || a == "previoustrack")
    }

    pub fn can_seek_to(&self) -> bool {
        self.now.actions.iter().any(|a| a == "seekto")
    }

    pub fn title_or<'a>(&'a self, tab_title: &'a str) -> &'a str {
        if self.now.title.is_empty() {
            tab_title
        } else {
            &self.now.title
        }
    }
}

pub fn format_behind(seconds: f64) -> String {
    let s = seconds.round().max(0.) as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    match (h, m) {
        (0, 0) if s < 60 => format!("{s}s behind"),
        (0, _) => format!("{m}m behind"),
        (_, 0) => format!("{h}h behind"),
        _ => format!("{h}h {m}m behind"),
    }
}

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
    fn report_deserializes_and_clamps_position_and_live_behind() {
        let r: NowPlaying = serde_json::from_value(json!({
            "title": "Song", "artist": "", "album": "", "artwork": null, "playbackState": "playing",
            "position": 3, "duration": null, "playbackRate": 1, "timestamp": 5, "hasVideo": true,
            "actions": ["play", "seekto"], "live": false, "liveBehind": 0
        }))
        .unwrap();
        assert_eq!(
            (r.playback_state, r.duration, r.has_video),
            (PlaybackState::Playing, None, true)
        );
        let odd: NowPlaying =
            serde_json::from_value(json!({ "playbackState": "stopped" })).unwrap();
        assert_eq!(odd.playback_state, PlaybackState::None);

        let now = 1_000_000.;
        let s = Session {
            now: report(PlaybackState::Playing, now),
            played_at: now,
        };
        assert_eq!(
            (s.position_at(now + 5_000.), s.position_at(now + 500_000.)),
            (15., 200.)
        );
        let paused = Session {
            now: report(PlaybackState::Paused, now),
            played_at: now,
        };
        assert_eq!(paused.position_at(now + 5_000.), 10.);

        let live = Session {
            now: NowPlaying {
                live: true,
                live_behind: 4.,
                duration: Some(5400.),
                ..report(PlaybackState::Playing, now)
            },
            played_at: now,
        };
        assert_eq!(live.live_behind_at(now + 60_000.), 0.);
        assert_eq!(
            Session {
                now: NowPlaying {
                    live_behind: 400.,
                    ..report(PlaybackState::Playing, now)
                },
                played_at: now
            }
            .live_behind_at(now),
            0.
        );
        let mut p = live.clone();
        p.now.playback_state = PlaybackState::Paused;
        assert_eq!(
            (
                p.live_behind_at(now + 20_000.),
                p.live_behind_at(now + 300_000.).round()
            ),
            (0., 304.)
        );
        let mut slow = live;
        slow.now.playback_rate = 0.5;
        assert_eq!(slow.live_behind_at(now + 120_000.).round(), 64.);
        assert_eq!(
            [
                format_behind(45.),
                format_behind(304.),
                format_behind(3600.),
                format_behind(3900.)
            ],
            ["45s behind", "5m behind", "1h behind", "1h 5m behind"]
        );
    }
}
