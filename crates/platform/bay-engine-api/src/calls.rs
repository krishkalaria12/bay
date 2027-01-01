//! Every engine call, once: its arguments and what it answers. The app makes `SERVICES`; `HOST_SERVICES` are the host
//! glue's own. `cargo xtask engine-calls --update` writes the C++ side from these (nn_calls.g.h, nn_calls.g.cc and
//! nn_dispatch.cc in engine/chromium/src/chrome/browser/bay); each call's behaviour is described in its nn_*.h there.
//!
//! An argument that is an `Option` may be left out. An answer's `Option` may be null.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::schema::{
    self, Choice, Field, Kind, Record, Sent, Shape, answered, choice, key, record, sent, services,
};
use crate::secret::Secret;

answered! {
    /// Done: there's nothing else to say.
    Done { ok: bool }
}

services! {
    /// The calls the app may make. Windows and Linux allow only these.
    SERVICES;

    // Telemetry.

    /// Starts counting for a consent period (its number as text: it doesn't fit a double).
    nn_telemetry_set_period(TelemetrySetPeriod { epoch: String, since_ms: f64 }) -> Done;
    /// The period's counts since the last time they were taken.
    nn_telemetry_take(TelemetryTake { epoch: String }) -> TelemetryCounts;

    // History, favicons and closed tabs.

    /// One entry a page, newest first, with its newest visits. `since_ms` leaves out the ones before.
    nn_history_query(HistoryQuery {
        max_urls as "maxUrls": Option<u32>,
        max_visits as "maxVisits": Option<u32>,
        since_ms as "sinceMs": Option<f64>,
    }) -> HistoryEntries;
    /// Adds each visit Chrome doesn't have yet, within `tolerance_ms` of its own (1000 when left out).
    nn_history_add(HistoryAdd {
        pages: Vec<VisitedPage>,
        tolerance_ms as "toleranceMs": Option<f64>,
    }) -> HistoryAdded;
    /// Chrome's importer's way: one visit a row.
    nn_history_import(HistoryImport { rows: Vec<ImportedPage> }) -> Done;
    nn_history_delete_urls(HistoryDeleteUrls { urls: Vec<String> }) -> Done;
    /// From now on the profile's changes are sent as "history.changed" and "favicons.changed".
    nn_history_watch(HistoryWatch {}) -> Done;
    /// Icons by page, and by their own address, at about `size` pixels. What has none is left out.
    nn_favicons_get(FaviconsGet {
        pages: Vec<String>,
        icons: Vec<String>,
        size: Option<u32>,
    }) -> Favicons;
    /// Keeps an icon (a base64 PNG) for a page that was never visited.
    nn_favicons_set(FaviconsSet { page: String, icon: String, png: String }) -> FaviconStored;
    /// Answers once the last session's closed tabs are loaded.
    nn_tab_restore_load(TabRestoreLoad {}) -> Done;

    // Bookmarks.

    /// The whole tree, once it's loaded.
    nn_bookmarks_tree(BookmarksTree {}) -> Bookmarks;
    /// Edits in order, stopping at the first that can't apply.
    nn_bookmarks_apply(BookmarksApply { ops: Vec<Value> }) -> BookmarksApplied;
    /// From now on other changes are sent as "bookmarks.changed".
    nn_bookmarks_watch(BookmarksWatch {}) -> Done;

    // Downloads.

    /// Every download of the profile and its private ones, once they're loaded. It starts the download events.
    nn_downloads_list(DownloadsList {}) -> Downloads;
    nn_downloads_pause(DownloadsPause { id: String }) -> Done;
    nn_downloads_resume(DownloadsResume { id: String }) -> Done;
    nn_downloads_cancel(DownloadsCancel { id: String }) -> Done;
    /// Erases the records of ended downloads, never their files.
    nn_downloads_remove(DownloadsRemove { ids: Vec<String> }) -> DownloadsMissing;

    // Preferences, suggestions, spelling and the spare page.

    /// One of the preferences nn_prefs.h allows, by Chrome's name.
    nn_prefs_get(PrefsGet { name: String }) -> Pref;
    /// A value of the preference's own type. Refused with "managed" when a policy fixes it.
    nn_prefs_set(PrefsSet { name: String, value: Value }) -> Done;
    /// The search engine's own answer at `url`. A newer call by the same `client` ends its last one.
    nn_search_suggestions(SearchSuggestions { client: String, url: String }) -> Suggestions;
    /// Starts one renderer ahead of the page that will want it.
    nn_spare_warmup(SpareWarmup {}) -> SpareWarmed;
    /// The words added to the profile's dictionary.
    nn_spell_words(SpellWords {}) -> SpellingWords;
    nn_spell_word(SpellWord { word: String, add: bool }) -> SpellingChanged;

    // The bay command.

    /// The command's server: how it is, or on and off, or which tab is in use (-1: none), or one plugin request.
    nn_cli_control(CliControl {
        endpoint: Option<bool>,
        plugin: Option<String>,
        reply: Option<Value>,
        active: Option<i32>,
        on: Option<bool>,
        approved_control as "approvedControl": Option<bool>,
    }) -> Value;
    /// The coding agents with access, and the ones waiting for an answer.
    nn_cli_agents(CliAgentsList {}) -> CliAgents;
    /// Lets an agent use these engine profiles (left out: every one), or refuses it.
    nn_cli_agent_answer(CliAgentAnswer {
        agent: String,
        allow: bool,
        profiles: Option<Vec<String>>,
    }) -> Done;
    nn_cli_agent_revoke(CliAgentRevoke { agent: String }) -> Done;

    // Saved passwords.

    nn_passwords_list(PasswordsList {}) -> Passwords;
    /// Asks the person to authenticate, unless they just did or nothing is saved.
    nn_passwords_unlock(PasswordsUnlock {}) -> PasswordsUnlocked;
    /// The password, or null when the person didn't authenticate.
    nn_passwords_reveal(PasswordsReveal { origin: String, username: String }) -> PasswordRevealed;
    nn_passwords_add(PasswordsAdd { origin: String, username: String, password: Secret }) -> Done;
    /// Changes what's given, once the person has authenticated.
    nn_passwords_update(PasswordsUpdate {
        origin: String,
        username: String,
        new_username as "newUsername": Option<String>,
        new_password as "newPassword": Option<Secret>,
    }) -> Done;
    nn_passwords_remove(PasswordsRemove { origin: String, username: String }) -> Done;
    /// The sites passwords are never saved for.
    nn_passwords_exceptions(PasswordsExceptions {}) -> Origins;
    /// Takes a site off that list.
    nn_passwords_allow(PasswordsAllow { origin: String }) -> Done;

    // Autofill.

    nn_autofill_addresses(AutofillAddresses {}) -> SavedAddresses;
    nn_autofill_cards(AutofillCards {}) -> SavedCards;
    /// Saves every field; one left out is emptied.
    nn_autofill_save_address(AutofillSaveAddress { address: AddressToSave }) -> Saved;
    /// Saves the fields given. A new card needs its number.
    nn_autofill_save_card(AutofillSaveCard { card: CardToSave, number: Option<Secret> }) -> Saved;
    /// An address or a card.
    nn_autofill_remove(AutofillRemove { id: String }) -> Done;
    /// A card's full number, or null when the person didn't authenticate.
    nn_autofill_card_number(AutofillCardNumber { id: String }) -> CardNumber;

    // Extensions.

    nn_extensions_list(ExtensionsList {}) -> Extensions;
    nn_extensions_set_enabled(ExtensionsSetEnabled { id: String, enabled: bool }) -> Done;
    /// Changes the settings given.
    nn_extensions_configure(ExtensionsConfigure {
        id: String,
        pinned: Option<bool>,
        incognito: Option<bool>,
        file_access as "fileAccess": Option<bool>,
        site_access as "siteAccess": Option<SiteAccess>,
    }) -> Done;
    nn_extensions_reload(ExtensionsReload { id: String }) -> Done;
    nn_extensions_uninstall(ExtensionsUninstall { id: String }) -> Done;
    /// Loads an unpacked extension from its folder.
    nn_extensions_install(ExtensionsInstall { path: String }) -> ExtensionInstalled;

    // Site settings, zoom and external apps.

    /// Every setting of the site, or the one named.
    nn_site_settings_get(SiteSettingsGet {
        origin: String,
        kind as "type": Option<String>,
    }) -> SiteSettings;
    /// "default" takes the site's own value away.
    nn_site_settings_set(SiteSettingsSet {
        origin: String,
        kind as "type": String,
        value: String,
    }) -> Done;
    /// The sites with a value of their own.
    nn_site_settings_origins(SiteSettingsOrigins {}) -> Origins;
    nn_site_settings_reset(SiteSettingsReset { origin: String }) -> Done;
    /// The site's cookies and storage.
    nn_site_data_clear(SiteDataClear { origin: String }) -> SiteDataCleared;
    /// The hosts with a zoom level of their own. `tab` (Chrome's id) means that tab's profile, a private one's too.
    nn_zoom_list(ZoomList { tab: Option<i32> }) -> ZoomLevels;
    nn_zoom_set(ZoomSet { host: String, level: f64, tab: Option<i32> }) -> Done;
    /// The apps a site may open without asking.
    nn_external_apps_allowances(ExternalAppsAllowances {}) -> ExternalApps;
    nn_external_apps_remove(ExternalAppsRemove { origin: String, scheme: String }) -> Done;

    // Adaptive Dark Mode.

    /// Which pages are darkened: `sites` are each host's own choice.
    nn_adaptive_dark_set(AdaptiveDarkSet {
        dark: bool,
        everywhere: bool,
        sites: BTreeMap<String, bool>,
    }) -> AdaptiveDarkApplied;

    // What an import from another browser writes.

    /// At most 1000 cookies, a site's all in one call (nn_cookies.h has their keys).
    nn_cookies_import(CookiesImport { cookies: Vec<Value> }) -> CookiesImported;
    /// At most 1000 of each (nn_autofill.h has their keys).
    nn_autofill_import(AutofillImport { addresses: Vec<Value>, cards: Vec<Value> }) -> AutofillImported;
    /// A store extension by its id, or a prepared copy by its path. Code stays off until its storage is in.
    nn_extensions_import(ExtensionsImport {
        id: Option<String>,
        source: ExtensionSource,
        source_id as "sourceId": String,
        source_profile_path as "sourceProfilePath": String,
        path: Option<String>,
        store: bool,
        enabled: bool,
        pinned: bool,
    }) -> ExtensionImported;
}

services! {
    /// The calls only the host glue makes (packages/chromium/macos, and desktop/ beside the engine's own).
    HOST_SERVICES;

    /// Names an open tab by the app's id for it, in what Chrome saves of it from now on.
    nn_tab_restore_tag(TabRestoreTag { tab: i32, key: String }) -> Done;
    /// The closed tab's back and forward list (NNCore's restoreTab: reads it), or null when Chrome has none.
    nn_tab_restore_take(TabRestoreTake { key: String }) -> ClosedTabState;
    /// Every strip as it is now and after each change, as the event "tabs.strip".
    nn_tabs_watch(TabsWatch {}) -> Done;
    /// Puts a window's tabs (chrome.tabs ids) in `group`: one of Chrome's tokens, "new", or "" for none.
    nn_tabs_group(TabsGroup {
        window: i32,
        tabs: Vec<i32>,
        group: String,
        title: Option<String>,
        color: Option<String>,
        collapsed: Option<bool>,
    }) -> TabsGrouped;
    /// What Chrome keeps since `since` (ms), or from all time.
    nn_browsing_data_clear(BrowsingDataClear {
        types: Vec<String>,
        since: Option<f64>,
    }) -> Done;
    /// Writes the passwords to `path`, once the person has authenticated.
    nn_passwords_export(PasswordsExport { path: String }) -> ExportEnded;
    nn_components_list(ComponentsList {}) -> Components;
    nn_search_engines_list(SearchEnginesList {}) -> SearchEngines;
}

// What the arguments hold.

sent! {
    /// A page and when it was visited, in ms.
    VisitedPage { url as "u": String, title as "t": String, visits as "v": Vec<f64> }
}

sent! {
    /// A page of another browser: how often it was visited, and last when, in ms.
    ImportedPage {
        url as "u": String,
        title as "t": String,
        visits as "n": i32,
        last_visit as "l": f64,
    }
}

sent! {
    /// An address as it's saved: a new one without an id.
    AddressToSave {
        id: Option<String>,
        name: Option<String>,
        organization: Option<String>,
        street: Option<String>,
        city: Option<String>,
        state: Option<String>,
        postal_code as "postalCode": Option<String>,
        country: Option<String>,
        phone: Option<String>,
        email: Option<String>,
    }
}

sent! {
    /// A card as it's saved: a new one without an id.
    CardToSave {
        id: Option<String>,
        name: Option<String>,
        exp_month as "expMonth": Option<u32>,
        exp_year as "expYear": Option<i32>,
    }
}

choice! {
    /// The sites an extension can read and change.
    SiteAccess { OnClick = "onClick", SpecificSites = "specificSites", AllSites = "allSites" }
}

choice! {
    /// Whose extension it was.
    #[derive(Default)]
    ExtensionSource { #[default] Chromium = "chromium", Firefox = "firefox" }
}

// What the answers hold.

answered! {
    /// The engine's counters for one period.
    TelemetryCounts {
        engine_rejected: f64,
        engine_process_gone: f64,
        engine_pip_skips: f64,
        history_queries: f64,
        history_query_us: f64,
        omnibox_ok: f64,
        omnibox_failed: f64,
        omnibox_blocked: f64,
        omnibox_throttled: f64,
    }
}

answered! {
    HistoryEntries { entries: Vec<HistoryPage> }
}

answered! {
    /// A page, Chrome's count of its visits, and when the newest were, oldest first.
    HistoryPage { url as "u": String, title as "t": String, count as "n": i32, visits as "v": Vec<f64> }
}

answered! {
    HistoryAdded { added: u32 }
}

answered! {
    Favicons { pages: BTreeMap<String, PageIcon>, icons: BTreeMap<String, IconImage> }
}

answered! {
    /// A page's icon as a base64 PNG, and where it came from.
    PageIcon { png: String, icon: String }
}

answered! {
    IconImage { png: String }
}

answered! {
    FaviconStored { stored: bool }
}

answered! {
    /// The permanent folders, as nn_bookmarks.cc describes a node.
    Bookmarks { bar: Value, other: Value }
}

answered! {
    /// How many edits applied, how many didn't after one couldn't, and the ids whose address isn't valid.
    BookmarksApplied { applied: u32, skipped: u32, invalid: Vec<String> }
}

answered! {
    /// Each as "downloads.changed" sends it.
    Downloads { downloads: Vec<Value> }
}

answered! {
    /// The ones there was no record of.
    DownloadsMissing { missing: Vec<String> }
}

answered! {
    /// A preference, and whether a policy or an extension fixes it.
    Pref {
        value: Value,
        managed: bool,
        extension_controlled as "extensionControlled": Option<bool>,
        extension_name as "extensionName": Option<String>,
    }
}

answered! {
    Suggestions { body: String }
}

answered! {
    /// Why there's none: "batterySaver" or "failed".
    SpareWarmed { warmed: bool, reason: Option<String> }
}

answered! {
    SpellingWords { words: Vec<String>, loaded: bool }
}

answered! {
    SpellingChanged { changed: bool }
}

answered! {
    /// It comes as the "cliAgents" event too.
    CliAgents { agents: Vec<CliAgent>, requests: Vec<CliAgentRequest>, loaded: bool }
}

answered! {
    /// An agent with access, and the profile folders it reaches: null for every one. Left out isn't null here.
    CliAgent {
        id: String,
        name: String,
        created: f64,
        #[serde(deserialize_with = "Option::deserialize")]
        profiles: Option<Vec<String>>,
    }
}

answered! {
    /// An agent waiting for the person's answer, since `at`.
    CliAgentRequest { agent: String, name: String, at: f64 }
}

answered! {
    Passwords { passwords: Vec<SavedLogin> }
}

answered! {
    /// A saved login, by site and username.
    #[derive(Eq, Hash)]
    SavedLogin { origin: String, username: String }
}

answered! {
    PasswordsUnlocked { unlocked: bool }
}

answered! {
    PasswordRevealed { password: Option<Secret> }
}

answered! {
    Origins { origins: Vec<String> }
}

answered! {
    SavedAddresses { addresses: Vec<SavedAddress> }
}

answered! {
    SavedAddress {
        id: String,
        name: Option<String>,
        organization: Option<String>,
        street: Option<String>,
        city: Option<String>,
        state: Option<String>,
        postal_code as "postalCode": Option<String>,
        country: Option<String>,
        phone: Option<String>,
        email: Option<String>,
    }
}

answered! {
    SavedCards { cards: Vec<SavedCard> }
}

answered! {
    /// A card without its number: its network as nn_autofill.h names it.
    SavedCard {
        id: String,
        name: Option<String>,
        network: String,
        last4: String,
        exp_month as "expMonth": Option<u32>,
        exp_year as "expYear": Option<i32>,
    }
}

answered! {
    Saved { id: String }
}

answered! {
    CardNumber { number: Option<Secret>, authenticated: Option<bool> }
}

answered! {
    Extensions { extensions: Vec<InstalledExtension> }
}

answered! {
    /// An extension as chrome://extensions describes it; state, location and siteAccess are developerPrivate's names.
    InstalledExtension {
        id: String,
        name: String,
        version: String,
        description: String,
        enabled: bool,
        blocked_by_policy as "blockedByPolicy": bool,
        state: String,
        icon: String,
        permissions: Vec<String>,
        site_access as "siteAccess": Option<String>,
        sites: Vec<String>,
        options_url as "optionsUrl": Option<String>,
        location: String,
        path: Option<String>,
        homepage_url as "homepageUrl": Option<String>,
        incognito: bool,
        incognito_allowed as "incognitoAllowed": bool,
        file_access as "fileAccess": bool,
        pinned: bool,
        may_modify as "mayModify": bool,
        errors: Vec<String>,
    }
}

answered! {
    ExtensionInstalled { id: String }
}

answered! {
    /// A site's settings by type (nn_site_settings.h lists them).
    SiteSettings { settings: BTreeMap<String, SiteSetting> }
}

answered! {
    /// "allow", "block", "ask" or "default", and whether the site has none of its own.
    SiteSetting { value: String, is_default as "isDefault": bool }
}

answered! {
    /// How many cookies went (null: it couldn't look), and whether the storage did.
    SiteDataCleared { cookies: Option<u32>, storage: bool }
}

answered! {
    /// Chrome's levels (steps of 1.2), by host.
    ZoomLevels { levels: BTreeMap<String, f64> }
}

answered! {
    ExternalApps { allowances: Vec<ExternalApp> }
}

answered! {
    /// A site, what its links start with, and the app that opens them now.
    ExternalApp { origin: String, scheme: String, app: Option<String>, icon: Option<String> }
}

answered! {
    /// How many pages are darkened, how many changed, and how many sites were given.
    AdaptiveDarkApplied { adapted: u32, changed: u32, sites: u32 }
}

answered! {
    CookiesImported { imported: u32, rejected: u32, replaced: u32 }
}

answered! {
    AutofillImported { addresses: u32, cards: u32, existing: u32, rejected: u32 }
}

answered! {
    ExtensionImported {
        id: String,
        installed: bool,
        storage_imported as "storageImported": u32,
        warnings: Vec<String>,
        update_mode as "updateMode": UpdateMode,
    }
}

choice! {
    /// Where an extension's updates come from.
    #[derive(Default)]
    UpdateMode { Store = "store", #[default] Local = "local" }
}

answered! {
    ClosedTabState { state: Option<String> }
}

answered! {
    /// The group the tabs are in now, or "" for none.
    TabsGrouped { group: String }
}

answered! {
    /// "succeeded", "cancelled", "writeFailed", "reauthFailed" or "inProgress".
    ExportEnded { status: String }
}

answered! {
    Components { components: Vec<Component> }
}

answered! {
    Component { id: String, name: String, version: String, state: String }
}

answered! {
    SearchEngines { engines: Vec<Value> }
}
