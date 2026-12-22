//! App actions used by internal pages and the panels that accompany them.
use std::rc::Rc;

use bay_core::tidy_downloads::TidyName;
use bay_host::AppHost;
use bay_runtime::bookmark_dialog::DialogRequest;
use bay_state::model::Download;
use gpui::{AnyView, App, Window};

pub type Host = Rc<dyn PagesHost>;

pub trait PagesHost: AppHost {
    /// A native menu must not keep the app alive after its owner goes away.
    fn weak(&self) -> Box<dyn FnOnce() -> Option<Host>>;
    /// Pages contributed by other features, cached by the same tab registry.
    fn extra_page(
        &self,
        page: &str,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView>;
    fn show_bookmark_dialog(&self, request: DialogRequest, cx: &mut App);
    fn close_bookmark_dialog(&self, request: &DialogRequest, cx: &mut App);
    fn clear_reading(&self, space: &str, cx: &App);
    fn take_clear_request(&self, window_id: &str, cx: &mut App) -> bool;
    fn download_command(&self, command: &str, id: &str, cx: &mut App);
    fn open_when_done(&self, id: &str, cx: &App) -> bool;
    fn toggle_open_when_done(&self, id: &str, cx: &mut App);
    fn rename_by_hand(
        &self,
        download: &Download,
        suggestion: &TidyName,
        window_id: &str,
        cx: &mut App,
    );
    fn drag_out(&self, window_id: &str, path: &str);
}
