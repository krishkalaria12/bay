//! Plugin contributions to the browser window. The app runs plugins and owns their state.
pub mod native;
pub mod panel;
pub mod toolbar;

use bay_plugins::manifest::Manifest;
use gpui::App;
use serde_json::Value;

/// Access the current plugin model when rendering or invoking a contribution.
pub trait PluginViews {
    fn active(&self) -> Vec<Manifest>;
    fn toolbar_state(&self, key: &str) -> Option<Value>;
    fn view_items(&self, key: &str) -> Option<Vec<Value>>;
    fn select_item(&self, plugin: &str, view: &str, item: &str, cx: &mut App);
    fn run_toolbar_command(&self, window: &str, plugin: &str, command: &str, cx: &mut App);
}
