//! The static library a GPUI build of the Windows or Linux browser links in place of `bay-desktop`
//! (`chrome/browser/bay/gpui/app:rust_app`, built by `scripts/engine.py --runtime gpui`). A binary can carry only one
//! Rust std, so this archive holds both bay-desktop's C functions, which the browser's native services call, and the
//! GPUI app with its host entry. bay-desktop itself stays free of GPUI.

// Linking a crate is enough: a static library keeps every upstream `#[no_mangle]` function.
use bay_app as _;
use bay_desktop as _;
