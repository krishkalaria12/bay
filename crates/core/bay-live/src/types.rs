//! What live folders hold (activity/types.ts), as live.json keeps it: the folders, their items, the accounts.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// A number of milliseconds as JavaScript wrote it (an integer, or a float from an older write).
pub(crate) fn ms<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(Value::deserialize(d)?.as_f64().unwrap_or(0.) as i64)
}

fn ms_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    Ok(Value::deserialize(d)?.as_f64().map(|v| v as i64))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderKind {
    PullRequests,
    Documents,
    Feed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Filters {
    pub authored: bool,
    #[serde(rename = "reviewRequests")]
    pub review_requests: bool,
}

impl Filters {
    pub const ALL: Filters = Filters {
        authored: true,
        review_requests: true,
    };

    /// Whether the folder lists a section's pull requests.
    pub fn shows(self, section: Option<Section>) -> bool {
        match section {
            None => true,
            Some(Section::Authored) => self.authored,
            Some(Section::Review | Section::Team) => self.review_requests,
        }
    }
}

/// A live folder (LiveFolder). What the app doesn't know of it is kept as it was.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveFolder {
    pub id: String,
    pub space_id: String,
    pub kind: FolderKind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default = "all_filters")]
    pub filters: Filters,
    #[serde(default, deserialize_with = "ms")]
    pub created_at: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn all_filters() -> Filters {
    Filters::ALL
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Section {
    Authored,
    Review,
    Team,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckState {
    Success,
    Failure,
    Pending,
    Queued,
    Neutral,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PullRequestCheck {
    pub name: String,
    pub state: CheckState,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Review {
    Approved,
    ChangesRequested,
    Required,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mergeable {
    Mergeable,
    Conflicting,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    pub id: String,
    pub position: usize,
    pub size: usize,
}

/// A pull or merge request's details (PullRequestInfo).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullRequestInfo {
    pub number: u64,
    pub repo: String,
    pub author: String,
    #[serde(default)]
    pub author_avatar: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub head_ref: String,
    #[serde(default)]
    pub base_ref: String,
    #[serde(default)]
    pub review: Option<Review>,
    pub mergeable: Mergeable,
    #[serde(default)]
    pub checks: Vec<PullRequestCheck>,
    #[serde(default)]
    pub comments: u64,
    #[serde(default)]
    pub unresolved_threads: u64,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub changed_files: u64,
    /// Who approved it, where the source says (GitLab).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub kind: String,
    #[serde(default)]
    pub edited_by: Option<String>,
    #[serde(default)]
    pub place: Option<String>,
}

/// One row of a folder: a pull request or a document (LiveItem).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveItem {
    pub id: String,
    pub source: String,
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "ms")]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<PullRequestInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<DocumentInfo>,
}

impl LiveItem {
    /// Its section, the person's own when it has none.
    pub fn section_or_authored(&self) -> Section {
        self.section.unwrap_or(Section::Authored)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompletionState {
    Merged,
    Closed,
    Reviewed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompletedItem {
    pub item: LiveItem,
    pub state: CompletionState,
    #[serde(deserialize_with = "ms")]
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveErrorKind {
    SignedOut,
    Sso,
    RateLimited,
    Network,
    NotConfigured,
    Other,
}

/// A failure a source or a connection reports (LiveError): its kind says what the person can do about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveError {
    pub kind: LiveErrorKind,
    pub message: String,
}

impl LiveError {
    pub fn new(kind: LiveErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn other(message: impl Into<String>) -> Self {
        Self::new(LiveErrorKind::Other, message)
    }
}

impl std::fmt::Display for LiveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FolderState {
    Initializing,
    Idle,
    Updating,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusError {
    pub kind: LiveErrorKind,
    pub message: String,
    pub source: String,
}

/// How a folder's refresh is going (FolderStatus). Never saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderStatus {
    pub state: FolderState,
    #[serde(default, deserialize_with = "ms_opt")]
    pub last_fetch: Option<i64>,
    #[serde(default)]
    pub error: Option<StatusError>,
}

impl Default for FolderStatus {
    fn default() -> Self {
        Self {
            state: FolderState::Idle,
            last_fetch: None,
            error: None,
        }
    }
}

/// A connected account (LiveAccount).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAccount {
    pub login: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default, deserialize_with = "ms")]
    pub connected_at: i64,
}

/// What the connections keep beside their secrets (LiveConfig).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LiveConfig {
    pub github_client_id: String,
    pub bitbucket_user: String,
    /// The GitLab site the token is for: gitlab.com, or a self-managed one.
    pub gitlab_site: String,
    pub confluence_site: String,
    pub confluence_email: String,
    pub google_client_id: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
