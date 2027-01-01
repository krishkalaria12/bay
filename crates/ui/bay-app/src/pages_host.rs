//! Browser-window actions and contributed pages for bay-pages.
use crate::{app::Shell, host::ShellHost};
use bay_core::tidy_downloads::TidyName;
use bay_parts::page::{Host, PagesHost};
use bay_runtime::{bookmark_dialog::DialogRequest, window_requests::WindowRequest};
use bay_state::model::Download;
use gpui::{AnyView, App, AppContext, Entity, Window};
use std::rc::Rc;

pub fn host(shell: &Entity<Shell>) -> Host {
    Rc::new(ShellHost(shell.clone()))
}

impl PagesHost for ShellHost {
    fn weak(&self) -> Box<dyn FnOnce() -> Option<Host>> {
        let weak = self.0.downgrade();
        Box::new(move || weak.upgrade().as_ref().map(host))
    }

    fn extra_page(
        &self,
        page: &str,
        window_id: &str,
        tab_id: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyView> {
        let host = crate::library_host::host(&self.0);
        Some(match page {
            "library" | "downloads" => cx
                .new(|cx| crate::library::LibraryPage::new(host, window_id, tab_id, window, cx))
                .into(),
            "easel" => cx
                .new(|cx| crate::easel::EaselPage::new(host, window_id, tab_id, window, cx))
                .into(),
            #[cfg(debug_assertions)]
            "design" => cx
                .new(|cx| {
                    bay_widgets::ui::gallery::Gallery::new(
                        crate::prompts::view::samples,
                        window,
                        cx,
                    )
                })
                .into(),
            _ => return None,
        })
    }
    fn copy_folder_to_space(&self, window: &str, space: &str, folder: &str, cx: &mut App) {
        crate::sidebar::space_copy::open(&self.0, window, space, Some(folder), cx);
    }
    fn show_bookmark_dialog(&self, request: DialogRequest, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            shell.bookmark_dialog = Some(request);
            cx.notify();
        })
    }
    fn close_bookmark_dialog(&self, request: &DialogRequest, cx: &mut App) {
        self.0.update(cx, |shell, cx| {
            if shell.bookmark_dialog.as_ref() == Some(request) {
                shell.bookmark_dialog = None;
                cx.notify();
            }
        })
    }
    fn clear_reading(&self, space: &str, cx: &App) {
        self.0.read(cx).reading.clear_space(Some(space.to_owned()));
    }
    fn take_clear_request(&self, window_id: &str, cx: &mut App) -> bool {
        self.0.update(cx, |shell, _| {
            shell
                .requests
                .take(window_id, |r| matches!(r, WindowRequest::ClearBrowsingData))
                .is_some()
        })
    }
    fn open_when_done(&self, id: &str, cx: &App) -> bool {
        self.0.read(cx).engine.open_when_done.contains(id)
    }
    fn toggle_open_when_done(&self, id: &str, cx: &mut App) {
        self.0.update(cx, |shell, _| {
            if !shell.engine.open_when_done.remove(id) {
                shell.engine.open_when_done.insert(id.to_owned());
            }
        })
    }
    fn rename_by_hand(
        &self,
        download: &Download,
        suggestion: &TidyName,
        window_id: &str,
        cx: &mut App,
    ) {
        crate::tidy::downloads::rename_by_hand(&self.0, download, suggestion, window_id, cx);
    }
    fn drag_out(&self, window_id: &str, path: &str) {
        crate::desktop::files::drag_out(window_id, path, None);
    }
}
