// A tab's page view, whichever engine shows it: Chromium's NNCoreWebView or WebKit's WebKitPage (swift/WebKitPage.swift),
// with what the shell and the page's own parts (capture, media, prompts) ask of it. What only Chromium has (DevTools,
// password and autofill offers, extensions, discarding) does nothing on a WebKit page, as WebKitModule.swift has it.
#import <AppKit/AppKit.h>

NS_ASSUME_NONNULL_BEGIN

@protocol BayPage <NSObject>

@property (nonatomic, readonly, nullable) NSString *transferKey;
@property (nonatomic) BOOL visible;
@property (nonatomic) BOOL warm;
@property (nonatomic) BOOL autoPictureInPicture;
@property (nonatomic) BOOL peekLinks;
@property (nonatomic, readonly) BOOL discarded;
@property (nonatomic) BOOL frozen;
@property (nonatomic, readonly) int browserId;

- (void)loadURL:(NSString *)url userInitiated:(BOOL)userInitiated;
- (void)goBack;
- (void)goForward;
- (void)goToHistoryOffset:(NSInteger)offset NS_SWIFT_NAME(goToOffset(_:));
- (void)reload;
- (void)reloadIgnoringCache;
- (void)stopLoading;
- (void)focusPage NS_SWIFT_NAME(focusPage());
- (void)setMuted:(BOOL)muted;
- (void)setZoomFactor:(double)factor;
- (void)zoomStep:(NSInteger)direction;
- (void)find:(NSString *)text forward:(BOOL)forward findNext:(BOOL)findNext;
- (void)stopFinding:(BOOL)clearSelection;
- (void)print;
- (void)showDevTools;
- (void)showDevToolsPanel:(nullable NSString *)panel;
- (void)runPageCommand:(NSString *)name NS_SWIFT_NAME(runPageCommand(_:));
- (void)executeJavaScript:(NSString *)code;
- (void)evaluate:(NSString *)code completion:(void (^)(NSString *_Nullable json))completion;
- (void)capturePicture:(double)scale completion:(void (^)(NSDictionary<NSString *, id> *_Nullable picture))completion;
- (void)captureScreenshot:(void (^)(NSString *_Nullable png))completion;
- (void)captureImage:(NSDictionary<NSString *, id> *)options completion:(void (^)(NSDictionary<NSString *, id> *_Nullable image))completion;
- (void)navigationEntries:(void (^)(NSArray<NSDictionary<NSString *, id> *> *entries))completion;
- (void)downloadImage:(NSString *)url
            maxPixels:(NSInteger)maxPixels
           completion:(void (^)(NSDictionary<NSString *, id> *_Nullable result))completion;

- (void)mediaCommand:(NSString *)action seconds:(double)seconds;
- (void)requestPictureInPicture:(void (^)(BOOL ok))completion NS_SWIFT_NAME(requestPictureInPicture(_:));
- (void)exitPictureInPicture;
- (void)resolveDisplayMedia:(NSString *)requestId sourceId:(nullable NSString *)sourceId;
@property (nonatomic, readonly, nullable) NSString *mediaCaptureSourceId;

- (void)securityInfo:(void (^)(NSDictionary<NSString *, id> *info))completion;
- (void)clearSiteData:(void (^)(NSDictionary<NSString *, id> *result))completion;
- (void)openBlockedPopup:(NSString *)popupId always:(BOOL)always;
- (void)resolvePasswordPrompt:(NSString *)action username:(nullable NSString *)username password:(nullable NSString *)password;
- (void)resolveAutofillPrompt:(NSInteger)promptId action:(NSString *)action;
- (nullable NSString *)executeExtensionAction:(NSString *)extensionId;

- (void)resolveUnresponsive:(BOOL)terminate;
- (NSString *)discard:(BOOL)unload;
- (void)closeBrowser;

@end

NS_ASSUME_NONNULL_END
