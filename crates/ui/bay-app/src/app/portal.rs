//! Passive OS status is a local service call. Never block the UI on D-Bus or COM
//! or promote an answer to a different document.
use super::Shell;
use bay_runtime::pages::NetworkSignIn;
use gpui::Context;

impl Shell {
    pub(super) fn check_network_sign_in(&self, id: &str, url: &str, cx: &mut Context<Self>) {
        let Some(live) = self.live(id) else { return };
        let stamp = live.document_stamp();
        let (id, url) = (id.to_owned(), url.to_owned());
        let result = cx
            .background_executor()
            .spawn(async { crate::platform::portal::captive() });
        cx.spawn(async move |this, cx| {
            let captive = result.await;
            let _ = this.update(cx, |shell, cx| {
                if shell.live(&id).is_some_and(|l| l.document_stamp() == stamp)
                    && shell.store.tabs.get(&id).is_some_and(|tab| tab.url == url)
                    && shell.page_facts_mut(&id).network_status(captive)
                {
                    shell.redraw_pane(&id, cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_network_sign_in(&self, id: &str) {
        if self.page_facts(id).network_sign_in == NetworkSignIn::Required {
            self.tab_metric(id, "network_sign_in");
            crate::platform::portal::open_settings();
        }
    }
}
