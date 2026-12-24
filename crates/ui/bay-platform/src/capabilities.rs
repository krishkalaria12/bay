//! Features only some desktops have. A control for a missing capability is hidden or disabled; its stored
//! preference stays as it is, so a profile moved back to a Mac keeps it. See platform/SERVICES.md.

/// What the current desktop can do beyond the shared app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// WebKit as a second page engine (Netflix/DRM pages, the engine choice, passkey access).
    pub webkit_pages: bool,
    /// Native portrait, quote-card and markup image rendering.
    pub capture_rendering: bool,
    /// The system calendar (EventKit) in the sidebar and Settings.
    pub system_calendar: bool,
    /// On-device translation (Apple's Translation framework).
    pub on_device_translation: bool,
    /// Apple Intelligence: Tidy Tabs, tidy download names and Ask on Page.
    pub on_device_model: bool,
    /// Plugins' background processes (plugins.start / post / stop).
    pub plugin_processes: bool,
    /// The system share sheet for files, folders and pages.
    pub share_sheet: bool,
    /// Importing straight from Safari, and from Dia's open tabs.
    pub safari_and_dia_import: bool,
    /// Integration with the Mac: Handoff, the Dock, Spotlight, scripting, iCloud settings.
    pub mac_integration: bool,
    /// A custom app icon chosen in Settings.
    pub app_icon: bool,
    /// Trackpad haptics.
    pub haptics: bool,
    /// The recovery kit as a PDF drawn by the system.
    pub recovery_kit_pdf: bool,
    /// The system's accessibility state (VoiceOver and similar) read by the app.
    pub accessibility_state: bool,
    /// Little Bay's global shortcut and status-area button.
    pub little_bay_global: bool,
    /// Whether closing the last window quits Bay. A Mac app stays in the Dock; Linux has nothing left to reopen it from.
    pub quits_with_last_window: bool,
    /// Bay draws the window's buttons itself, in a bar above the page (caption.rs).
    pub window_controls_bar: bool,
}

impl Capabilities {
    /// The Mac: every capability.
    pub const MACOS: Self = Self {
        webkit_pages: true,
        capture_rendering: true,
        system_calendar: true,
        on_device_translation: true,
        on_device_model: true,
        plugin_processes: true,
        share_sheet: true,
        safari_and_dia_import: true,
        mac_integration: true,
        app_icon: true,
        haptics: true,
        recovery_kit_pdf: true,
        accessibility_state: true,
        little_bay_global: true,
        quits_with_last_window: false,
        window_controls_bar: false,
    };

    /// Windows and Linux on the Chromium host: what its services provide today.
    pub const CHROMIUM_DESKTOP: Self = Self {
        webkit_pages: false,
        capture_rendering: false,
        system_calendar: false,
        on_device_translation: false,
        on_device_model: false,
        plugin_processes: false,
        share_sheet: false,
        safari_and_dia_import: false,
        mac_integration: false,
        app_icon: false,
        haptics: false,
        recovery_kit_pdf: false,
        accessibility_state: true,
        little_bay_global: false,
        quits_with_last_window: cfg!(target_os = "linux"),
        window_controls_bar: true,
    };
    /// Commands whose native requirements exist under this capability set.
    pub fn allows_command(self, id: &str) -> bool {
        match id {
            "share" => self.share_sheet,
            "capturePortrait" => self.capture_rendering,
            "tidyTabs" | "askPage" => self.on_device_model,
            "joinMeeting" => self.system_calendar,
            "reopenInEngine" | "alwaysOpenSiteIn" => self.webkit_pages,
            _ => true,
        }
    }
}

/// This build's capabilities.
pub const CURRENT: Capabilities = if cfg!(target_os = "macos") {
    Capabilities::MACOS
} else {
    Capabilities::CHROMIUM_DESKTOP
};

/// Settings' sections and pages with an implementation on the selected desktop.
pub fn settings_pane(id: &str) -> bool {
    match id {
        "calendar" => CURRENT.system_calendar,
        "siteRules" | "streaming" => CURRENT.webkit_pages,
        // The portable plugin host ships on each desktop. plugin_processes denotes the legacy page service.
        "plugins" => true,
        _ => true,
    }
}

/// Commands whose native requirements exist on this desktop.
pub fn command(id: &str) -> bool {
    CURRENT.allows_command(id)
}
