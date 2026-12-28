//! The media the app knows of (state.ts useMedia): each tab's session, the players closed, Picture in Picture, what the
//! page captures, the pages' share requests and the casts. What a play, a skip or a seek sends the page, and Picture in
//! Picture's settings.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::cast::Casts;
use super::session::{NowPlaying, PlaybackState, Session};
use super::share::Shares;
use crate::control::workspace::{is_private_space_id, is_public_tab, is_public_window};

/// What the players ask of the page (ChromiumView.tsx MediaCommand).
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
    /// The page script's action, and its seconds.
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

/// Whose Picture in Picture window a page has open: a video's, or the page's own (a call's pop-out).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PipKind {
    Video,
    Document,
}

/// What the page captures (MediaAccess): a tab with any of it keeps its badge and stays awake.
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

    /// "camera and microphone", for the toolbar's tooltip.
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

    /// The toolbar's symbol: the screen before the camera, before the microphone.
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

/// The Media Tabs list a window shows, and the point it opened from (the +N button's frame in the window).
#[derive(Clone, Debug, PartialEq)]
pub struct SessionList {
    pub window_id: String,
    pub anchor: (f64, f64, f64, f64),
}

#[derive(Default)]
pub struct MediaState {
    /// Each tab's session, in the order the app heard of them.
    pub sessions: IndexMap<String, Session>,
    /// Tabs whose compact player was closed, until they start playing again.
    pub dismissed: HashSet<String>,
    /// Tabs whose Picture in Picture the app opened (Site Controls, the menus).
    pub pip: HashSet<String>,
    /// Tabs with a Picture in Picture window open, and whose.
    pub pip_open: HashMap<String, PipKind>,
    /// What each capturing tab captures.
    pub access: HashMap<String, MediaAccess>,
    pub session_list: Option<SessionList>,
    pub shares: Shares,
    gaps: HashMap<String, u64>,
    gap_generation: u64,
    pub casts: Casts,
    /// Automatic Picture in Picture, as decided while each tab was last shown (pip.ts useAutoPictureInPicture).
    auto_pip: HashMap<String, bool>,
}

impl MediaState {
    /// The page's report: a new play starts the player again (its close is forgotten); none ends the session.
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
        if started {
            self.dismissed.remove(tab_id);
        }
        self.sessions.insert(
            tab_id.to_owned(),
            Session {
                now: state,
                played_at,
            },
        );
    }

    /// The engine's Picture in Picture report: a window closed forgets that the app opened it.
    pub fn set_pip_state(&mut self, tab_id: &str, kind: PipKind, active: bool) {
        if active {
            self.pip_open.insert(tab_id.to_owned(), kind);
        } else {
            self.pip_open.remove(tab_id);
            self.pip.remove(tab_id);
        }
    }

    /// A falling edge starts a grace period. Its timer only owns this interruption.
    pub fn set_access(&mut self, tab_id: &str, access: MediaAccess) -> Option<u64> {
        let was_screen = self.access.get(tab_id).is_some_and(|a| a.screen);
        if access.any() {
            self.access.insert(tab_id.to_owned(), access);
        } else {
            self.access.remove(tab_id);
        }
        if access.screen {
            self.gaps.remove(tab_id);
        }
        if was_screen && !access.screen && self.shares.tab_shares.contains_key(tab_id) {
            self.gap_generation += 1;
            self.gaps.insert(tab_id.into(), self.gap_generation);
            return Some(self.gap_generation);
        }
        None
    }

    pub fn finish_gap(&mut self, tab: &str, generation: u64) {
        if self.gaps.get(tab) == Some(&generation) {
            self.gaps.remove(tab);
            self.shares.ended(tab, self.capturing_screen(tab));
        }
    }

    pub fn capturing_screen(&self, tab_id: &str) -> bool {
        self.access.get(tab_id).is_some_and(|a| a.screen)
    }

    /// Closes the tab's compact player (SidebarPlayer's Close Player).
    pub fn dismiss(&mut self, tab_id: &str) {
        self.dismissed.insert(tab_id.to_owned());
    }

    /// Tabs that went take their media with them.
    pub fn forget_gone(&mut self, exists: impl Fn(&str) -> bool) {
        self.sessions.retain(|id, _| exists(id));
        self.dismissed.retain(|id| exists(id));
        self.pip.retain(|id| exists(id));
        self.pip_open.retain(|id, _| exists(id));
        self.gaps.retain(|id, _| exists(id));
        self.access.retain(|id, _| exists(id));
        self.auto_pip.retain(|id, _| exists(id));
        self.shares.forget_gone(&exists);
        self.casts.dialogs.retain(|id, _| exists(id));
    }

    /// The tab's page went (unloaded, or closed): nothing of its plays, floats, captures or waits any more.
    pub fn page_gone(&mut self, tab_id: &str) {
        self.sessions.shift_remove(tab_id);
        self.pip.remove(tab_id);
        self.pip_open.remove(tab_id);
        self.gaps.remove(tab_id);
        self.access.remove(tab_id);
        self.auto_pip.remove(tab_id);
        self.shares.page_gone(tab_id);
        self.casts.dialogs.remove(tab_id);
    }

    /// Why a tab stays awake for its media (tabLifecycle.ts): it captures, or its video floats.
    pub fn keep_alive_reason(&self, tab_id: &str) -> Option<&'static str> {
        if self.access.contains_key(tab_id) {
            Some("capturing")
        } else if self.pip_open.contains_key(tab_id) {
            Some("picture in picture")
        } else if self.sessions.get(tab_id).is_some_and(Session::is_playing) {
            Some("playing media")
        } else {
            None
        }
    }

    // MARK: Playing

    /// Skips `seconds` on or back from where the session is at `now`. A site that can seek to a time is sent the time
    /// (its own skip takes its own step, YouTube's five seconds); the rest skip by the seconds asked.
    pub fn skip(&mut self, tab_id: &str, seconds: f64, now: f64) -> Option<MediaCommand> {
        let session = self.sessions.get_mut(tab_id)?;
        let end = session.now.duration.unwrap_or(f64::INFINITY);
        let position = (session.position_at(now) + seconds).min(end).max(0.);
        session.now.position = position;
        session.now.timestamp = now;
        Some(if session.can_seek_to() {
            MediaCommand::SeekTo(position)
        } else {
            MediaCommand::SeekBy(seconds)
        })
    }

    /// The seek bar let go at `seconds`.
    pub fn seek_to(&mut self, tab_id: &str, seconds: f64, now: f64) -> Option<MediaCommand> {
        let session = self.sessions.get_mut(tab_id)?;
        session.now.position = seconds;
        session.now.timestamp = now;
        Some(MediaCommand::SeekTo(seconds))
    }

    /// Jump to Live: the page goes to the end, and the player reads Live at once.
    pub fn seek_to_live(&mut self, tab_id: &str, now: f64) -> Option<MediaCommand> {
        let session = self.sessions.get_mut(tab_id)?;
        session.now.live_behind = 0.;
        session.now.timestamp = now;
        Some(MediaCommand::SeekToLive)
    }

    /// The window's tabs with media playing or paused, whatever their space, closed players too (SessionList).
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

    /// Pause All: each playing tab of the window, once. The player shows the pause when the page reports it.
    pub fn pause_all(&self, b: &Browser, window_id: &str) -> Vec<String> {
        self.media_tabs_for_window(b, window_id)
            .into_iter()
            .filter(|id| self.sessions.get(id).is_some_and(Session::is_playing))
            .collect()
    }

    /// The tab a player shows: the one it shows now (`current`) for as long as that tab can have a player, so pausing
    /// it never swaps in another tab; otherwise playing before paused, then the one that started playing last.
    pub fn player_tab_for(&self, tab_ids: &[String], current: Option<&str>) -> Option<String> {
        let eligible = |id: &str| {
            self.sessions.get(id).is_some_and(|s| {
                !self.dismissed.contains(id)
                    && s.played_at != 0.
                    && s.now.playback_state != PlaybackState::None
            })
        };
        if let Some(current) = current
            && tab_ids.iter().any(|id| id == current)
            && eligible(current)
        {
            return Some(current.to_owned());
        }
        let rank = |s: &Session| u8::from(s.is_playing());
        let mut best: Option<(&Session, &String)> = None;
        for id in tab_ids.iter().filter(|id| eligible(id)) {
            let s = &self.sessions[id.as_str()];
            let better = best.is_none_or(|(b, _)| {
                rank(s) > rank(b) || (rank(s) == rank(b) && s.played_at > b.played_at)
            });
            if better {
                best = Some((s, id));
            }
        }
        best.map(|(_, id)| id.clone())
    }

    /// The sidebar's player (useSidebarPlayerTab): a tab of the shown space that isn't on screen, in sidebar order;
    /// else, with more than one session in the window, any of them, so the list stays a click away.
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
        let at = |id: &String| order.iter().position(|o| o == id).map_or(-1, |i| i as i64);
        if hidden.len() > 1 {
            hidden.sort_by_key(at);
        }
        self.player_tab_for(&hidden, current).or_else(|| {
            (all.len() > 1).then(|| {
                self.player_tab_for(&all, current)
                    .or_else(|| all.iter().find(|id| !self.dismissed.contains(*id)).cloned())
            })?
        })
    }

    /// A favorite's hover card is its mini player while its page has a session to show (useShowsMiniPlayer).
    pub fn shows_mini_player(&self, b: &Browser, tab_id: &str) -> bool {
        b.tabs.get(tab_id).is_some_and(|t| t.pinned)
            && self.sessions.get(tab_id).is_some_and(|s| {
                s.now.playback_state != PlaybackState::None
                    && (!s.now.title.is_empty() || s.now.artwork.is_some())
            })
    }

    // MARK: Picture in Picture

    /// Whether a tab's page floats its video out when the user leaves it (useAutoPictureInPicture): on for its site
    /// and audible or capturing, decided while the tab is shown and kept once it isn't (the native view acts then).
    pub fn auto_pip(&mut self, b: &Browser, tab_id: &str, visible: bool) -> bool {
        let Some(tab) = b.tabs.get(tab_id) else {
            return false;
        };
        let playing = b.live.get(tab_id).is_some_and(|l| l.playing_audio);
        let audible = playing && !tab.muted;
        let wants = auto_pip_at(b, &tab.url) && (audible || self.access.contains_key(tab_id));
        if visible {
            self.auto_pip.insert(tab_id.to_owned(), wants);
            wants
        } else {
            self.auto_pip.get(tab_id).copied().unwrap_or(false)
        }
    }

    /// Opens or closes the page's Picture in Picture: what to ask the page (togglePictureInPicture).
    pub fn pip_toggle(&self, tab_id: &str) -> PipToggle {
        match self.pip_open.get(tab_id) {
            Some(PipKind::Document) => PipToggle::CloseDocument,
            Some(PipKind::Video) => PipToggle::ExitVideo,
            None => PipToggle::Request,
        }
    }

    /// Whether the page has a video to float; a page's own Picture in Picture window counts without one.
    pub fn has_video(&self, tab_id: &str) -> bool {
        self.pip_open.contains_key(tab_id)
            || self.sessions.get(tab_id).is_some_and(|s| s.now.has_video)
    }

    /// The page answered a request for Picture in Picture.
    pub fn pip_requested(&mut self, tab_id: &str, ok: bool) {
        if ok {
            self.pip.insert(tab_id.to_owned());
        }
    }

    /// The app closed the page's Picture in Picture.
    pub fn pip_exited(&mut self, tab_id: &str) {
        self.pip.remove(tab_id);
    }

    /// Media's state for the dev harness.
    pub fn describe(&self) -> Value {
        json!({
            "sessions": self.sessions,
            "dismissed": self.dismissed,
            "pip": self.pip,
            "pipOpen": self.pip_open,
            "access": self.access,
            "sessionList": self.session_list.as_ref().map(|l| &l.window_id),
            "shares": self.shares.describe(),
            "casts": self.casts.describe(),
        })
    }

    /// The same for the control socket: the media of the tabs, windows and profiles it may see.
    pub fn describe_public(&self, b: &Browser) -> Value {
        let public = |id: &str| b.tabs.get(id).is_some_and(|t| is_public_tab(b, t));
        let mut state = self.describe();
        let mut keep = |path: &str, shown: &dyn Fn(&str) -> bool| match state.pointer_mut(path) {
            Some(Value::Object(of)) => of.retain(|id, _| shown(id)),
            Some(Value::Array(ids)) => ids.retain(|id| id.as_str().is_some_and(shown)),
            _ => {}
        };
        for by_tab in [
            "/sessions",
            "/dismissed",
            "/pip",
            "/pipOpen",
            "/access",
            "/shares/requests",
            "/shares/tabShares",
            "/casts/dialogs",
        ] {
            keep(by_tab, &public);
        }
        for by_profile in ["/casts/routes", "/casts/watched"] {
            keep(by_profile, &|profile| !is_private_space_id(profile));
        }
        if let Some(list) = &self.session_list
            && !is_public_window(b, &list.window_id)
        {
            state["sessionList"] = Value::Null;
        }
        state
    }
}

/// What a Picture in Picture toggle asks of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PipToggle {
    Request,
    ExitVideo,
    /// The page's own window: closing it through the page (window.documentPictureInPicture.window.close()).
    CloseDocument,
}

/// The page's document Picture in Picture window, closed from the page.
pub const CLOSE_DOCUMENT_PIP: &str = "window.documentPictureInPicture?.window?.close()";

/// Whether the tab is on screen: its window's tab, or a pane of its split.
pub fn is_tab_shown(b: &Browser, tab_id: &str) -> bool {
    let Some(window_id) = b.tabs.get(tab_id).map(|t| t.window_id.clone()) else {
        return false;
    };
    let Some(active) = b.active_tab_id(&window_id, None) else {
        return false;
    };
    active == tab_id
        || b.split_of(&active)
            .is_some_and(|s| s.tab_ids.iter().any(|t| t == tab_id))
}

/// Automatic Picture in Picture, in Settings.
pub fn auto_pip_on(b: &Browser) -> bool {
    b.settings
        .value("autoPictureInPicture")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Automatic Picture in Picture for a page: on in Settings, and not turned off for its site.
pub fn auto_pip_at(b: &Browser, url: &str) -> bool {
    let host = bay_core::input::url::host_of(url);
    auto_pip_on(b) && !(!host.is_empty() && no_auto_pip_sites(b).contains(&host))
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

/// Turns automatic Picture in Picture on or off for a tab's site (Site Controls' switch, as Arc's).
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

    /// Two background tabs playing; the player shows the one that started last, and passes it back in as the
    /// sidebar does.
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
    fn pausing_the_tab_the_sidebar_player_shows_keeps_the_player_on_it() {
        let (_, mut m, b, c) = two_playing();
        let ids = [b.clone(), c.clone()];
        let shown = m.player_tab_for(&ids, None);
        assert_eq!(shown.as_deref(), Some(c.as_str()));
        m.set_now_playing(&c, Some(report(PlaybackState::Paused, 3.)), 3.);
        let shown = m.player_tab_for(&ids, shown.as_deref());
        assert_eq!(
            shown.as_deref(),
            Some(c.as_str()),
            "paused, while the other tab still plays"
        );
        m.set_now_playing(&c, None, 4.);
        assert_eq!(
            m.player_tab_for(&ids, shown.as_deref()).as_deref(),
            Some(b.as_str()),
            "its session ended: the next one"
        );
    }

    #[test]
    fn a_late_playing_report_doesnt_move_the_sidebar_player() {
        let (_, mut m, b, c) = two_playing();
        let ids = [b.clone(), c.clone()];
        let played_at = m.sessions[&c].played_at;
        // Sent before the page paused, it lands after the click.
        m.set_now_playing(&c, Some(report(PlaybackState::Playing, 5.)), 5.);
        assert_eq!(
            m.sessions[&c].played_at, played_at,
            "still the same play, not a new one"
        );
        m.set_now_playing(&c, Some(report(PlaybackState::Paused, 6.)), 6.);
        assert_eq!(
            m.player_tab_for(&ids, Some(&c)).as_deref(),
            Some(c.as_str())
        );
        m.set_now_playing(&c, Some(report(PlaybackState::Playing, 7.)), 7.);
        assert_eq!(
            m.player_tab_for(&ids, Some(&c)).as_deref(),
            Some(c.as_str())
        );
        assert!(m.sessions[&b].is_playing());
    }

    #[test]
    fn closing_the_sidebar_player_hands_it_to_the_next_tab() {
        let (_, mut m, b, c) = two_playing();
        m.dismiss(&c);
        assert_eq!(
            m.player_tab_for(&[b.clone(), c.clone()], Some(&c))
                .as_deref(),
            Some(b.as_str())
        );
        m.set_now_playing(&c, Some(report(PlaybackState::Paused, 8.)), 8.);
        m.set_now_playing(&c, Some(report(PlaybackState::Playing, 9.)), 9.);
        assert!(
            !m.dismissed.contains(&c),
            "a new play brings its player back"
        );
    }

    #[test]
    fn the_sidebar_player_shows_a_hidden_tab_and_never_the_one_on_screen() {
        let (mut b, w) = browser();
        let shown = b.active_tab_id(&w, None).unwrap();
        let hidden = tab(&mut b, &w, "https://b.com/");
        let mut m = MediaState::default();
        m.set_now_playing(&shown, Some(report(PlaybackState::Playing, 1.)), 1.);
        assert_eq!(
            m.sidebar_player_tab(&b, &w, None),
            None,
            "the page on screen has its own controls"
        );
        m.set_now_playing(&hidden, Some(report(PlaybackState::Paused, 1.)), 1.);
        m.set_now_playing(&hidden, Some(report(PlaybackState::Playing, 2.)), 2.);
        assert_eq!(
            m.sidebar_player_tab(&b, &w, None).as_deref(),
            Some(hidden.as_str())
        );
        m.dismiss(&hidden);
        // Two sessions in the window: the list stays a click away, through the shown tab's player.
        assert_eq!(
            m.sidebar_player_tab(&b, &w, None).as_deref(),
            Some(shown.as_str())
        );
    }

    #[test]
    fn a_skip_goes_to_the_time_itself_on_a_site_that_can_seek_to_one() {
        let (mut b, w) = browser();
        let t = tab(&mut b, &w, "https://www.youtube.com/watch?v=x");
        let mut m = MediaState::default();
        let now = 1_000.;
        let mut paused = report(PlaybackState::Paused, now);
        paused.position = 80.;
        paused.actions = ["play", "pause", "seekbackward", "seekforward", "seekto"]
            .map(String::from)
            .to_vec();
        m.set_now_playing(&t, Some(paused), now);
        assert_eq!(m.skip(&t, 15., now), Some(MediaCommand::SeekTo(95.)));
        assert_eq!(m.skip(&t, -15., now), Some(MediaCommand::SeekTo(80.)));
        let mut plain = report(PlaybackState::Paused, now);
        plain.position = 5.;
        m.set_now_playing(&t, Some(plain), now);
        assert_eq!(m.skip(&t, -15., now), Some(MediaCommand::SeekBy(-15.)));
        assert_eq!(m.sessions[&t].now.position, 0., "never before the start");
    }

    #[test]
    fn jumping_to_live_reads_live_at_once() {
        let (mut b, w) = browser();
        let t = tab(&mut b, &w, "https://live.com/");
        let mut m = MediaState::default();
        let mut live = report(PlaybackState::Playing, 1_000.);
        (live.live, live.live_behind) = (true, 600.);
        m.set_now_playing(&t, Some(live), 1_000.);
        assert_eq!(m.seek_to_live(&t, 2_000.), Some(MediaCommand::SeekToLive));
        assert_eq!(m.sessions[&t].live_behind_at(2_000.), 0.);
    }

    #[test]
    fn automatic_picture_in_picture_goes_off_for_one_site_and_on_again() {
        let (mut b, w) = browser();
        let yt = tab(&mut b, &w, "https://www.youtube.com/watch?v=x");
        let other = tab(&mut b, &w, "https://vimeo.com/1");
        let url = |b: &Browser, id: &str| b.tabs[id].url.clone();
        assert!(auto_pip_at(&b, &url(&b, &yt)));
        set_auto_pip_for_site(&mut b, &yt, false);
        assert_eq!(
            b.settings.value("noAutoPictureInPictureSites"),
            Some(&json!(["youtube.com"]))
        );
        assert!(!auto_pip_at(&b, &url(&b, &yt)));
        assert!(auto_pip_at(&b, &url(&b, &other)), "other sites keep it");
        set_auto_pip_for_site(&mut b, &yt, true);
        assert_eq!(
            b.settings.value("noAutoPictureInPictureSites"),
            Some(&json!([]))
        );
        b.update_settings([("autoPictureInPicture".to_owned(), json!(false))]);
        assert!(
            !auto_pip_at(&b, &url(&b, &other)),
            "off in Settings, off everywhere"
        );
    }

    #[test]
    fn automatic_picture_in_picture_is_decided_while_the_tab_shows_and_kept_once_it_doesnt() {
        let (mut b, w) = browser();
        let t = tab(&mut b, &w, "https://meet.example/");
        let mut m = MediaState::default();
        assert!(!m.auto_pip(&b, &t, true), "silent: it stays in its page");
        m.set_access(
            &t,
            MediaAccess {
                camera: true,
                ..Default::default()
            },
        );
        assert!(m.auto_pip(&b, &t, true), "a call pops out");
        m.set_access(&t, MediaAccess::default());
        assert!(m.auto_pip(&b, &t, false), "left: what was decided stays");
    }

    #[test]
    fn only_the_latest_screen_capture_gap_can_end_a_share() {
        let mut m = MediaState::default();
        m.shares.tab_shares.insert("t".into(), Default::default());
        let on = MediaAccess {
            screen: true,
            ..Default::default()
        };
        m.set_access("t", on);
        let first = m.set_access("t", MediaAccess::default()).unwrap();
        m.set_access("t", on);
        let second = m.set_access("t", MediaAccess::default()).unwrap();
        m.finish_gap("t", first);
        assert!(m.shares.tab_shares.contains_key("t"));
        m.finish_gap("t", second);
        assert!(!m.shares.tab_shares.contains_key("t"));
    }

    #[test]
    fn the_media_list_holds_playing_and_paused_tabs_across_spaces() {
        let (mut b, w) = browser();
        let active = b.active_tab_id(&w, None).unwrap();
        let paused = tab(&mut b, &w, "https://paused.com/");
        let ended = tab(&mut b, &w, "https://ended.com/");
        let other_window = b.create_window(CreateWindow::default());
        let other = b.active_tab_id(&other_window, None).unwrap();
        let mut m = MediaState::default();
        m.set_now_playing(&active, Some(report(PlaybackState::Playing, 1.)), 1.);
        m.set_now_playing(&paused, Some(report(PlaybackState::Paused, 1.)), 1.);
        m.set_now_playing(&ended, Some(report(PlaybackState::None, 1.)), 1.);
        m.set_now_playing(&other, Some(report(PlaybackState::Playing, 1.)), 1.);
        m.dismiss(&paused);
        assert_eq!(
            m.media_tabs_for_window(&b, &w),
            [active.clone(), paused.clone()]
        );
        b.close_tab(&paused);
        m.forget_gone(|id| b.tabs.contains_key(id));
        assert_eq!(m.media_tabs_for_window(&b, &w), [active]);
    }

    #[test]
    fn pause_all_pauses_each_playing_tab_once_and_leaves_paused_ones_and_other_windows_alone() {
        let (mut b, w) = browser();
        let first = b.active_tab_id(&w, None).unwrap();
        let second = tab(&mut b, &w, "https://two.com/");
        let paused = tab(&mut b, &w, "https://paused.com/");
        let other_window = b.create_window(CreateWindow::default());
        let other = b.active_tab_id(&other_window, None).unwrap();
        let mut m = MediaState::default();
        for id in [&first, &second, &other] {
            m.set_now_playing(id, Some(report(PlaybackState::Playing, 1.)), 1.);
        }
        m.set_now_playing(&paused, Some(report(PlaybackState::Paused, 1.)), 1.);
        m.dismiss(&second);
        assert_eq!(m.pause_all(&b, &w), [first.clone(), second]);
        assert!(
            m.sessions[&first].is_playing(),
            "playback stays the page's until it reports its pause"
        );
    }

    #[test]
    fn a_favorites_hover_card_is_its_player_while_its_page_has_a_session() {
        let (mut b, w) = browser();
        let t = tab(&mut b, &w, "https://music.example/");
        let mut m = MediaState::default();
        m.set_now_playing(&t, Some(report(PlaybackState::Paused, 1.)), 1.);
        assert!(!m.shows_mini_player(&b, &t), "a plain tab keeps its card");
        b.tabs.get_mut(&t).unwrap().pinned = true;
        assert!(m.shows_mini_player(&b, &t));
        m.set_now_playing(
            &t,
            Some(NowPlaying {
                title: String::new(),
                ..report(PlaybackState::Paused, 1.)
            }),
            1.,
        );
        assert!(!m.shows_mini_player(&b, &t), "nothing to show");
    }

    #[test]
    fn an_unloaded_page_takes_its_media_with_it() {
        let (mut b, w) = browser();
        let t = tab(&mut b, &w, "https://music.example/");
        let mut m = MediaState::default();
        m.set_now_playing(&t, Some(report(PlaybackState::Playing, 1.)), 1.);
        m.set_pip_state(&t, PipKind::Video, true);
        m.set_access(
            &t,
            MediaAccess {
                microphone: true,
                ..Default::default()
            },
        );
        m.page_gone(&t);
        assert_eq!(m.sidebar_player_tab(&b, &w, Some(&t)), None);
        assert_eq!(m.keep_alive_reason(&t), None);
    }

    #[test]
    fn picture_in_picture_toggles_by_the_window_open() {
        let mut m = MediaState::default();
        assert_eq!(m.pip_toggle("t"), PipToggle::Request);
        m.pip_requested("t", true);
        m.set_pip_state("t", PipKind::Video, true);
        assert_eq!(m.pip_toggle("t"), PipToggle::ExitVideo);
        assert_eq!(m.keep_alive_reason("t"), Some("picture in picture"));
        m.set_pip_state("t", PipKind::Video, false);
        assert!(
            !m.pip.contains("t"),
            "a closed window forgets the app opened it"
        );
        m.set_pip_state("t", PipKind::Document, true);
        assert_eq!(m.pip_toggle("t"), PipToggle::CloseDocument);
    }

    #[test]
    fn the_control_socket_sees_only_the_media_it_may() {
        let (mut b, mut m, open, _) = two_playing();
        let window = b.tabs[&open].window_id.clone();
        let hidden_window = b.create_window(CreateWindow {
            incognito: true,
            url: Some("https://hidden.example/".into()),
            ..Default::default()
        });
        let hidden = b.active_tab_id(&hidden_window, None).unwrap();
        let profile = super::super::cast::cast_profile(&b, &hidden_window);
        for id in [&open, &hidden] {
            m.set_now_playing(id, Some(report(PlaybackState::Playing, 3.)), 3.);
            m.set_access(
                id,
                MediaAccess {
                    camera: true,
                    ..Default::default()
                },
            );
            m.set_pip_state(id, PipKind::Video, true);
            m.pip_requested(id, true);
            m.dismiss(id);
            m.shares
                .request(id, Default::default(), "https://hidden.example/");
            m.shares.share_tab(id, "", id, Some("source".into()));
            m.shares
                .request(id, Default::default(), "https://hidden.example/");
            m.casts.dialogs.insert(id.clone(), Default::default());
        }
        for profile in ["", &profile] {
            m.casts.routes.insert(profile.to_owned(), Vec::new());
        }
        m.casts.profiles_to_watch(&b);
        m.session_list = Some(SessionList {
            window_id: hidden_window.clone(),
            anchor: Default::default(),
        });

        assert!(m.describe().to_string().contains(&hidden));
        let shown = m.describe_public(&b);
        let text = shown.to_string();
        for private in [&hidden, &hidden_window, &profile] {
            assert!(!text.contains(private.as_str()), "{private} in {text}");
        }
        for path in [
            "/sessions",
            "/pipOpen",
            "/access",
            "/shares/requests",
            "/shares/tabShares",
            "/casts/dialogs",
        ] {
            assert!(shown.pointer(path).unwrap().get(&open).is_some(), "{path}");
        }
        assert_eq!(shown["dismissed"], json!([open]));
        assert_eq!(shown["pip"], json!([open]));
        assert!(shown["casts"]["routes"].get("").is_some());
        assert_eq!(m.pause_all(&b, &window).len(), 2, "its own window's only");
        m.session_list = Some(SessionList {
            window_id: window.clone(),
            anchor: Default::default(),
        });
        assert_eq!(m.describe_public(&b)["sessionList"], json!(window));
    }
}
