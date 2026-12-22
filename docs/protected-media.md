# Protected playback in Bay

On 13 December 2026, Bay’s maintainer confirmed that Netflix plays protected video inside Bay.
The report did not specify the Bay build, operating system, playback engine or resolution.
This confirmation covers Netflix only.

## How playback works on macOS

With automatic engine selection and streaming in WebKit enabled, Bay opens Netflix and
[other configured services](../crates/core/bay-state/src/store/engines.rs#L15) in the system
WebKit engine inside the tab. WebKit provides FairPlay. The routing list is not a list of
services verified to play.

For other sites, the [page script](../packages/chromium/macos/page_script.js#L983) detects
a rejected protected-media request followed by stalled playback. The
[runtime](../crates/app/bay-runtime/src/page_engines/mod.rs#L409) can switch the page to
WebKit, ask first, or leave it alone. Explicit Chromium choices take precedence. This
WebKit fallback does not apply to Windows or Linux.

## Reproduce on a release build

1. Record the Bay version and macOS version. In Settings → Advanced, select automatic mode,
   enable streaming in WebKit and remove any Netflix override.
2. Open Netflix in Bay, sign in and start a full episode or film. Check the tab’s engine.
3. Confirm that video and audio continue inside Bay after seeking and resuming. Record
   the outcome and any restriction. Keep account details out of public evidence.

[Automated routing tests](../crates/app/bay-runtime/tests/integration/page_engines.rs#L353)
cover engine selection and fallback. They do not sign into a subscription service.
