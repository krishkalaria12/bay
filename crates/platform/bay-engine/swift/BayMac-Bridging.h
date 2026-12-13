// What the Swift library sees of the host glue.
#import "../include/bay_page.h"
#import "NNChromeWindow.h"
#import "NNCoreEngineBridge.h"
#import "NNCoreHost.h"
#import "NNCoreTabStrip.h"
#import "NNCoreServices.h"
#import "NNNativeMessaging.h"
#import "../../../../packages/desktop/macos/NNTryCatch.h"
#import "../../../../packages/desktop/macos/NNIsolation.h"
// The store's id of a browser window, nil for any other (shell.mm).
#import <AppKit/AppKit.h>
#ifdef __cplusplus
extern "C" {
#endif
NSString *_Nullable BayShellWindowId(NSWindow *_Nonnull window);
NSView *_Nullable BayShellWindowRoot(NSWindow *_Nonnull window);
#ifdef __cplusplus
}
#endif
