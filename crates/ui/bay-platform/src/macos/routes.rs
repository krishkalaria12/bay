//! A Chrome-hosted window's input goes to GPUI first, which hands what it leaves to the window (and so to the page).

use std::ffi::c_void;
use std::ptr::NonNull;

use bay_engine::macos::HostedRoutes;
use gpui_platform::macos_hosted_window;

pub struct GpuiRoutes;

impl HostedRoutes for GpuiRoutes {
    fn send_event(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut(),
    ) {
        // SAFETY: the bridge passes the routed NSWindow and its event, on the main thread.
        unsafe { macos_hosted_window::send_event(window, event, call_super) }
    }

    fn key_down(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut(),
    ) {
        // SAFETY: as send_event.
        unsafe { macos_hosted_window::key_down(window, event, call_super) }
    }

    fn make_first_responder(
        &self,
        window: NonNull<c_void>,
        responder: Option<NonNull<c_void>>,
        call_super: &mut dyn FnMut() -> bool,
    ) -> bool {
        // SAFETY: as send_event.
        unsafe { macos_hosted_window::make_first_responder(window, responder, call_super) }
    }

    fn perform_key_equivalent(
        &self,
        window: NonNull<c_void>,
        event: NonNull<c_void>,
        call_super: &mut dyn FnMut() -> bool,
    ) -> bool {
        // SAFETY: as send_event.
        unsafe { macos_hosted_window::perform_key_equivalent(window, event, call_super) }
    }

    fn tab_out(&self, window: NonNull<c_void>, backwards: bool) -> bool {
        // SAFETY: as send_event.
        unsafe { macos_hosted_window::tab_out(window, backwards) }
    }
}
