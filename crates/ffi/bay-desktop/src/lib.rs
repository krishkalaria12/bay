//! The static library Bay's desktop hosts link: the macOS app (`BayNNCore.podspec`) and the Windows and Linux engine
//! (`desktop/BUILD.gn`). It carries every shared crate's C functions; each crate keeps its own header, which the hosts
//! include directly (`crates/core/bay-adblock/include/bay_adblock.h`, `crates/core/bay-lists/include/bay_lists.h`,
//! `crates/core/bay-import/include/bay_import.h`,
//! `crates/core/bay-plugins/include/bay_plugins.h`).

/// The content blocker (`bay_blocker_*`, `bay_tracking_*`, `bay_content_blocking_rules`).
pub use bay_adblock::ffi::*;

/// The content blocker's filter lists, settings and cached engine (`bay_lists_*`).
pub use bay_lists::ffi::*;

/// The browser import readers (`bay_import_*`).
pub use bay_import::ffi::*;

/// Plugins: the manifest, the plugins folder and the files a plugin's sandbox reads (`bay_plugins_*`).
pub use bay_plugins::ffi::*;
