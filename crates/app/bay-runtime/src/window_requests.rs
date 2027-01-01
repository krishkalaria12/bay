//! What menus, shortcuts and commands ask of a browser window, kept until its view acts on it.

use std::mem::discriminant;

/// One thing asked of a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRequest {
    /// Show the All Spaces overview.
    Overview,
    /// Rename the row with this key.
    Rename(String),
    /// ⌘.: give the sidebar the keyboard, or the region next to the current one (`true`: the one before).
    FocusSidebar(Option<bool>),
    /// Widen the open command bar to search tabs.
    ExpandTabSearch,
    /// ⌃⇥: show the tab switcher, or step it.
    SwitchTabs { backward: bool },
    /// ⇧⌘⌫: show Clear Browsing Data in the window's History.
    ClearBrowsingData,
}

/// Every window's pending requests, at most one of each kind for a window.
#[derive(Debug, Default)]
pub struct WindowRequests(Vec<(String, WindowRequest)>);

impl WindowRequests {
    /// Asks `window`, in place of a pending request of the same kind.
    pub fn ask(&mut self, window: &str, request: WindowRequest) {
        self.0
            .retain(|(w, r)| w != window || discriminant(r) != discriminant(&request));
        self.0.push((window.to_owned(), request));
    }

    /// Takes the request of `window`'s that is `wanted`.
    pub fn take(
        &mut self,
        window: &str,
        wanted: impl Fn(&WindowRequest) -> bool,
    ) -> Option<WindowRequest> {
        let at = self.0.iter().position(|(w, r)| w == window && wanted(r))?;
        Some(self.0.remove(at).1)
    }

    /// Drops the requests of windows that aren't `open` any more.
    pub fn retain(&mut self, open: impl Fn(&str) -> bool) {
        self.0.retain(|(w, _)| open(w));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename(r: &WindowRequest) -> bool {
        matches!(r, WindowRequest::Rename(_))
    }

    fn switch(r: &WindowRequest) -> bool {
        matches!(r, WindowRequest::SwitchTabs { .. })
    }

    #[test]
    fn a_request_is_taken_once() {
        let mut requests = WindowRequests::default();
        requests.ask("w1", WindowRequest::Overview);
        let overview = |r: &WindowRequest| *r == WindowRequest::Overview;
        assert_eq!(requests.take("w1", overview), Some(WindowRequest::Overview));
        assert_eq!(requests.take("w1", overview), None);
    }

    #[test]
    fn a_newer_request_replaces_one_of_its_kind() {
        let mut requests = WindowRequests::default();
        requests.ask("w1", WindowRequest::Rename("t:1".into()));
        requests.ask("w1", WindowRequest::SwitchTabs { backward: false });
        requests.ask("w1", WindowRequest::Rename("t:2".into()));
        assert_eq!(
            requests.take("w1", rename),
            Some(WindowRequest::Rename("t:2".into()))
        );
        assert_eq!(requests.take("w1", rename), None);
        assert_eq!(
            requests.take("w1", switch),
            Some(WindowRequest::SwitchTabs { backward: false })
        );
    }

    #[test]
    fn a_window_takes_only_its_own() {
        let mut requests = WindowRequests::default();
        requests.ask("w1", WindowRequest::Rename("t:1".into()));
        requests.ask("w2", WindowRequest::Rename("t:2".into()));
        assert_eq!(requests.take("w3", rename), None);
        assert_eq!(
            requests.take("w2", rename),
            Some(WindowRequest::Rename("t:2".into()))
        );
        assert_eq!(
            requests.take("w1", rename),
            Some(WindowRequest::Rename("t:1".into()))
        );
    }

    #[test]
    fn a_closed_windows_requests_go_with_it() {
        let mut requests = WindowRequests::default();
        requests.ask("w1", WindowRequest::Rename("t:1".into()));
        requests.ask("w1", WindowRequest::ClearBrowsingData);
        requests.ask("w2", WindowRequest::Rename("t:2".into()));
        requests.retain(|w| w != "w1");
        assert_eq!(requests.take("w1", |_| true), None);
        assert_eq!(
            requests.take("w2", rename),
            Some(WindowRequest::Rename("t:2".into()))
        );
    }
}
