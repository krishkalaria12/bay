//! Discovery runs in the same isolated main-frame world as the reading observer.
use crate::app::Shell;
use gpui::Context;

impl Shell {
    pub(crate) fn discover_site(&self, tab_id: &str, cx: &mut Context<Self>) {
        let (Some(tab), Some(live)) = (self.nonprivate_tab(tab_id), self.live(tab_id)) else {
            return;
        };
        let profile = self.store.engine_profile(&tab.space_id);
        if !self.sites.can_discover(&profile, &tab.url, false) {
            return;
        }
        let stamp = live.document_stamp();
        let script = format!(
            "const desktopSiteSearch = true;\n{}",
            bay_core::input::discovery::SCRIPT
        );
        let (tx, rx) = futures::channel::oneshot::channel();
        self.evaluate_in(tab_id, &script, move |reply| {
            let _ = tx.send(reply);
        });
        let id = tab_id.to_owned();
        cx.spawn(async move |this, cx| {
            let Ok(Some(message)) = rx.await else { return };
            if message == "null" {
                return;
            }
            let _ = this.update(cx, |shell, cx| {
                if let Some(tab) = shell.nonprivate_tab(&id)
                    && shell
                        .live(&id)
                        .is_some_and(|live| live.document_stamp() == stamp)
                    && shell.store.engine_profile_ref(&tab.space_id) == profile
                    && shell.sites.discover(&profile, &tab.url, false, &message)
                {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
