//! The CLI and native plugin host never receive direct access to the desktop store.
use crate::app::Shell;
use bay_runtime::plugin_browser::{self, Mutation};
use gpui::Context;
use serde_json::{Value, json};

impl Shell {
    pub(super) fn plugin_browser_scope(&self) -> Result<(String, String), String> {
        plugin_browser::scope(&self.store)
    }

    pub(super) fn plugin_browser_snapshot(&self) -> Result<Value, String> {
        plugin_browser::snapshot(&self.store)
    }

    pub(super) fn plugin_browser_mutate(
        &mut self,
        args: Value,
        cx: &mut Context<Self>,
    ) -> Result<Value, String> {
        let id = match plugin_browser::mutate(&mut self.store, args)? {
            Mutation::Applied(id) => id,
            Mutation::Close(id) => {
                self.close_tab(&id, cx);
                id
            }
        };
        self.changed(cx);
        Ok(json!({"id":id}))
    }
}
