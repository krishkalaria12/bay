#import <Foundation/Foundation.h>

NS_ASSUME_NONNULL_BEGIN

typedef void (^NNCoreResult)(NSDictionary<NSString *, id> *result);

// The app's profile services on NNCore, over //chrome/browser/bay's C exports (the same code CEF's
// framework exports; packages/cefPatches/ios/NNPasswords.mm, NNAutofill.mm, NNExtensions.mm, NNZoom.mm are the CEF
// app's side of them). Results are in the shapes packages/cefPatches/src expects; failures are {error}.
@interface NNCoreServices : NSObject

+ (void)call:(NSString *)name
       profile:(NSString *)profile
          args:(nullable NSDictionary<NSString *, id> *)args
    completion:(NNCoreResult)completion NS_SWIFT_NAME(call(_:profile:args:completion:));

+ (void)exportPasswords:(NSString *)profile path:(nullable NSString *)path completion:(NNCoreResult)completion
    NS_SWIFT_NAME(exportPasswords(profile:path:completion:));

// Extensions (nn_extensions_*, nn_search_engines_list).
@property(class, nonatomic, copy, nullable) void (^extensionsHandler)(NSString *name, NSDictionary<NSString *, id> *payload);
+ (void)listExtensions:(NSString *)profile completion:(NNCoreResult)completion NS_SWIFT_NAME(listExtensions(profile:completion:));
+ (NSDictionary<NSString *, id> *)inspectUnpacked:(NSString *)path;
+ (void)installExtension:(NSString *)path profile:(NSString *)profile completion:(NNCoreResult)completion
    NS_SWIFT_NAME(installExtension(path:profile:completion:));
+ (void)setExtension:(NSString *)extensionId enabled:(BOOL)enabled profile:(NSString *)profile completion:(NNCoreResult)completion
    NS_SWIFT_NAME(setExtension(_:enabled:profile:completion:));
+ (void)uninstallExtension:(NSString *)extensionId profile:(NSString *)profile completion:(NNCoreResult)completion
    NS_SWIFT_NAME(uninstallExtension(_:profile:completion:));
+ (void)reloadExtension:(NSString *)extensionId profile:(NSString *)profile completion:(NNCoreResult)completion
    NS_SWIFT_NAME(reloadExtension(_:profile:completion:));
+ (void)configureExtension:(NSString *)extensionId profile:(NSString *)profile options:(NSDictionary<NSString *, id> *)options
                completion:(NNCoreResult)completion NS_SWIFT_NAME(configureExtension(_:profile:options:completion:));
+ (void)searchEngineList:(NSString *)profile completion:(NNCoreResult)completion NS_SWIFT_NAME(searchEngineList(profile:completion:));

// Downloads (nn_downloads_*): the app's Download dictionaries; every change goes to the handler.
@property(class, nonatomic, copy, nullable) void (^downloadsHandler)(NSDictionary<NSString *, id> *download);
+ (void)watchDownloads:(NSString *)profile NS_SWIFT_NAME(watchDownloads(profile:));

// Site settings (nn_site_settings_*, nn_site_data_clear).
+ (void)siteSettings:(NSString *)profile origin:(NSString *)origin completion:(NNCoreResult)completion
    NS_SWIFT_NAME(siteSettings(profile:origin:completion:));
+ (void)clearSiteData:(NSString *)profile origin:(NSString *)origin completion:(NNCoreResult)completion
    NS_SWIFT_NAME(clearSiteData(profile:origin:completion:));

+ (void)components:(void (^)(NSArray *components))completion NS_SWIFT_NAME(components(_:));

// Browsing data (nn_browsing_data_clear and Chrome's remover).
+ (void)clearBrowsingData:(NSString *)profile types:(NSArray<NSString *> *)types since:(double)sinceMs completion:(void (^)(NSArray<NSString *> *failed))completion
    NS_SWIFT_NAME(clearBrowsingData(profile:types:since:completion:));

@end

// The built-in content blocker (Bay's own, crates/core/bay-adblock). A change that fails (error) changed nothing.
// Posted on the main thread when the blocker's engine or settings change (WebKit pages' rules follow).
extern NSNotificationName const NNCoreContentBlockerChangedNotification;

@interface NNCoreContentBlocker : NSObject
// WebKit pages' rules (WebKitContentRules.swift), on the main thread: whether the blocker is on and the hosts it's
// paused on (read at once, so a page reloaded after a pause gets it), and the key of the chosen lists' rules.
// {"enabled": bool, "paused": [host…]}
+ (NSDictionary<NSString *, id> *)webKitRulesState NS_SWIFT_NAME(webKitRulesState());
+ (void)webKitRulesKey:(void (^)(NSString *key))completion NS_SWIFT_NAME(webKitRulesKey(_:));
// One WKContentRuleList JSON array per chunk (seconds for the default lists, off the main thread); null if unreadable.
+ (void)webKitRules:(void (^)(NSArray<NSString *> *_Nullable chunks))completion NS_SWIFT_NAME(webKitRules(_:));
+ (void)state:(void (^)(NSDictionary<NSString *, id> *state))completion NS_SWIFT_NAME(state(_:));
+ (void)setEnabled:(BOOL)enabled completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(setEnabled(_:completion:));
+ (void)setList:(NSString *)listId enabled:(BOOL)enabled completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(setList(_:enabled:completion:));
// The person's own lists: added by URL (http or https; title may be empty), done once the engine has it (its id, or
// the error), removed by id; and My Filters, their own rules in adblock syntax.
+ (void)addListWithURL:(NSString *)url title:(NSString *)title completion:(void (^)(NSString *_Nullable listId, NSString *_Nullable error))completion
    NS_SWIFT_NAME(addList(url:title:completion:));
+ (void)removeList:(NSString *)listId completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(removeList(_:completion:));
+ (NSString *)userFilters NS_SWIFT_NAME(userFilters());
+ (void)setUserFilters:(NSString *)text completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(setUserFilters(_:completion:));
+ (void)isAllowedOnHost:(NSString *)host completion:(void (^)(BOOL allowed))completion NS_SWIFT_NAME(isAllowed(host:completion:));
+ (void)setAllowed:(BOOL)allowed onHost:(NSString *)host completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(setAllowed(_:host:completion:));
// Visit Anyway on a page the blocker stops: for this run of the app, or kept (remember). The site's requests are still
// filtered. Not allowed ends both, for the host and whatever covers it.
+ (void)setPageAllowed:(BOOL)allowed onHost:(NSString *)host remember:(BOOL)remember completion:(void (^)(NSString *_Nullable error))completion NS_SWIFT_NAME(setPageAllowed(_:host:remember:completion:));
@end

// Plugins (bay-plugins, crates/core/bay-plugins): the plugins folder, and the files a plugin's sandbox may read
// (PluginsModule.swift).
@interface NNCorePlugins : NSObject
// {"data": NSData, "mime": NSString}, or nil for a file the sandbox may not read.
+ (nullable NSDictionary<NSString *, id> *)file:(NSString *)path
                                       ofPlugin:(NSString *)pluginId
                                             in:(NSString *)root NS_SWIFT_NAME(file(path:id:root:));
+ (NSString *)contentSecurityPolicy;
@end

NS_ASSUME_NONNULL_END
