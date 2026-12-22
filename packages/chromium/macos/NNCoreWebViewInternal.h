// What NNCoreWindowController tells a WebView about its tab (NNCoreChromeWindow.mm).
#import "NNCoreInternal.h"
#import "NNCoreWebView.h"

NS_ASSUME_NONNULL_BEGIN

@interface NNCoreWebView ()
// Chrome opened `tab` from this view's page (a popup, target=_blank, ⌘-click…): the app adopts it by `adoptId`.
- (void)openedTab:(NNCoreTab *)tab adoptId:(NSString *)adoptId disposition:(NSString *)disposition;
// The tab left the window's tab strip. Unless the app closed or moved it, Chrome closed it (window.close()).
- (void)tabRemovedFromWindow:(NNCoreWindow *)window;
// Chrome made the tab its active one; `chromes` when the app didn't ask (an extension, a close picking it).
- (void)tabActivatedByChrome:(BOOL)chromes;
- (void)devToolsChanged:(nullable NSView *)devToolsView;
- (void)emit:(NSString *)name payload:(NSDictionary<NSString *, id> *)payload;
// The same eligibility check governs the early frame copy and the actual PiP request.
- (BOOL)wantsAutoPictureInPicture:(BOOL *_Nullable)document;
// The window or tab left full screen before automatic Picture in Picture could hand the video back.
- (void)cancelFullScreenReturn;
// Leaves video Picture in Picture in one frame (a frame id from the page script), else the main frame's.
- (void)exitPictureInPictureInFrame:(nullable NSString *)frameId;
// The Picture in Picture window's speed ("rate"), subtitles (a track's index, -1 for off) or Live ("live") choice, for
// the video in that frame (page_script.js › Picture in Picture).
- (void)pictureInPictureAction:(NSString *)action value:(double)value inFrame:(nullable NSString *)frameId;
// The window is about to close: its tabs on their way to another window (prepareTransfer) move to a hidden window
// first, where their new views take them, instead of closing with its Browser.
+ (void)keepTransfersOfWindow:(NSWindow *)window;
// Pre-stages a newly inserted foreground tab at alpha 0 in `referenceView`'s window so Chromium fires
// WebContents::WasShown() and sizes the renderer to the viewport before the Rust store round-trip finishes.
+ (void)stageTab:(NNCoreTab *)tab inReferenceView:(NNCoreWebView *)referenceView;
// Removes any temporary staging container for `tab`.
+ (void)unstageTab:(NNCoreTab *)tab;
@end

NS_ASSUME_NONNULL_END
