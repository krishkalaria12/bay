//! Per-tab media sessions, Picture in Picture, device capture, screen shares, and casts.

use std::collections::HashMap;

use bay_state::Browser;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::cast::Casts;
use super::session::{NowPlaying, PlaybackState, Session};
use super::share::Shares;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    SeekBy(f64),
    SeekTo(f64),
    SeekToLive,
    Stop,
}

impl MediaCommand {
    pub fn action(self) -> (&'static str, f64) {
        match self {
            Self::Play => ("play", 0.),
            Self::Pause => ("pause", 0.),
            Self::Toggle => ("toggle", 0.),
            Self::Next => ("next", 0.),
            Self::Previous => ("previous", 0.),
            Self::SeekBy(s) => ("seekBy", s),
            Self::SeekTo(s) => ("seekTo", s),
            Self::SeekToLive => ("seekToLive", 0.),
            Self::Stop => ("stop", 0.),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PipKind {
    Video,
    Document,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct MediaAccess {
    pub camera: bool,
    pub microphone: bool,
    pub screen: bool,
}

impl MediaAccess {
    pub fn any(self) -> bool {
        self.camera || self.microphone || self.screen
    }

    pub fn names(self) -> String {
        [
            (self.camera, "camera"),
            (self.microphone, "microphone"),
            (self.screen, "screen"),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect::<Vec<_>>()
        .join(" and ")
    }

    pub fn symbol(self) -> &'static str {
        if self.screen {
            "rectangle.inset.filled.on.rectangle"
        } else if self.camera {
            "video.fill"
        } else {
            "mic.fill"
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionList {
    pub window_id: String,
    pub anchor: (f64, f64, f64, f64),
}

#[derive(Clone, Copy, Debug, Default)]
struct TabFlags {
    dismissed: bool,
    pip: bool,
    auto_pip: Option<bool>,
}

#[derive(Default)]
pub struct MediaState {
    pub sessions: IndexMap<String, Session>,
    pub pip_open: HashMap<String, PipKind>,
    pub access: HashMap<String, MediaAccess>,
    pub session_list: Option<SessionList>,
    pub shares: Shares,
    pub casts: Casts,
    tabs: HashMap<String, TabFlags>,
}

impl MediaState {
    fn flags(&self, tab_id: &str) -> TabFlags {
        self.tabs.get(tab_id).copied().unwrap_or_default()
    }

    pub fn set_now_playing(&mut self, tab_id: &str, state: Option<NowPlaying>, now: f64) {
        let Some(state) = state else {
            self.sessions.shift_remove(tab_id);
            return;
        };
        let before = self.sessions.get(tab_id);
        let playing = state.playback_state == PlaybackState::Playing;
        let started = playing && before.is_none_or(|b| !b.is_playing());
        let played_at = match before {
            _ if started => now,
            Some(b) => b.played_at,
            None if playing => now,
            None => 0.,
        };
        if started && let Some(f) = self.tabs.get_mut(tab_id) {
            f.dismissed = false;
        }
        self.sessions.insert(
            tab_id.to_owned(),
            Session {
                now: state,
                played_at,
            },
        );
    }

    pub fn set_pip_state(&mut self, tab_id: &str, kind: PipKind, active: bool) {
        if active {
            self.pip_open.insert(tab_id.to_owned(), kind);
        } else {
            self.pip_open.remove(tab_id);
            if let Some(f) = self.tabs.get_mut(tab_id) {
                f.pip = false;
            }
        }
    }

    pub fn set_access(&mut self, tab_id: &str, access: MediaAccess) -> bool {
        let was_screen = self.capturing_screen(tab_id);
        if access.any() {
            self.access.insert(tab_id.to_owned(), access);
        } else {
            self.access.remove(tab_id);
        }
        was_screen && !access.screen && self.shares.tab_shares.contains_key(tab_id)
    }

    pub fn capturing_screen(&self, tab_id: &str) -> bool {
        self.access.get(tab_id).is_some_and(|a| a.screen)
    }

    pub fn dismiss(&mut self, tab_id: &str) {
        self.tabs.entry(tab_id.to_owned()).or_default().dismissed = true;
    }

    pub fn forget_gone(&mut self, exists: impl Fn(&str) -> bool) {
        self.sessions.retain(|id, _| exists(id));
        self.pip_open.retain(|id, _| exists(id));
        self.access.retain(|id, _| exists(id));
        self.tabs.retain(|id, _| exists(id));
        self.shares.forget_gone(&exists);
        self.casts.dialogs.retain(|id, _| exists(id));
    }

    pub fn page_gone(&mut self, tab_id: &str) {
        self.sessions.shift_remove(tab_id);
        self.pip_open.remove(tab_id);
        self.access.remove(tab_id);
        if let Some(f) = self.tabs.get_mut(tab_id) {
            f.pip = false;
            f.auto_pip = None;
        }
        self.shares.page_gone(tab_id);
        self.casts.dialogs.remove(tab_id);
    }

    pub fn keep_alive_reason(&self, tab_id: &str) -> Option<&'static str> {
        if self.access.contains_key(tab_id) {
            Some("capturing")
        } else if self.pip_open.contains_key(tab_id) {
            Some("picture in picture")
        } else {
            None
        }
    }

    pub fn skip(&mut self, tab_id: &str, seconds: f64, now: f64) -> Option<MediaCommand> {
        let s = self.sessions.get_mut(tab_id)?;
        let pos = (s.position_at(now) + seconds)
            .min(s.now.duration.unwrap_or(f64::INFINITY))
            .max(0.);
        s.now.position = pos;
        s.now.timestamp = now;
        Some(if s.can_seek_to() {
            MediaCommand::SeekTo(pos)
        } else {
            MediaCommand::SeekBy(seconds)
        })
    }

    pub fn seek_to(&mut self, tab_id: &str, seconds: f64, now: f64) -> Option<MediaCommand> {
        let s = self.sessions.get_mut(tab_id)?;
        s.now.position = seconds;
        s.now.timestamp = now;
        Some(MediaCommand::SeekTo(seconds))
    }

    pub fn seek_to_live(&mut self, tab_id: &str, now: f64) -> Option<MediaCommand> {
        let s = self.sessions.get_mut(tab_id)?;
        s.now.live_behind = 0.;
        s.now.timestamp = now;
        Some(MediaCommand::SeekToLive)
    }

    pub fn media_tabs_for_window(&self, b: &Browser, window_id: &str) -> Vec<String> {
        self.sessions
            .iter()
            .filter(|(id, s)| {
                b.tabs.get(*id).is_some_and(|t| t.window_id == window_id)
                    && s.now.playback_state != PlaybackState::None
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn pause_all(&self, b: &Browser, window_id: &str) -> Vec<String> {
        self.media_tabs_for_window(b, window_id)
            .into_iter()
            .filter(|id| self.sessions.get(id).is_some_and(Session::is_playing))
            .collect()
    }

    pub fn player_tab_for(&self, tab_ids: &[String], current: Option<&str>) -> Option<String> {
        let eligible = |id: &str| {
            self.sessions.get(id).is_some_and(|s| {
                !self.flags(id).dismissed
                    && s.played_at != 0.
                    && s.now.playback_state != PlaybackState::None
            })
        };
        if let Some(c) = current
            && tab_ids.iter().any(|id| id == c)
            && eligible(c)
        {
            return Some(c.to_owned());
        }
        tab_ids
            .iter()
            .filter(|id| eligible(id))
            .max_by(|a, b| {
                let (sa, sb) = (&self.sessions[a.as_str()], &self.sessions[b.as_str()]);
                sa.is_playing()
                    .cmp(&sb.is_playing())
                    .then_with(|| sa.played_at.total_cmp(&sb.played_at))
            })
            .cloned()
    }

    pub fn sidebar_player_tab(
        &self,
        b: &Browser,
        window_id: &str,
        current: Option<&str>,
    ) -> Option<String> {
        let w = b.windows.get(window_id)?;
        let all = self.media_tabs_for_window(b, window_id);
        let order = b.list_ids(&b.window_list_key(w));
        let mut hidden: Vec<String> = self
            .sessions
            .keys()
            .filter(|id| {
                b.tabs
                    .get(*id)
                    .is_some_and(|t| t.window_id == window_id && t.space_id == w.space_id)
                    && !is_tab_shown(b, id)
            })
            .cloned()
            .collect();
        if hidden.len() > 1 {
            hidden.sort_by_key(|id| order.iter().position(|o| o == id).map_or(-1, |i| i as i64));
        }
        self.player_tab_for(&hidden, current).or_else(|| {
            (all.len() > 1).then(|| {
                self.player_tab_for(&all, current)
                    .or_else(|| all.iter().find(|id| !self.flags(id).dismissed).cloned())
            })?
        })
    }

    pub fn shows_mini_player(&self, b: &Browser, tab_id: &str) -> bool {
        b.tabs.get(tab_id).is_some_and(|t| t.pinned)
            && self.sessions.get(tab_id).is_some_and(|s| {
                s.now.playback_state != PlaybackState::None
                    && (!s.now.title.is_empty() || s.now.artwork.is_some())
            })
    }

    pub fn auto_pip(&mut self, b: &Browser, tab_id: &str, visible: bool) -> bool {
        let Some(tab) = b.tabs.get(tab_id) else {
            return false;
        };
        let audible = b.live.get(tab_id).is_some_and(|l| l.playing_audio) && !tab.muted;
        let wants = auto_pip_at(b, &tab.url) && (audible || self.access.contains_key(tab_id));
        if visible {
            self.tabs.entry(tab_id.to_owned()).or_default().auto_pip = Some(wants);
            wants
        } else {
            self.flags(tab_id).auto_pip.unwrap_or(false)
        }
    }

    pub fn pip_toggle(&self, tab_id: &str) -> PipToggle {
        match self.pip_open.get(tab_id) {
            Some(PipKind::Document) => PipToggle::CloseDocument,
            Some(PipKind::Video) => PipToggle::ExitVideo,
            None => PipToggle::Request,
        }
    }

    pub fn has_video(&self, tab_id: &str) -> bool {
        self.pip_open.contains_key(tab_id)
            || self.sessions.get(tab_id).is_some_and(|s| s.now.has_video)
    }

    pub fn pip_requested(&mut self, tab_id: &str, ok: bool) {
        if ok {
            self.tabs.entry(tab_id.to_owned()).or_default().pip = true;
        }
    }

    pub fn pip_exited(&mut self, tab_id: &str) {
        if let Some(f) = self.tabs.get_mut(tab_id) {
            f.pip = false;
        }
    }

    pub fn describe(&self) -> Value {
        let dismissed: Vec<&str> = self
            .tabs
            .iter()
            .filter_map(|(id, f)| f.dismissed.then_some(id.as_str()))
            .collect();
        let pip: Vec<&str> = self
            .tabs
            .iter()
            .filter_map(|(id, f)| f.pip.then_some(id.as_str()))
            .collect();
        json!({
            "sessions": self.sessions,
            "dismissed": dismissed,
            "pip": pip,
            "pipOpen": self.pip_open,
            "access": self.access,
            "sessionList": self.session_list.as_ref().map(|l| &l.window_id),
            "shares": self.shares.describe(),
            "casts": self.casts.describe(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PipToggle {
    Request,
    ExitVideo,
    CloseDocument,
}

pub const CLOSE_DOCUMENT_PIP: &str = "window.documentPictureInPicture?.window?.close()";

pub fn is_tab_shown(b: &Browser, tab_id: &str) -> bool {
    let Some(w) = b.tabs.get(tab_id).map(|t| t.window_id.as_str()) else {
        return false;
    };
    let Some(active) = b.active_tab_id(w, None) else {
        return false;
    };
    active == tab_id
        || b.split_of(&active)
            .is_some_and(|s| s.tab_ids.iter().any(|t| t == tab_id))
}

pub fn auto_pip_on(b: &Browser) -> bool {
    b.settings
        .value("autoPictureInPicture")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn auto_pip_at(b: &Browser, url: &str) -> bool {
    let host = bay_core::input::url::host_of(url);
    auto_pip_on(b) && (host.is_empty() || !no_auto_pip_sites(b).contains(&host))
}

fn no_auto_pip_sites(b: &Browser) -> Vec<String> {
    b.settings
        .value("noAutoPictureInPictureSites")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_auto_pip_for_site(b: &mut Browser, tab_id: &str, on: bool) {
    let host = b
        .tabs
        .get(tab_id)
        .map(|t| bay_core::input::url::host_of(&t.url))
        .unwrap_or_default();
    if host.is_empty() {
        return;
    }
    let mut sites: Vec<String> = no_auto_pip_sites(b)
        .into_iter()
        .filter(|h| *h != host)
        .collect();
    if !on {
        sites.push(host);
    }
    b.update_settings([("noAutoPictureInPictureSites".to_owned(), json!(sites))]);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::session::report;
    use super::*;
    use bay_state::store::{Clock, CreateWindow, NewTab};

    pub(crate) fn browser() -> (Browser, String) {
        let mut b = Browser::with_clock(
            bay_state::store::resolve_typed,
            Clock::Manual(std::cell::Cell::new(1_764_000_000_000.0)),
        );
        let w = b.create_window(CreateWindow {
            url: Some("https://a.com/".into()),
            ..Default::default()
        });
        (b, w)
    }

    pub(crate) fn tab(b: &mut Browser, w: &str, url: &str) -> String {
        b.new_tab(
            w,
            NewTab {
                url: Some(url.into()),
                background: true,
                ..Default::default()
            },
        )
        .unwrap()
    }

    fn two_playing() -> (Browser, MediaState, String, String) {
        let (mut b, w) = browser();
        let (t1, t2) = (
            tab(&mut b, &w, "https://b.com/"),
            tab(&mut b, &w, "https://c.com/"),
        );
        let mut m = MediaState::default();
        m.set_now_playing(&t1, Some(report(PlaybackState::Playing, 1.)), 1.);
        m.set_now_playing(&t2, Some(report(PlaybackState::Playing, 2.)), 2.);
        (b, m, t1, t2)
    }

    #[test]
    fn player_selection_dismissal_and_late_reports() {
        let (_, mut m, b, c) = two_playing();
        let ids = [b.clone(), c.clone()];
        let shown = m.player_tab_for(&ids, None);
        assert_eq!(shown.as_deref(), Some(c.as_str()));
        let played_at = m.sessions[&c].played_at;
        m.set_now_playing(&c, Some(report(PlaybackState::Playing, 5.)), 5.);
        assert_eq!(m.sessions[&c].played_at, played_at);
        m.set_now_playing(&c, Some(report(PlaybackState::Paused, 6.)), 6.);
        assert_eq!(
            m.player_tab_for(&ids, shown.as_deref()).as_deref(),
            Some(c.as_str())
        );
        m.dismiss(&c);
        assert_eq!(
            m.player_tab_for(&ids, Some(&c)).as_deref(),
            Some(b.as_str())
        );
        m.set_now_playing(&c, Some(report(PlaybackState::Playing, 9.)), 9.);
        assert!(!m.flags(&c).dismissed);
        m.set_now_playing(&c, None, 10.);
        assert_eq!(
            m.player_tab_for(&ids, Some(&c)).as_deref(),
            Some(b.as_str())
        );
    }

    #[test]
    fn sidebar_player_media_list_pause_all_and_mini_player() {
        let (mut b, w) = browser();
        let shown = b.active_tab_id(&w, None).unwrap();
        let hidden = tab(&mut b, &w, "https://b.com/");
        let paused = tab(&mut b, &w, "https://paused.com/");
        let other_w = b.create_window(CreateWindow::default());
        let other = b.active_tab_id(&other_w, None).unwrap();
        let mut m = MediaState::default();
        m.set_now_playing(&shown, Some(report(PlaybackState::Playing, 1.)), 1.);
        assert_eq!(m.sidebar_player_tab(&b, &w, None), None);
        m.set_now_playing(&hidden, Some(report(PlaybackState::Playing, 2.)), 2.);
        assert_eq!(
            m.sidebar_player_tab(&b, &w, None).as_deref(),
            Some(hidden.as_str())
        );
        m.dismiss(&hidden);
        assert_eq!(
            m.sidebar_player_tab(&b, &w, None).as_deref(),
            Some(shown.as_str())
        );
        m.set_now_playing(&paused, Some(report(PlaybackState::Paused, 1.)), 1.);
        m.set_now_playing(&other, Some(report(PlaybackState::Playing, 1.)), 1.);
        assert_eq!(
            m.media_tabs_for_window(&b, &w),
            [shown.clone(), hidden.clone(), paused.clone()]
        );
        assert_eq!(m.pause_all(&b, &w), [shown.clone(), hidden.clone()]);
        assert!(!m.shows_mini_player(&b, &paused));
        b.tabs.get_mut(&paused).unwrap().pinned = true;
        assert!(m.shows_mini_player(&b, &paused));
        b.tabs.get_mut(&paused).unwrap().pinned = false;
        b.close_tab(&paused);
        m.forget_gone(|id| b.tabs.contains_key(id));
        assert_eq!(m.media_tabs_for_window(&b, &w), [shown, hidden]);
    }

    #[test]
    fn skip_seek_live_and_pip_lifecycle() {
        let (mut b, w) = browser();
        let yt = tab(&mut b, &w, "https://www.youtube.com/watch?v=x");
        let other = tab(&mut b, &w, "https://vimeo.com/1");
        let mut m = MediaState::default();
        let mut s = report(PlaybackState::Paused, 1_000.);
        s.position = 80.;
        s.actions = ["play", "pause", "seekto"].map(String::from).to_vec();
        m.set_now_playing(&yt, Some(s), 1_000.);
        assert_eq!(m.skip(&yt, 15., 1_000.), Some(MediaCommand::SeekTo(95.)));
        assert_eq!(m.skip(&yt, -15., 1_000.), Some(MediaCommand::SeekTo(80.)));
        let mut plain = report(PlaybackState::Paused, 1_000.);
        plain.position = 5.;
        m.set_now_playing(&yt, Some(plain), 1_000.);
        assert_eq!(m.skip(&yt, -15., 1_000.), Some(MediaCommand::SeekBy(-15.)));
        assert_eq!(m.sessions[&yt].now.position, 0.);
        let mut live = report(PlaybackState::Playing, 1_000.);
        (live.live, live.live_behind) = (true, 600.);
        m.set_now_playing(&yt, Some(live), 1_000.);
        assert_eq!(m.seek_to_live(&yt, 2_000.), Some(MediaCommand::SeekToLive));
        assert_eq!(m.sessions[&yt].live_behind_at(2_000.), 0.);

        assert!(auto_pip_at(&b, &b.tabs[&yt].url));
        set_auto_pip_for_site(&mut b, &yt, false);
        assert!(!auto_pip_at(&b, &b.tabs[&yt].url) && auto_pip_at(&b, &b.tabs[&other].url));
        set_auto_pip_for_site(&mut b, &yt, true);
        assert!(auto_pip_at(&b, &b.tabs[&yt].url));
        assert!(!m.auto_pip(&b, &yt, true));
        m.set_access(
            &yt,
            MediaAccess {
                camera: true,
                ..Default::default()
            },
        );
        assert!(m.auto_pip(&b, &yt, true));
        m.set_access(&yt, MediaAccess::default());
        assert!(m.auto_pip(&b, &yt, false));

        assert_eq!(m.pip_toggle("t"), PipToggle::Request);
        m.pip_requested("t", true);
        m.set_pip_state("t", PipKind::Video, true);
        assert_eq!(
            (m.pip_toggle("t"), m.keep_alive_reason("t")),
            (PipToggle::ExitVideo, Some("picture in picture"))
        );
        m.set_pip_state("t", PipKind::Video, false);
        assert!(!m.flags("t").pip);
        m.set_pip_state("t", PipKind::Document, true);
        assert_eq!(m.pip_toggle("t"), PipToggle::CloseDocument);
        m.page_gone("t");
        assert_eq!(m.keep_alive_reason("t"), None);
    }
}
