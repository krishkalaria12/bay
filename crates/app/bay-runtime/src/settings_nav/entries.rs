//! Every setting a search leads to, once: its name, the words it's found by, where it is, which desktops have it and
//! what it needs. Its row, the search and links to it all read it here.

use super::pages::Page;

/// What a desktop has to offer for a setting to be there. The app knows which it does (bay_platform::capabilities).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Mac,
    AppIcon,
    LittleBay,
    WebKit,
    WindowControlsBar,
}

/// What has to be so for a setting to do anything, which another setting decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    SidebarTabs,
    TopTabs,
    Sync,
}

impl Need {
    /// The setting that decides it.
    pub const fn decided_by(self) -> Setting {
        match self {
            Self::SidebarTabs | Self::TopTabs => Setting::TabLayout,
            Self::Sync => Setting::SyncFolder,
        }
    }

    /// It, after "needs".
    pub const fn words(self) -> &'static str {
        match self {
            Self::SidebarTabs => "tabs in the sidebar",
            Self::TopTabs => "tabs across the top",
            Self::Sync => "sync turned on",
        }
    }

    /// How to meet it, where [Self::decided_by] is shown.
    pub const fn remedy(self) -> &'static str {
        match self {
            Self::SidebarTabs | Self::TopTabs => "Change Tab layout below to use it.",
            Self::Sync => "Turn on sync below to use it.",
        }
    }

    /// Whether it's met with these settings, and sync on or off.
    pub fn met(self, settings: &bay_state::store::Settings, syncing: bool) -> bool {
        let top = settings.str("tabLayout") == Some("top");
        match self {
            Self::SidebarTabs => !top,
            Self::TopTabs => top,
            Self::Sync => syncing,
        }
    }
}

struct Entry {
    id: &'static str,
    title: &'static str,
    words: &'static str,
    only: Option<Only>,
    need: Option<Need>,
}

macro_rules! option {
    () => {
        None
    };
    ($value:expr) => {
        Some($value)
    };
}

/// `Name = "page.id", "Title", "words"`, then what it depends on.
macro_rules! settings {
    ($($name:ident = $id:literal, $title:literal, $words:literal
        $(, only $only:ident)? $(, needs $need:ident)?;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Setting {
            $(#[doc = $title] $name,)*
        }

        impl Setting {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            const fn entry(self) -> Entry {
                match self {
                    $(Self::$name => Entry {
                        id: $id,
                        title: $title,
                        words: $words,
                        only: option!($(Only::$only)?),
                        need: option!($(Need::$need)?),
                    },)*
                }
            }
        }
    };
}

settings! {
    // general
    LaunchAtLogin = "general.launchAtLogin", "Open Bay at login", "startup launch";
    LaunchTab = "general.launchTab", "Start on", "launch startup open new tab last tab blank restore";
    RestoreSession = "general.restoreSession", "Windows and tabs", "quit restore session preserve start fresh";
    LibraryIn = "general.libraryIn", "Open Library in", "library media downloads easels archive sidebar page";
    TidyDownloads = "general.tidyDownloads", "Tidy Downloads", "tidy downloads rename readable file name apple intelligence arc max on device";
    SpellCheck = "general.spellCheck", "Check spelling as you type", "spelling spell check dictionary languages typos";
    AutomaticUpdateChecks = "general.automaticUpdateChecks", "Check for updates automatically", "updates";
    AutomaticUpdateDownloads = "general.automaticUpdateDownloads", "Automatically update Bay", "updates install";
    UpdateChannel = "general.updateChannel", "Update channel", "updates nightly stable beta";
    ImportBrowser = "general.importBrowser", "Import from another browser", "chrome arc safari firefox bookmarks passwords history";
    Preferences = "general.preferences", "Transfer preferences", "export import settings shortcuts appearance search privacy blocking";
    BatterySaver = "general.batterySaver", "Battery saver below 20%", "performance power energy battery saver low charge unplugged chromium";

    // askBefore
    WarnBeforeQuitting = "askBefore.warnBeforeQuitting", "Quitting Bay", "warn before quitting cmd q confirm";
    WarnBeforeClosingWindow = "askBefore.warnBeforeClosingWindow", "Closing a window with several tabs", "warn before closing a window with multiple tabs confirm";
    WarnBeforeClosingLastTab = "askBefore.warnBeforeClosingLastTab", "Closing the last tab in a space", "warn before closing confirm";
    WarnBeforeMovingTabsToSpace = "askBefore.warnBeforeMovingTabsToSpace", "Moving tabs between spaces", "warn before moving confirm";

    // appearance
    Appearance = "appearance.appearance", "Appearance theme", "dark light mode";
    AdaptiveDarkMode = "appearance.adaptiveDarkMode", "Adaptive dark mode", "dark websites dark pages force dark dark reader night mode invert darken web content color scheme";
    Density = "appearance.density", "Density", "comfortable compact rows icons size";
    InterfaceScale = "appearance.interfaceScale", "Interface scale", "zoom larger size text menus controls accessibility";
    InterfaceFont = "appearance.interfaceFont", "Interface font", "typeface text family sidebar rounded serif monospace";
    WindowMaterial = "appearance.windowMaterial", "Window", "solid glass transparent material background";
    ExtendWebsiteColor = "appearance.extendWebsiteColor", "Extend website color into the tab bar", "color tint", needs TopTabs;
    AppIcon = "appearance.appIcon", "App icon", "dock", only AppIcon;
    DockWindowCount = "appearance.dockWindowCount", "Show window count on the Dock icon", "badge mac windows minimized", only Mac;

    // tabs
    TabLayout = "tabs.tabLayout", "Tab layout", "sidebar top vertical horizontal";
    SidebarPosition = "tabs.sidebarPosition", "Sidebar", "left right position side";
    ShowSidebarOnOption = "tabs.showSidebarOnOption", "Hold Option to show the hidden sidebar", "alt option key peek auto-hide reveal", only Mac, needs SidebarTabs;
    HideSingleSpaceHeader = "tabs.hideSingleSpaceHeader", "Hide the space header with only one space", "space name title sidebar", needs SidebarTabs;
    ShowSidebarReadingProgress = "tabs.showSidebarReadingProgress", "Show reading progress in the sidebar", "scroll position blue line bar indicator tab", needs SidebarTabs;
    HideWindowControls = "tabs.hideWindowControls", "Hide the window controls bar", "title bar titlebar close minimize maximize buttons top edge to edge fullscreen page", only WindowControlsBar, needs SidebarTabs;
    AddressBar = "tabs.addressBar", "Address bar", "url toolbar location";
    ShowFullUrl = "tabs.showFullUrl", "Show full URL in the address bar", "address";
    HideToolbarWhileScrolling = "tabs.hideToolbarWhileScrolling", "Hide toolbar while scrolling", "auto hide", needs TopTabs;
    NewTabPosition = "tabs.newTabPosition", "Add new tabs to the top", "position order bottom left right";
    UnreadBadges = "tabs.unreadBadges", "Show unread counts on favorites", "badge notification count gmail slack x discord unread";
    TabReorderHaptics = "tabs.tabReorderHaptics", "Haptic feedback when reordering tabs", "trackpad drag";
    AutoPictureInPicture = "tabs.autoPictureInPicture", "Automatic Picture in Picture", "pip video call";
    ScrollPictureInPicture = "tabs.scrollPictureInPicture", "When I scroll past a video", "float automatic picture in picture pip";
    RightDragNavigation = "tabs.rightDragNavigation", "Navigate with a right drag", "mouse gesture pointer back forward right click";
    AutoGroupMeetingTabs = "tabs.autoGroupMeetingTabs", "Automatically group tabs for meetings", "tab groups";

    // links
    OpenLinksInLittleBay = "links.openLinksInLittleBay", "Default", "links from other apps little bay discord slack mail default most recent space destination";
    ExternalLinkRules = "links.externalLinkRules", "Link rules", "air traffic routing url contains equal exact query fragment wildcard domain source app bundle id space little bay new window default most recent discord slack mail peek";
    LittleBayShortcut = "links.littleBayShortcut", "Open Little Bay from any app", "little bay global shortcut hotkey keyboard option command n background", only LittleBay;
    LittleBayMenuBarItem = "links.littleBayMenuBarItem", "Show Little Bay in the menu bar", "little bay menu bar status item icon tray", only LittleBay;
    LittleBayPutAwayAfterHours = "links.littleBayPutAwayAfterHours", "Put away Little Bay windows", "little bay close archive idle hours", only LittleBay;
    PeekLinksFromPinnedTabs = "links.peekLinksFromPinnedTabs", "Open a Peek window when clicking links to other sites", "peek pinned favorites";
    CmdClickCreatesTabGroup = "links.cmdClickCreatesTabGroup", "⌘-clicking links creates tab groups", "cmd command click";
    OptShiftClickOpensInGroup = "links.optShiftClickOpensInGroup", "⌥⇧-click opens tab in group", "option shift click split";

    // cleanUp
    CleanUpInactiveTabsAfterHours = "cleanUp.cleanUpInactiveTabsAfterHours", "Clean up unused tabs", "archive inactive close haven't used";
    AwakeSites = "cleanUp.awakeSites", "Always keep these sites awake", "sleep memory idle whatsapp telegram slack discord gmail spotify";
    TidyTabs = "cleanUp.tidyTabs", "Tidy Tabs", "tidy tabs sort group today topic organize broom apple intelligence arc max on device";
    TidyTabTitles = "cleanUp.tidyTabTitles", "Tidy tab titles when pinning", "tidy short name rename pinned arc max";

    // search
    CommandBarPreference = "search.commandBarPreference", "When input looks like a website", "command bar search url";
    SearchSuggestions = "search.searchSuggestions", "Show search suggestions", "autocomplete";
    CalculatorEnabled = "search.calculatorEnabled", "Calculator", "command bar math arithmetic units conversion currency exchange rates";

    // siteShortcuts
    SearchShortcutMode = "siteShortcuts.searchShortcutMode", "Shortcut mode", "arc duckduckgo bangs site search tab";
    OtherSearchEngines = "siteShortcuts.otherSearchEngines", "Your shortcuts", "custom shortcuts bang configuration url";

    // spaces
    DefaultSpaceId = "spaces.defaultSpaceId", "Default space", "new windows profile";
    OneWindowPerSpace = "spaces.oneWindowPerSpace", "One window per space", "one window per profile separate windows split chrome dia";
    SyncFolder = "spaces.syncFolder", "Sync folder", "icloud drive";

    // privacy
    Passkeys = "privacy.passkeys", "Passkeys", "passkey webauthn sign in webkit security key icloud keychain apple passwords", only WebKit;
    BlockAds = "privacy.blockAds", "Block ads", "ad blocker content";
    BlockPhishing = "privacy.blockPhishing", "Block known phishing sites", "deceptive sites scam malicious URL list";
    BlockTrackers = "privacy.blockTrackers", "Block trackers", "tracking content";
    SecureDns = "privacy.secureDns", "Secure DNS", "dns over https doh encrypted dns cloudflare quad9 nextdns mullvad resolver";
    WebKitFraudWarnings = "privacy.webKitFraudWarnings", "Warn about deceptive sites", "safe browsing phishing malware fraud webkit", only WebKit;
    Diagnostics = "privacy.diagnostics", "Crash reports and usage", "diagnostics analytics telemetry sharing daily count once a day what's sent view my data local copy anonymous ID reset export";

    // passwords
    PasswordManager = "passwords.passwordManager", "Password manager", "save fill autofill offer extension 1password bitwarden none";
    ImportPasswords = "passwords.importPasswords", "Import passwords", "csv";
    ExportPasswords = "passwords.exportPasswords", "Export passwords", "csv";
    IcloudPasswords = "passwords.icloudPasswords", "iCloud Passwords", "apple keychain verification codes extension", only Mac;
    PasswordManagerApps = "passwords.passwordManagerApps", "Password manager apps", "1password bitwarden", only Mac;

    // autofill
    SaveAddresses = "autofill.saveAddresses", "Save and fill addresses", "names email phone forms";
    SaveCreditCards = "autofill.saveCreditCards", "Save and fill credit cards", "payment";

    // filters
    ContentBlockerFilters = "filters.contentBlockerFilters", "Built-in lists", "advanced filter lists easylist content blocking";
    OwnFilterLists = "filters.ownFilterLists", "Your lists and filters", "custom filter list url subscribe adblock add list";
    MyFilters = "filters.myFilters", "My filters", "custom rules adblock syntax own filters user filters import export";

    // sitePermissions
    ZoomLevels = "sitePermissions.zoomLevels", "Zoom levels", "sites";

    // apps
    Boosts = "apps.boosts", "Boosts", "boost zap custom css site style javascript arc";
    CliControl = "apps.cliControl", "Let the bay command control Bay", "cli terminal automation agents scripts userscripts";
    ShowControlPill = "apps.showControlPill", "Show when something controls Bay", "cli automation agents pill driving indicator";
    InstallCli = "apps.installCli", "Install the bay command", "cli terminal command path";

    // extensions
    ChromeWebStore = "extensions.chromeWebStore", "Chrome Web Store", "add install";
    AddExtensionLink = "extensions.addExtensionLink", "Add from a link", "install id";
    LoadUnpackedExtension = "extensions.loadUnpackedExtension", "Load unpacked extension", "developer folder manifest";

    // calendar
    CalendarAccess = "calendar.calendarAccess", "Calendar access", "connect";
    CalendarAlertLead = "calendar.calendarAlertLead", "Show next meeting alert", "notification";
    CalendarAlertMode = "calendar.calendarAlertMode", "Show alerts", "notification center";
    CalendarPreview = "calendar.calendarPreview", "Show calendar preview", "hover pinned";
    CalendarTimeToNext = "calendar.calendarTimeToNext", "Show time to next meeting", "badge countdown";

    // advanced
    EngineMode = "advanced.engineMode", "Pages open in", "engine webkit chromium safari automatic browser engine rendering", only WebKit;
    DefaultEngine = "advanced.defaultEngine", "Default engine", "engine webkit chromium safari", only WebKit;
    EngineSwitchKeepsPage = "advanced.engineSwitchKeepsPage", "Keep the page in view while the other engine loads", "switch engine reopen scroll zoom", only WebKit;
    EngineSignIns = "advanced.engineSignIns", "Bring sign-ins along", "cookies site data sign in logged out webkit carry copy", only WebKit;
    EngineDifferences = "advanced.engineDifferences", "How engines differ", "extensions ad blocking devtools passkeys sign ins webkit chromium", only WebKit;
    ShowBookmarksImport = "advanced.showBookmarksImport", "Show the Import Bookmarks button", "bookmarks bar";
    Chromium = "advanced.chromium", "Chromium", "web engine version";

    Widevine = "advanced.widevine", "Widevine", "drm protected video playback chromium component streaming cdm";

    // streaming
    ProtectedMedia = "streaming.protectedMedia", "Open streaming sites in WebKit", "engine webkit safari mubi netflix disney prime video hulu max spotify apple tv drm protected media fairplay widevine";
    ProtectedVideoFallback = "streaming.protectedVideoFallback", "When protected video won’t play", "drm widevine fairplay video move webkit ask";
}

impl Setting {
    /// Its page and name in it, as the development harness says it: "tabs.tabLayout".
    pub const fn id(self) -> &'static str {
        self.entry().id
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|setting| setting.id() == id)
    }

    /// The page it's on.
    pub fn page(self) -> Page {
        Page::of(self.id().split('.').next().unwrap_or_default())
    }

    pub const fn title(self) -> &'static str {
        self.entry().title
    }

    /// What else it's found by.
    pub const fn words(self) -> &'static str {
        self.entry().words
    }

    pub const fn only(self) -> Option<Only> {
        self.entry().only
    }

    pub const fn need(self) -> Option<Need> {
        self.entry().need
    }
}
