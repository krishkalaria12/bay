#[path = "../src/sync/dispatch.rs"]
mod sync_dispatch;

#[path = "../src/live/connection.rs"]
mod live_connection;

mod integration {
    mod shared_folder_exports;
}

#[path = "../src/plugins/page_policy.rs"]
mod plugin_page_policy;
