//! Plugins, one copy for every desktop: a folder with a `manifest.json` and a script, which Bay runs in a sandboxed
//! web page of its own, out of process (WebKit's on the Mac, a `chrome-untrusted://` frame on Windows and Linux).
//!
//! This crate is what the hosts share: the manifest's format ([`manifest`]), adding, listing and removing plugins in
//! the host's plugins folder, the files a sandbox may read ([`files::read`]), the runtime it loads first
//! ([`files::RUNTIME`]) and its content security policy ([`files::CSP`]). What a plugin may do once it runs is the
//! app's to check (bay-app plugins).
//!
//! A mod is a plugin folder without a script: only a manifest, whose [`styles`] pick how Bay draws its own controls.

pub mod capabilities;
mod capabilities_generated;
pub mod disk;
pub mod ffi;
pub mod files;
pub mod grants;
pub mod manifest;
pub mod network;
pub mod protocol;
pub mod release;
pub mod styles;
mod styles_generated;
pub mod view;

/// Takes a lock, also after a thread panicked while holding it. Only for state that is whole after every statement.
pub fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
