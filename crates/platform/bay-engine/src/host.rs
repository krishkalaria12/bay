//! Values shared by the desktop app and its native engine host.
//!
//! These types contain no native handles. Adapters own windows, pages and input routing, and deliver these reports
//! on the UI thread. Event handlers must queue work before calling back into the reporting window or page: a native
//! engine call can report synchronously. Engine services remain the `bay_engine_api::Engine` contract.

/// A window's screen rectangle: x, y, width and height in logical points, with the origin at the bottom-left.
///
/// This preserves the existing persisted-window convention. An adapter with a different native coordinate system
/// must convert at its boundary, including the screen origin; page and pointer coordinates can use other origins.
pub type WindowFrame = [f64; 4];

/// A window's width and height in logical points.
pub type WindowSize = [f64; 2];

/// What the app hears from the native host.
#[derive(Clone, Debug, PartialEq)]
pub enum AppEvent {
    /// A quit was requested. Save before answering with the host's quit reply.
    Quit,
    /// Native quit was cancelled. Resume the saved session and background work.
    QuitCancelled,
    /// The application was reopened with no window open.
    Reopen,
    /// The app became active or inactive, including a locked screen.
    Active(bool),
    /// Memory pressure: 0 normal, 1 warning, 2 critical.
    Pressure(u8),
    /// Links from another app, with its platform identifier when available.
    OpenUrls {
        urls: Vec<String>,
        source_app: Option<String>,
    },
    /// An existing Chrome page, retained by the broker until mounted or rejected.
    AdoptPage(PageOffer),
    /// Little Bay's global shortcut or native status-area button was used.
    LittleBay,
}

/// A Chrome-created page. `adopt_id` preserves the WebContents, opener and POST body.
#[derive(Clone, Debug, PartialEq)]
pub struct PageOffer {
    pub adopt_id: String,
    pub url: String,
    /// Original regular profile, even when the offered page is private.
    pub profile: String,
    pub incognito: bool,
    pub source_tab: Option<String>,
    /// The first page in the same external-launch window, offered before this page.
    pub source_offer: Option<String>,
    pub source_window: Option<String>,
    pub disposition: String,
    /// Requested popup frame `[x, y, width, height]` in bottom-left DIPs, when known.
    pub frame: Option<WindowFrame>,
    /// Requested popup size `[width, height]` in DIPs when screen origin is unavailable.
    pub size: Option<WindowSize>,
}
impl PageOffer {
    pub fn decode(json: &str) -> Option<Self> {
        let value: serde_json::Value = serde_json::from_str(json).ok()?;
        let adopt_id = value["adoptId"].as_str()?;
        let disposition = value["disposition"].as_str()?;
        if !adopt_id.starts_with("bay-tab:")
            || adopt_id.len() > 256
            || !matches!(
                disposition,
                "foreground" | "background" | "window" | "popup" | "incognito"
            )
        {
            return None;
        }
        let frame = value["frame"].as_array().and_then(|arr| {
            if arr.len() != 4 {
                return None;
            }
            let rect = [
                arr[0].as_f64()?,
                arr[1].as_f64()?,
                arr[2].as_f64()?,
                arr[3].as_f64()?,
            ];
            (rect.iter().all(|v| v.is_finite()) && rect[2] > 0. && rect[3] > 0.).then_some(rect)
        });
        let size = value["size"].as_array().and_then(|arr| {
            if arr.len() != 2 {
                return None;
            }
            let dims = [arr[0].as_f64()?, arr[1].as_f64()?];
            (dims.iter().all(|v| v.is_finite()) && dims[0] > 0. && dims[1] > 0.).then_some(dims)
        });
        Some(Self {
            adopt_id: adopt_id.to_owned(),
            url: value["url"].as_str()?.to_owned(),
            profile: value["profile"].as_str()?.to_owned(),
            incognito: value["incognito"].as_bool()?,
            source_tab: value["sourceTab"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            source_offer: value["sourceOffer"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            source_window: value["sourceWindow"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            disposition: disposition.to_owned(),
            frame,
            size,
        })
    }
}

/// Decodes the host bridge's application messages. Unknown messages are ignored.
///
/// URL batches retain string entries in order, skip non-strings, and treat malformed JSON as an empty batch. This
/// matches the existing macOS bridge; native adapters can also construct [`AppEvent`] directly.
pub fn decode_app_event(message: &str) -> Option<AppEvent> {
    Some(match message {
        open if open.starts_with("open:") => {
            let batch: serde_json::Value = serde_json::from_str(&open[5..]).unwrap_or_default();
            AppEvent::OpenUrls {
                urls: batch["urls"]
                    .as_array()
                    .map(|urls| {
                        urls.iter()
                            .filter_map(|url| url.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default(),
                source_app: batch["sourceApp"].as_str().map(str::to_owned),
            }
        }
        "littleBay" => AppEvent::LittleBay,
        "quit" => AppEvent::Quit,
        "quitCancelled" => AppEvent::QuitCancelled,
        "reopen" => AppEvent::Reopen,
        "active" => AppEvent::Active(true),
        "inactive" => AppEvent::Active(false),
        "pressure:normal" => AppEvent::Pressure(0),
        "pressure:warning" => AppEvent::Pressure(1),
        "pressure:critical" => AppEvent::Pressure(2),
        _ => return None,
    })
}

/// What a window reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEventKind {
    /// It gained keyboard focus.
    Focus,
    /// The user moved or sized it.
    Frame,
    /// The user closed it; a close the app requested is not reported.
    Close,
    /// Its close button was clicked. The app decides whether to close it.
    CloseRequest,
    FullscreenEntered,
    FullscreenExited,
    /// The hosted GPUI renderer or compositor detached unexpectedly; the app may recover the window.
    RendererLost,
}

/// A window report, with the host's native frame converted to [`WindowFrame`].
#[derive(Clone, Debug, PartialEq)]
pub struct WindowEvent {
    pub window_id: String,
    pub kind: WindowEventKind,
    pub frame: WindowFrame,
}

/// Decodes the host bridge's window messages, preserving the supplied frame exactly. Unknown messages are ignored.
pub fn decode_window_event(
    window_id: String,
    kind: &str,
    frame: WindowFrame,
) -> Option<WindowEvent> {
    let kind = match kind {
        "focus" => WindowEventKind::Focus,
        "frame" => WindowEventKind::Frame,
        "close" => WindowEventKind::Close,
        "closeRequest" => WindowEventKind::CloseRequest,
        "fullscreenEntered" => WindowEventKind::FullscreenEntered,
        "fullscreenExited" => WindowEventKind::FullscreenExited,
        _ => return None,
    };
    Some(WindowEvent {
        window_id,
        kind,
        frame,
    })
}

/// A page report. The token identifies a live page, independently of any native handle.
///
/// The host forwards the event name and raw JSON without interpreting the page protocol. Owning the strings lets
/// the app queue the report after the native callback returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageEvent {
    pub token: u64,
    pub name: String,
    pub json: String,
}

/// Memory and power facts supplied by the native host to the app's lifecycle policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SystemState {
    pub memory_bytes: u64,
    pub low_power: bool,
    pub on_battery: bool,
}

impl From<SystemState> for (u64, bool, bool) {
    fn from(state: SystemState) -> Self {
        (state.memory_bytes, state.low_power, state.on_battery)
    }
}

/// Whether a global shortcut is disabled, registered, or already held by another app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotKeyStatus {
    Off,
    Ok,
    Taken,
}

/// Whether the app opens at login, needs user approval, is disabled, or has no registered login item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginItem {
    Off,
    On,
    NeedsApproval,
    NotFound,
}

/// Where the traffic lights show (macOS window controls; ignored by Windows/Linux hosts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LightsMode {
    Shown = 0,
    /// Only while the pointer is over the window's top.
    Hover = 1,
    Hidden = 2,
}

/// A request `request_cancellable` sent, to cancel while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestToken(pub(crate) u64);

/// Overwrites all strings inside a JSON value before freeing it (cookies, card numbers, secrets).
pub(crate) fn wipe(value: &mut serde_json::Value) {
    use zeroize::Zeroize;
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(wipe),
        _ => {}
    }
}

/// What can be done with a downloaded file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    Exists,
    Open,
    Reveal,
    Trash,
    Copy,
}

impl FileAction {
    /// The command name passed to the native file-action bridge.
    pub fn host_name(self) -> &'static str {
        match self {
            Self::Exists => "exists",
            Self::Open => "open",
            Self::Reveal => "reveal",
            Self::Trash => "trash",
            Self::Copy => "copy",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_batches_keep_string_order_and_source() {
        assert_eq!(
            decode_app_event(
                r#"open:{"urls":["https://one.test",42,null,"https://two.test"],"sourceApp":"browser.id"}"#
            ),
            Some(AppEvent::OpenUrls {
                urls: vec!["https://one.test".into(), "https://two.test".into()],
                source_app: Some("browser.id".into()),
            })
        );
    }

    #[test]
    fn malformed_url_batches_still_report_an_empty_batch() {
        for message in [
            "open:",
            "open:{",
            "open:null",
            r#"open:{"urls":7,"sourceApp":false}"#,
        ] {
            assert_eq!(
                decode_app_event(message),
                Some(AppEvent::OpenUrls {
                    urls: Vec::new(),
                    source_app: None,
                })
            );
        }
    }

    #[test]
    fn unknown_app_and_pressure_messages_are_ignored() {
        for message in ["", "unknown", "pressure:", "pressure:urgent", "open"] {
            assert_eq!(decode_app_event(message), None);
        }
    }

    #[test]
    fn activity_and_pressure_messages_match_lifecycle_values() {
        for (message, event) in [
            ("active", AppEvent::Active(true)),
            ("inactive", AppEvent::Active(false)),
            ("pressure:normal", AppEvent::Pressure(0)),
            ("pressure:warning", AppEvent::Pressure(1)),
            ("pressure:critical", AppEvent::Pressure(2)),
            ("quit", AppEvent::Quit),
            ("quitCancelled", AppEvent::QuitCancelled),
            ("reopen", AppEvent::Reopen),
            ("littleBay", AppEvent::LittleBay),
        ] {
            assert_eq!(decode_app_event(message), Some(event));
        }
    }

    #[test]
    fn window_reports_preserve_negative_origins_and_fractional_points() {
        let frame = [-1440.5, -200.25, 900.75, 640.125];
        assert_eq!(
            decode_window_event("window".into(), "frame", frame),
            Some(WindowEvent {
                window_id: "window".into(),
                kind: WindowEventKind::Frame,
                frame,
            })
        );
    }

    #[test]
    fn close_requests_are_distinct_from_closed_windows() {
        let kinds = ["closeRequest", "close", "unknown"].map(|kind| {
            decode_window_event("window".into(), kind, [0.; 4]).map(|event| event.kind)
        });
        assert_eq!(
            kinds,
            [
                Some(WindowEventKind::CloseRequest),
                Some(WindowEventKind::Close),
                None
            ]
        );
    }
}

/// Whether the app may read the person's calendars (EKAuthorizationStatus), asked without a prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalendarAccess {
    NotAsked,
    Full,
    WriteOnly,
    Denied,
    Restricted,
}

/// What WebKit reports outside a page.
#[derive(Clone, Debug, PartialEq)]
pub enum WebKitEvent {
    /// A download as it is now (the fields of the engine's own reports, its profile with them).
    Download(serde_json::Value),
    /// A page asks for the camera or the microphone.
    Permission(serde_json::Value),
    /// It no longer does.
    PermissionDismissed(serde_json::Value),
}

#[cfg(test)]
mod page_offer_tests {
    use super::PageOffer;
    #[test]
    fn offers_keep_exact_context_and_about_blank_without_inventing_a_navigation() {
        let offer = PageOffer::decode(r#"{"adoptId":"bay-tab:abc","url":"about:blank","profile":"Profile_7","incognito":true,"sourceTab":"t1","disposition":"popup"}"#).unwrap();
        assert_eq!(
            (
                offer.adopt_id.as_str(),
                offer.url.as_str(),
                offer.profile.as_str(),
                offer.incognito,
                offer.source_tab.as_deref()
            ),
            ("bay-tab:abc", "about:blank", "Profile_7", true, Some("t1"))
        );
    }
    #[test]
    fn malformed_or_untyped_offers_are_rejected() {
        for json in [
            "null",
            "{}",
            r#"{"adoptId":"tab:7","url":"https://example.test","profile":"","incognito":false,"disposition":"window"}"#,
            r#"{"adoptId":"bay-tab:abc","url":"https://example.test","profile":"","incognito":"false","disposition":"window"}"#,
        ] {
            assert_eq!(PageOffer::decode(json), None);
        }
    }
    #[test]
    fn offers_decode_valid_popup_frame_and_size_and_ignore_invalid_geometry() {
        let with_frame = PageOffer::decode(
            r#"{"adoptId":"bay-tab:f1","url":"https://example.test","profile":"","incognito":false,"disposition":"popup","frame":[10,20,640,480]}"#,
        )
        .unwrap();
        assert_eq!(with_frame.frame, Some([10., 20., 640., 480.]));
        assert_eq!(with_frame.size, None);

        let with_size = PageOffer::decode(
            r#"{"adoptId":"bay-tab:s1","url":"https://example.test","profile":"","incognito":false,"disposition":"popup","size":[500,360]}"#,
        )
        .unwrap();
        assert_eq!(with_size.frame, None);
        assert_eq!(with_size.size, Some([500., 360.]));

        let invalid_geo = PageOffer::decode(
            r#"{"adoptId":"bay-tab:b1","url":"https://example.test","profile":"","incognito":false,"disposition":"popup","frame":[0,0,0,480],"size":[-10,200]}"#,
        )
        .unwrap();
        assert_eq!(invalid_geo.frame, None);
        assert_eq!(invalid_geo.size, None);
    }

    #[test]
    fn wipe_zeroes_nested_json_strings() {
        let mut value = serde_json::json!({"a": "secret", "b": ["token", 1, true]});
        super::wipe(&mut value);
        assert_eq!(value["a"].as_str(), Some(""));
        assert_eq!(value["b"][0].as_str(), Some(""));
    }
}
