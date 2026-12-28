// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_DEVICE_CHOOSERS_H_
#define CHROME_BROWSER_BAY_DESKTOP_DEVICE_CHOOSERS_H_

#include "base/functional/callback.h"
#include "base/values.h"

namespace content {
class WebContents;
}

namespace bay {

// A page's device chooser (WebUSB, WebHID, Web Serial, Web Bluetooth
// requestDevice) in Bay's windows goes to the app (JS DeviceChooser), as macOS
// nn_device_chooser: Chrome's bubble anchors to a toolbar these windows don't
// have. Chrome's ChooserController keeps finding devices; the app shows them
// and answers.
class DeviceChoosers {
 public:
  // BayChromeUI.onDeviceChooser, to the window showing the tab: false when no
  // window does, and an open chooser is then cancelled.
  using Sink = base::RepeatingCallback<
      bool(content::WebContents*, const char* event, base::DictValue state)>;

  // Installs Chrome's hook (chromium-chrome-dialogs-webui.patch). Later calls
  // replace the sink.
  static void Start(Sink sink);
};

}  // namespace bay

#endif  // CHROME_BROWSER_BAY_DESKTOP_DEVICE_CHOOSERS_H_
