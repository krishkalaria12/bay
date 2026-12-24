//! Every setting a search leads to, once: its name, the words it's found by, where it is, which desktops have it and
//! what it needs. Its row, the search and links to it all read it here.

/// What a desktop has to offer for a setting to be there. The app knows which it does (bay_platform::capabilities).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    Mac,
    AppIcon,
    LittleBay,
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
            Self::Sync => "Set up sync below to use it.",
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

/// `Name = "pane.id", "Title", "words"`, then what it depends on.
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
    WarnBeforeQuitting = "general.warnBeforeQuitting", "Warn before quitting", "cmd q confirm";
    WarnBeforeClosingWindow = "general.warnBeforeClosingWindow", "Warn before closing a window with multiple tabs", "confirm";
    BatterySaver = "general.batterySaver", "Battery saver below 20%", "performance power energy battery saver low charge unplugged chromium";
    LaunchTab = "general.launchTab", "Start on", "launch startup open new tab last tab blank restore";
    RestoreSession = "general.restoreSession", "Windows and tabs", "quit restore session preserve start fresh";
    CommandBarPreference = "general.commandBarPreference", "When input looks like a website", "command bar search url";
    AutomaticUpdateChecks = "general.automaticUpdateChecks", "Check for updates automatically", "updates";
    AutomaticUpdateDownloads = "general.automaticUpdateDownloads", "Automatically update Bay", "updates install";
    UpdateChannel = "general.updateChannel", "Update channel", "updates nightly stable beta";
    LibraryIn = "general.libraryIn", "Open Library in", "library media downloads easels archive sidebar page";
    TidyDownloads = "general.tidyDownloads", "Tidy Downloads", "tidy downloads rename readable file name apple intelligence arc max on device";
    SpellCheck = "general.spellCheck", "Check spelling as you type", "spelling spell check dictionary languages typos";
    Preferences = "general.preferences", "Transfer preferences", "export import settings shortcuts appearance search privacy blocking";
    ImportBrowser = "general.importBrowser", "Import from another browser", "chrome arc safari firefox bookmarks passwords history";

    // search
    SearchEngine = "search.searchEngine", "Default search engine", "google duckduckgo bing custom";
    SearchShortcutMode = "search.searchShortcutMode", "Shortcut mode", "arc duckduckgo bangs site search tab";
    OtherSearchEngines = "search.otherSearchEngines", "Other search engines", "custom shortcuts bang configuration url";
    SearchSuggestions = "search.searchSuggestions", "Show search suggestions", "autocomplete";
    CalculatorEnabled = "search.calculatorEnabled", "Calculator", "command bar math arithmetic units conversion currency exchange rates";

    // appearance
    Appearance = "appearance.appearance", "Appearance theme", "dark light mode";
    AdaptiveDarkMode = "appearance.adaptiveDarkMode", "Adaptive dark mode", "dark websites dark pages force dark dark reader night mode invert darken web content color scheme";
    DockWindowCount = "appearance.dockWindowCount", "Show window count on the Dock icon", "badge mac windows minimized", only Mac;
    Density = "appearance.density", "Density", "comfortable compact rows icons size";
    WindowMaterial = "appearance.windowMaterial", "Window", "solid glass transparent material background";
    SidebarPosition = "appearance.sidebarPosition", "Sidebar", "left right position side";
    ShowSidebarOnOption = "appearance.showSidebarOnOption", "Hold Option to show the hidden sidebar", "alt option key peek auto-hide reveal", only Mac, needs SidebarTabs;
    HideSingleSpaceHeader = "appearance.hideSingleSpaceHeader", "Hide the space header with only one space", "space name title sidebar", needs SidebarTabs;
    AddressBar = "appearance.addressBar", "Address bar", "url toolbar location";
    AppIcon = "appearance.appIcon", "App icon", "dock", only AppIcon;

    // tabs
    TabLayout = "tabs.tabLayout", "Tab layout", "sidebar top vertical horizontal";
    HideToolbarWhileScrolling = "tabs.hideToolbarWhileScrolling", "Hide toolbar while scrolling", "auto hide", needs TopTabs;
    NewTabPosition = "tabs.newTabPosition", "Add new tabs to the top", "position order bottom left right";
    WarnBeforeClosingLastTab = "tabs.warnBeforeClosingLastTab", "Warn before closing last tab in a space", "confirm";
    TabReorderHaptics = "tabs.tabReorderHaptics", "Haptic feedback when reordering tabs", "trackpad drag";
    ExtendWebsiteColor = "tabs.extendWebsiteColor", "Extend website color into tab bar", "color tint", needs TopTabs;
    AutoPictureInPicture = "tabs.autoPictureInPicture", "Automatic Picture in Picture", "pip video call";
    AutoGroupMeetingTabs = "tabs.autoGroupMeetingTabs", "Automatically group tabs for meetings", "tab groups";
    TidyTabTitles = "tabs.tidyTabTitles", "Tidy tab titles when pinning", "tidy short name rename pinned arc max";
    TidyTabs = "tabs.tidyTabs", "Tidy Tabs", "tidy tabs sort group today topic organize broom apple intelligence arc max on device";
    AwakeSites = "tabs.awakeSites", "Always keep these sites awake", "sleep memory idle whatsapp telegram slack discord gmail spotify";
    UnreadBadges = "tabs.unreadBadges", "Show unread counts on favorites", "badge notification count gmail slack x discord unread";
    Previews = "tabs.previews", "Previews", "hover folders groups gmail github calendar";
    CleanUpInactiveTabsAfterHours = "tabs.cleanUpInactiveTabsAfterHours", "Clean up", "archive inactive close unused tabs";

    // sync
    SyncFolder = "sync.syncFolder", "Sync folder", "icloud drive";
    SyncContents = "sync.syncContents", "What syncs", "bookmarks history passwords", needs Sync;
    SyncDevices = "sync.syncDevices", "Devices", "mac connect", needs Sync;

    // spaces
    DefaultSpaceId = "spaces.defaultSpaceId", "Default space", "new windows profile";

    // links
    OpenLinksInLittleBay = "links.openLinksInLittleBay", "Default", "links from other apps little bay discord slack mail default most recent space destination";
    ExternalLinkRules = "links.externalLinkRules", "Link rules", "air traffic routing url contains equal exact query fragment wildcard domain source app bundle id space little bay new window default most recent discord slack mail peek";
    LittleBayShortcut = "links.littleBayShortcut", "Open Little Bay from any app", "little bay global shortcut hotkey keyboard option command n background", only LittleBay;
    LittleBayMenuBarItem = "links.littleBayMenuBarItem", "Show Little Bay in the menu bar", "little bay menu bar status item icon tray", only LittleBay;
    LittleBayPutAwayAfterHours = "links.littleBayPutAwayAfterHours", "Put away Little Bay windows", "little bay close archive idle hours", only LittleBay;
    PeekLinksFromPinnedTabs = "links.peekLinksFromPinnedTabs", "Open a Peek window when clicking links to other sites", "peek pinned favorites";
    CmdClickCreatesTabGroup = "links.cmdClickCreatesTabGroup", "⌘-clicking links creates tab groups", "cmd command click";
    OptShiftClickOpensInGroup = "links.optShiftClickOpensInGroup", "⌥⇧-click opens tab in group", "option shift click split";

    // passwords
    PasswordManager = "passwords.passwordManager", "Password manager", "save fill autofill offer extension 1password bitwarden none";
    ImportPasswords = "passwords.importPasswords", "Import passwords", "csv";
    ExportPasswords = "passwords.exportPasswords", "Export passwords", "csv";
    IcloudPasswords = "passwords.icloudPasswords", "iCloud Passwords", "apple keychain verification codes extension", only Mac;
    PasswordManagerApps = "passwords.passwordManagerApps", "Password manager apps", "1password bitwarden", only Mac;

    // privacy
    SecureDns = "privacy.secureDns", "Secure DNS", "dns over https doh encrypted dns cloudflare quad9 nextdns mullvad resolver";
    OwnFilterLists = "privacy.ownFilterLists", "Your lists and filters", "custom filter list url subscribe adblock add list";
    MyFilters = "privacy.myFilters", "My filters", "custom rules adblock syntax own filters user filters import export";
    BlockAds = "privacy.blockAds", "Block ads", "ad blocker content";
    BlockTrackers = "privacy.blockTrackers", "Block trackers", "tracking content";
    ContentBlockerFilters = "privacy.contentBlockerFilters", "Advanced settings", "filter lists easylist content blocking";
    SitePermissions = "privacy.sitePermissions", "Site permissions", "camera microphone location pop-ups notifications";
    ExternalAppAllowances = "privacy.externalAppAllowances", "Apps allowed to open links", "external";
    ZoomLevels = "privacy.zoomLevels", "Zoom levels", "sites";
    Diagnostics = "privacy.diagnostics", "Crash reports and usage", "diagnostics analytics telemetry sharing what's sent view my data local copy anonymous ID reset export";

    // autofill
    SaveAddresses = "autofill.saveAddresses", "Save and fill addresses", "names email phone forms";
    SaveCreditCards = "autofill.saveCreditCards", "Save and fill credit cards", "payment";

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
    ShowFullUrl = "advanced.showFullUrl", "Show full URL in the address bar", "address";
    WarnBeforeMovingTabsToSpace = "advanced.warnBeforeMovingTabsToSpace", "Warn before moving tabs between spaces", "confirm";
    ShowBookmarksImport = "advanced.showBookmarksImport", "Show the Import bookmarks button", "bookmarks bar";
    Boosts = "advanced.boosts", "Boosts", "boost zap custom css site style javascript arc";
    CliControl = "advanced.cliControl", "Let the bay command control Bay", "cli terminal automation agents scripts userscripts";
    McpAgents = "advanced.mcpAgents", "Coding agents (MCP)", "mcp model context protocol claude code codex cursor vscode agent ai";
    InstallCli = "advanced.installCli", "Install the bay command", "cli terminal command path";
    History = "advanced.history", "History", "visited pages";
    Downloads = "advanced.downloads", "Downloads", "files";
    Chromium = "advanced.chromium", "Chromium", "web engine version";

    // liveFolders
    LiveFolders = "liveFolders.liveFolders", "Live folders", "refresh";

    // plugins
    Plugins = "plugins.plugins", "Plugins", "plugin add install script manifest commands toolbar sidebar view theme";

    // engines
    EngineMode = "engines.engineMode", "Pages open in", "engine webkit chromium safari automatic browser engine rendering";
    DefaultEngine = "engines.defaultEngine", "Default engine", "engine webkit chromium safari";
    SiteEngines = "engines.siteEngines", "Site rules", "engine webkit chromium safari website per site always open";
    ProtectedMedia = "engines.protectedMedia", "Streaming sites", "engine webkit safari netflix disney prime video hulu max spotify apple tv drm protected media fairplay widevine";
    ProtectedVideoFallback = "engines.protectedVideoFallback", "When protected video won't play", "drm widevine fairplay video move webkit ask";
    EngineSwitchKeepsPage = "engines.engineSwitchKeepsPage", "Keep the page in view while the other engine loads", "switch engine reopen scroll zoom";
    EngineSignIns = "engines.engineSignIns", "Bring sign-ins along", "cookies site data sign in logged out webkit carry copy";
    WebKitFraudWarnings = "engines.webKitFraudWarnings", "Warn about deceptive sites", "safe browsing phishing malware fraud webkit";
    Passkeys = "engines.passkeys", "Passkeys", "passkey webauthn sign in webkit security key icloud keychain apple passwords";
    EngineDifferences = "engines.engineDifferences", "How engines differ", "extensions ad blocking devtools passkeys sign ins webkit chromium";
}

impl Setting {
    /// Its pane and name in it, as links and the development harness say it: "tabs.tabLayout".
    pub const fn id(self) -> &'static str {
        self.entry().id
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|setting| setting.id() == id)
    }

    /// The pane it's in.
    pub fn pane(self) -> &'static str {
        self.id().split('.').next().unwrap_or_default()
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

    /// The need that keeps it from doing anything with these settings, and sync on or off.
    pub fn unmet(self, settings: &bay_state::store::Settings, syncing: bool) -> Option<Need> {
        self.need().filter(|need| !need.met(settings, syncing))
    }
}
