//! The app's service bus, declared once: every verb it asks the desktop, every event it hears back, and which desktops
//! have each. A verb is a name ("area.method") with JSON in and out; what has no answer is null.
//!
//! `cargo xtask service-verbs --update` writes Swift's names (bay-engine/swift/ServiceNames.g.swift) and the tables in
//! bay-platform's SERVICES.md from here, and its check finds a verb nobody answers on the Mac. On Windows and Linux
//! bay-platform's services/routes.rs gives each one its host call.

use Support::*;

/// Who answers a verb, or sends an event, on one desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// The desktop's own code: Swift on macOS, the Chromium host on Windows and Linux.
    Native,
    /// The app itself (bay-import-ui's native.rs).
    InProcess,
    /// Routed to the Chromium host, which doesn't have it: why.
    HostLacks(&'static str),
    /// Nobody: this capability (bay-platform's capabilities.rs) is off there, and its controls with it.
    Without(&'static str),
    /// Nobody: why, or what the app does instead.
    No(&'static str),
}

/// A verb or an event as it's declared.
#[derive(Debug)]
pub struct Entry {
    /// What it goes by on the way to the desktop.
    pub name: &'static str,
    pub doc: &'static str,
    pub on: Desktops,
}

#[derive(Clone, Copy, Debug)]
pub struct Desktops {
    pub macos: Support,
    pub windows: Support,
    pub linux: Support,
}

const fn on(macos: Support, windows_and_linux: Support) -> Desktops {
    Desktops {
        macos,
        windows: windows_and_linux,
        linux: windows_and_linux,
    }
}

const fn not_on_linux(why: &'static str) -> Desktops {
    Desktops {
        linux: HostLacks(why),
        ..EVERYWHERE
    }
}

const EVERYWHERE: Desktops = on(Native, Native);
const IN_PROCESS: Desktops = on(InProcess, InProcess);

/// An enum whose values each go by a name.
macro_rules! named {
    (
        $(#[$meta:meta])*
        $name:ident;
        $(
            $(#[doc = $doc:literal])*
            $entry:ident = $wire:literal, $on:expr;
        )*
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($(#[doc = $doc])* $entry,)*
        }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$entry),*];

            pub fn declared(self) -> &'static Entry {
                const ENTRIES: &[Entry] = &[
                    $(Entry { name: $wire, doc: concat!($($doc),*), on: $on }),*
                ];
                &ENTRIES[self as usize]
            }

            pub fn name(self) -> &'static str {
                self.declared().name
            }

            pub fn named(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|entry| entry.name() == name)
            }
        }
    };
}

named! {
    /// What the app asks the desktop.
    Verb;

    /// The system's motion, contrast and transparency settings; from now on their changes are sent.
    AccessibilityStart = "accessibility.start", EVERYWHERE;

    /// Answers a question about a page with the on-device model.
    AskPageAsk = "askPage.ask", on(Native, Without("on_device_model"));
    /// Whether the model can answer now, or why not.
    AskPageStatus = "askPage.status", on(Native, Without("on_device_model"));

    /// A day in the system's short form, for the calendar preview.
    CalendarShortDate = "calendar.shortDate", on(Native, No("the app writes the date itself"));

    /// Chrome's tab strips as they are now.
    EngineTabStrips = "engine.tabStrips", EVERYWHERE;
    /// Changes one of Chrome's tab strips.
    EngineTabStripCommand = "engine.tabStripCommand", EVERYWHERE;

    /// The browsers found on this computer.
    ImportList = "import.list", on(No("the app looks for them itself"), InProcess);
    /// Starts a job, which owns what's unlocked and read for it: false when it's already there.
    ImportBegin = "import.begin", IN_PROCESS;
    /// Ends a job: its reads stop, and what it kept goes.
    ImportForget = "import.forget", IN_PROCESS;
    /// Opens a browser's saved secrets for the job, with its primary password or the system's key.
    ImportUnlock = "import.unlock", IN_PROCESS;
    /// Reads a browser profile; cookies and cards stay behind a token that works once, for ten minutes.
    ImportRead = "import.read", IN_PROCESS;
    /// Writes what a token stands for into a Bay profile, and answers the next token.
    ImportWrite = "import.write", IN_PROCESS;
    /// The extensions of a browser profile.
    ImportExtensions = "import.extensions", IN_PROCESS;
    /// Installs a browser profile's extension in a Bay profile.
    ImportExtension = "import.extension", IN_PROCESS;
    /// The jobs there are, for the dev harness.
    ImportDebug = "import.debug", IN_PROCESS;
    /// Whether Bay can read Safari's data (Full Disk Access).
    ImportSafariAccess = "import.safariAccess", on(InProcess, Without("safari_and_dia_import"));
    /// Reads Safari's data, or an export of it.
    ImportSafari = "import.safari", on(InProcess, Without("safari_and_dia_import"));
    /// Whether Dia is open and lets Bay read its tabs, asking for that when told to.
    ImportDiaStatus = "import.diaStatus", on(Native, Without("safari_and_dia_import"));
    /// Dia's open tabs.
    ImportDiaTabs = "import.diaTabs", on(Native, Without("safari_and_dia_import"));
    /// Opens Dia in the background.
    ImportOpenDia = "import.openDia", on(Native, Without("safari_and_dia_import"));
    /// Opens the System Settings pane that lets Bay read another browser.
    ImportSettings = "import.settings", on(Native, Without("safari_and_dia_import"));

    /// Takes AppleScript commands and the Dock menu's from now on.
    IntegrationStart = "integration.start", on(Native, Without("mac_integration"));
    /// The pages offered to Handoff, and the Dock's windows.
    IntegrationPublish = "integration.publish", on(Native, Without("mac_integration"));
    /// The windows, tabs and profiles AppleScript reads.
    IntegrationScripts = "integration.scripts", on(Native, Without("mac_integration"));
    /// What AppleScript was given is stale: the next script asks for it again.
    IntegrationInvalidateScripts = "integration.invalidateScripts", on(Native, Without("mac_integration"));
    /// A script command's result.
    IntegrationReply = "integration.reply", on(Native, Without("mac_integration"));
    /// What a test instance published, for the dev harness.
    IntegrationInspect = "integration.inspect", on(Native, Without("mac_integration"));
    /// Tells the Dock tile the app's icon changed.
    IntegrationIconChanged = "integration.iconChanged", on(Native, Without("app_icon"));

    /// A pinned file or folder, or one under it: where it is and whether Bay can read it.
    LocalFilesInspect = "localFiles.inspect", EVERYWHERE;
    /// What a folder holds.
    LocalFilesList = "localFiles.list", EVERYWHERE;
    /// Opens a file: the access to read it as a page, or its own app.
    LocalFilesOpen = "localFiles.open", EVERYWHERE;
    /// Asks the person where a pin's file is now; the pin keeps its path.
    LocalFilesReconnect = "localFiles.reconnect", EVERYWHERE;
    /// Keeps access to files the system handed over.
    LocalFilesGrant = "localFiles.grant",
        on(Native, No("the host keeps the access when it takes a drop (`files::accept_drop`)"));
    /// Watches the folders the sidebar lists, and only those.
    LocalFilesWatch = "localFiles.watch",
        on(Native, No("the host has no folder watch; a pinned folder is read again when it's reopened"));
    /// The folder's screenshots since a time.
    LocalFilesScreenshots = "localFiles.screenshots", on(Native, No("the app reads the folder itself (`files::screenshots`)"));
    /// Drags a file out of a window.
    LocalFilesDrag = "localFiles.drag", on(Native, HostLacks("it can start a drag only from a web page"));
    /// Drops files on a window, for the dev harness.
    LocalFilesDevDrop = "localFiles.devDrop", on(Native, HostLacks("for checks on macOS"));

    /// Sends what the person does with Bay's notifications from now on.
    NotificationsStart = "notifications.start", on(Native, No("the host sends it from the start"));
    /// Whether Bay may notify: granted, denied or not asked yet.
    NotificationsPermission = "notifications.permission", not_on_linux("Linux has no permission for it");
    /// Asks the person to let Bay notify.
    NotificationsRequest = "notifications.request", not_on_linux("Linux has no permission for it");
    /// Shows a notification.
    NotificationsPost = "notifications.post", EVERYWHERE;
    /// Takes notifications down.
    NotificationsRemove = "notifications.remove", EVERYWHERE;
    /// Opens the system's notification settings.
    NotificationsOpenSettings = "notifications.openSettings", not_on_linux("Linux has no permission for it");
    /// What a test instance would have shown, for the dev harness.
    NotificationsStandIn = "notifications.standIn", on(Native, No("for checks on macOS"));

    /// Whether the system asks for less motion.
    OnboardingReduceMotion = "onboarding.reduceMotion", on(Native, No("GPUI's own setting is used"));
    /// Plays the intro's music.
    OnboardingIntro = "onboarding.intro", on(Native, Without("mac_integration"));
    /// Mutes the intro's music, or not.
    OnboardingMute = "onboarding.mute", on(Native, Without("mac_integration"));
    /// The person skipped the intro: its music fades out.
    OnboardingIntroSkip = "onboarding.introSkip", on(Native, Without("mac_integration"));
    /// The intro is over: its music fades out.
    OnboardingIntroStop = "onboarding.introStop", on(Native, Without("mac_integration"));
    /// Whether Bay is in the Dock, adding it when told to.
    OnboardingSystem = "onboarding.system", on(Native, Without("mac_integration"));

    /// A date in the system's own form, with the time when asked.
    PagesDateText = "pages.dateText", on(Native, No("the app writes the date itself"));

    /// A pinned tab's selected tile, drawn from its icon.
    PinnedTileRender = "pinnedTile.render", on(Native, No("the app draws the tile itself"));

    /// Opens a plugin's own page, the sandbox of plugins made for the first plugin API.
    PluginsStart = "plugins.start", on(Native, Without("plugin_processes"));
    /// Closes a plugin's page.
    PluginsStop = "plugins.stop", on(Native, Without("plugin_processes"));
    /// Sends a plugin's page a message.
    PluginsPost = "plugins.post", on(Native, Without("plugin_processes"));

    /// Deletes a profile's engine data, and answers what it couldn't (`remaining`).
    ProfilesDeleteData = "profiles.deleteData", EVERYWHERE;

    /// A search engine's icon as a small PNG.
    SettingsIcon = "settings.icon", on(Native, No("Settings keeps its own icon"));
    /// A number in the system's form.
    SettingsGrouped = "settings.grouped", on(Native, No("the app groups the digits itself"));
    /// Sends changes of the ad blocker and the system's colors from now on.
    SettingsWatch = "settings.watch", on(Native, No("Settings reads them when it opens"));

    /// Asks where to save a text file, and saves it: null when the person cancels.
    SharingSaveText = "sharing.saveText", EVERYWHERE;
    /// The text of a file the person picks: null when they cancel.
    SharingOpenText = "sharing.openText", EVERYWHERE;
    /// Watches these shared folders, and only these.
    SharingWatch = "sharing.watch", EVERYWHERE;
    /// Opens the share sheet for a file, with the link it stands for.
    SharingFile = "sharing.file", on(Native, Without("share_sheet"));
    /// Opens the share sheet for a page's link.
    SharingLink = "sharing.link", on(Native, Without("share_sheet"));
    /// Opens the share sheet for a folder, where iCloud Drive invites people to it.
    SharingFolder = "sharing.folder", on(Native, Without("share_sheet"));

    /// Hears the tab switcher's keys wherever the keyboard is, while it's open.
    SwitcherCapture = "switcher.capture", on(Native, No("GPUI hears the keys"));
    /// Sends the switcher a key or a click, for the dev harness.
    SwitcherFixture = "switcher.fixture", on(Native, No("for checks on macOS"));

    /// A profile's saved passwords, for sync.
    SyncReadPasswords = "sync.readPasswords", on(InProcess, Native);

    /// The Recovery Kit as a PDF.
    SyncKitPdf = "syncKit.pdf", on(Native, Without("recovery_kit_pdf"));
    /// The PDF's page as a picture.
    SyncKitPreview = "syncKit.preview", on(Native, Without("recovery_kit_pdf"));

    /// Whether the on-device model can name downloads.
    TidyNamesAvailable = "tidyNames.available", on(Native, Without("on_device_model"));
    /// A tidier name for a download.
    TidyNamesSuggest = "tidyNames.suggest", on(Native, Without("on_device_model"));
    /// Whether the on-device model can group tabs, or why not.
    TidyTabsStatus = "tidyTabs.status", on(Native, Without("on_device_model"));
    /// Groups tabs by a prompt.
    TidyTabsGroup = "tidyTabs.group", on(Native, Without("on_device_model"));

    /// Whether this Mac translates on the device.
    TranslateAvailable = "translate.available", on(Native, Without("on_device_translation"));
    /// The languages the person reads, their first one first.
    TranslateUserLanguages = "translate.userLanguages", on(Native, Without("on_device_translation"));
    /// A language's name in the person's own.
    TranslateLanguageName = "translate.languageName", on(Native, Without("on_device_translation"));
    /// The language a text is in.
    TranslateDetect = "translate.detect", on(Native, Without("on_device_translation"));
    /// Whether two languages are installed, could be, or aren't supported.
    TranslateStatus = "translate.status", on(Native, Without("on_device_translation"));
    /// Every language there is.
    TranslateSupportedLanguages = "translate.supportedLanguages", on(Native, Without("on_device_translation"));
    /// Downloads two languages, once the person agrees.
    TranslatePrepare = "translate.prepare", on(Native, Without("on_device_translation"));
    /// Translates a page's blocks, each of several pieces of text.
    TranslateBlocks = "translate.blocks", on(Native, Without("on_device_translation"));
    /// Translates texts on their own.
    TranslateTexts = "translate.texts", on(Native, Without("on_device_translation"));

    /// Where the updater stands. On Linux the package manager updates Bay, so it's never available.
    UpdaterState = "updater.state", EVERYWHERE;
    /// Starts the updater, which the host does itself, and answers its state.
    UpdaterStart = "updater.start", EVERYWHERE;
    /// Checks, installs or changes a preference, and answers the new state. A Windows build's channel is fixed.
    UpdaterAction = "updater.action", not_on_linux("the package manager updates Bay");
    /// When the updater last checked, in words.
    UpdaterLastCheck = "updater.lastCheck", on(Native, No("Settings says “Not checked yet.”"));
    /// Gives a test instance's updater a state, for the dev harness.
    UpdaterFixture = "updater.fixture", on(Native, No("for checks on macOS"));
    /// What a test instance's updater was asked, for the dev harness.
    UpdaterActions = "updater.actions", on(Native, No("for checks on macOS"));

    /// Sends WebKit's downloads and permission requests from now on.
    WebkitStart = "webkit.start", on(Native, Without("webkit_pages"));
    /// The person's answer to a permission request.
    WebkitResolvePermission = "webkit.resolvePermission", on(Native, Without("webkit_pages"));
    /// Pauses, resumes or cancels a download.
    WebkitDownloadCommand = "webkit.downloadCommand", on(Native, Without("webkit_pages"));
    /// The person's answer to a link that opens another app.
    WebkitResolveExternalApp = "webkit.resolveExternalApp", on(Native, Without("webkit_pages"));
    /// The links a profile's pages may open in an app without asking.
    WebkitExternalAppAllowances = "webkit.externalAppAllowances", on(Native, Without("webkit_pages"));
    /// Stops a site's links opening an app without asking.
    WebkitRemoveExternalAppAllowance = "webkit.removeExternalAppAllowance", on(Native, Without("webkit_pages"));
    /// A private window closed: its data goes.
    WebkitEndPrivateSession = "webkit.endPrivateSession", on(Native, Without("webkit_pages"));
    /// A site's camera and microphone settings.
    WebkitSitePermissions = "webkit.sitePermissions", on(Native, Without("webkit_pages"));
    /// Changes a site's camera or microphone setting.
    WebkitSetSitePermission = "webkit.setSitePermission", on(Native, Without("webkit_pages"));
    /// Clears kinds of a profile's data since a time.
    WebkitClearBrowsingData = "webkit.clearBrowsingData", on(Native, Without("webkit_pages"));
    /// Warns about deceptive sites, or not.
    WebkitSetFraudWarnings = "webkit.setFraudWarnings", on(Native, Without("webkit_pages"));
    /// The zoom a host's pages open at.
    WebkitSetZoom = "webkit.setZoom", on(Native, Without("webkit_pages"));
    /// Whether pages can use the Mac's passkeys.
    WebkitPasskeyAccess = "webkit.passkeyAccess", on(Native, Without("webkit_pages"));
    /// Asks the person to let pages use the Mac's passkeys.
    WebkitRequestPasskeyAccess = "webkit.requestPasskeyAccess", on(Native, Without("webkit_pages"));
    /// A site's cookies in either engine's store.
    WebkitSiteCookies = "webkit.siteCookies", on(Native, Without("webkit_pages"));
    /// Writes and removes a site's cookies in either engine's store.
    WebkitApplySiteCookies = "webkit.applySiteCookies", on(Native, Without("webkit_pages"));
}

named! {
    /// What the desktop tells the app. Each has one subscriber.
    Event;

    /// The settings `accessibility.start` answers changed: how they are now.
    AccessibilityChanged = "accessibility.changed", EVERYWHERE;
    /// One of Chrome's tab strips changed.
    EngineTabStrip = "engine.tabStrip", EVERYWHERE;
    /// An AppleScript command, answered with `integration.reply`.
    IntegrationCommand = "integration.command", on(Native, Without("mac_integration"));
    /// The person used the Dock menu.
    IntegrationDock = "integration.dock", on(Native, Without("mac_integration"));
    /// A script reads the windows and tabs: `integration.scripts` is wanted before this returns.
    IntegrationReadScripts = "integration.readScripts", on(Native, Without("mac_integration"));
    /// A watched folder changed.
    LocalFilesChanged = "localFiles.changed", on(Native, No("nothing is watched (`localFiles.watch`)"));
    /// The person clicked or closed one of Bay's notifications.
    NotificationsResponse = "notifications.response", EVERYWHERE;
    /// A plugin's page ended, and why.
    PluginsExit = "plugins.exit", on(Native, Without("plugin_processes"));
    /// A plugin's page sent a message.
    PluginsMessage = "plugins.message", on(Native, Without("plugin_processes"));
    /// The ad blocker's settings changed.
    SettingsBlockerChanged = "settings.blockerChanged", on(Native, No("nothing is watched (`settings.watch`)"));
    /// The system's colors changed.
    SettingsColorsChanged = "settings.colorsChanged", on(Native, No("nothing is watched (`settings.watch`)"));
    /// Something in a watched shared folder changed.
    SharingFolderChanged = "sharing.folderChanged", EVERYWHERE;
    /// What the switcher's keys mean: commit, cancel, next or previous.
    SwitcherInput = "switcher.input", on(Native, No("GPUI hears the keys"));
    /// The updater's state changed: how it is now.
    UpdaterChanged = "updater.changed", not_on_linux("the package manager updates Bay");
    /// Links another app opened in Bay.
    UpdaterOpenUrls = "updater.openUrls", on(Native, No("they arrive with the host's app events"));
    /// A WebKit download started, moved on or ended.
    WebkitOnDownload = "webkit.onDownload", on(Native, Without("webkit_pages"));
    /// A WebKit page asks for a permission.
    WebkitOnPermission = "webkit.onPermission", on(Native, Without("webkit_pages"));
    /// A WebKit page's permission request is over.
    WebkitOnPermissionDismissed = "webkit.onPermissionDismissed", on(Native, Without("webkit_pages"));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "localFiles.devDrop" as its value is called.
    fn value(name: &str) -> String {
        let capital = |part: &str| part[..1].to_uppercase() + &part[1..];
        name.split('.').map(capital).collect()
    }

    #[test]
    fn each_goes_by_its_own_name() {
        for &verb in Verb::ALL {
            assert_eq!(value(verb.name()), format!("{verb:?}"));
            assert_eq!(Verb::named(verb.name()), Some(verb));
        }
        for &event in Event::ALL {
            assert_eq!(value(event.name()), format!("{event:?}"));
            assert_eq!(Event::named(event.name()), Some(event));
        }
        assert_eq!(Verb::named("notifications.pots"), None);
    }
}
