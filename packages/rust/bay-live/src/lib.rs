//! Live folders (apps/browser/src/activity): folders in the sidebar that fill themselves from GitHub, GitLab,
//! Bitbucket, Notion, Confluence and Google Drive. This crate holds what doesn't need the app: what each service's
//! answers mean, the accounts' connections, a refresh's merge and schedule, live.json, and the block's rows. Requests
//! go through the app's `net::Http`, so the tests answer them with the React app's fixtures.

pub mod connect;
pub mod documents;
pub mod github;
pub mod gitlab;
pub mod motion;
pub mod net;
pub mod preview;
pub mod refresh;
pub mod rows;
pub mod sources;
pub mod store;
pub mod types;

pub use store::LiveState;
pub use types::*;
