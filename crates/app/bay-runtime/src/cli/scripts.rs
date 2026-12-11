//! The userscripts the bay command installs (components/cli/automationService.ts): one extension in the data folder
//! (script_folder), loaded into every space's engine profile while the terminal control is on, and what came of it told
//! back to the command in status.json. A pass runs alone; a folder that changed under it starts it over.

use std::collections::HashMap;
use std::future::Future;

use bay_state::Browser;
use bay_state::store::is_incognito_space;
use indexmap::IndexMap;
use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

/// How long a folder that is still being published waits before it's read again (SCRIPTS_RETRY_MS).
pub const RETRY_MS: u64 = 100;

const BLOCKED: &str =
    "Bay Scripts can only hold content scripts, and the engine blocked this copy.";

/// What the folder holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FolderState {
    /// Nothing was ever published.
    #[default]
    Empty,
    /// The bay command is publishing.
    Busy,
    /// Half published: read again in a moment.
    Pending,
    /// Every script was uninstalled.
    Absent,
    /// Refused, and why.
    Invalid(String),
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folder {
    pub state: FolderState,
    pub generation: Option<u64>,
    /// The extension's path, links resolved.
    pub path: Option<String>,
    /// Changes with every publication.
    pub token: String,
}

/// The engine profiles the scripts go to, with the names of the spaces in each.
pub type Targets = IndexMap<String, Vec<String>>;

/// Every space's profile and name, private windows aside: two spaces of one name are told apart (scriptsTargets).
pub fn targets(b: &Browser) -> Targets {
    let mut targets = Targets::new();
    let mut taken: HashMap<String, usize> = HashMap::new();
    for id in b.space_order.iter().filter(|id| !is_incognito_space(id)) {
        let Some(space) = b.spaces.get(id) else {
            continue;
        };
        let base = match space.name.trim() {
            "" => id.as_str(),
            name => name,
        };
        let seen = taken.entry(base.to_owned()).or_insert(0);
        *seen += 1;
        let name = if *seen == 1 {
            base.to_owned()
        } else {
            format!("{base} ({seen})")
        };
        targets.entry(b.engine_profile(id)).or_default().push(name);
    }
    targets
}

/// An extension as the engine lists it: what a pass asks of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Loaded {
    pub id: String,
    pub path: String,
    pub enabled: bool,
    pub blocked: bool,
    pub state: String,
    pub error: Option<String>,
}

impl Loaded {
    /// The engine's list; Err with what it said otherwise.
    pub fn parse_list(answer: &Value) -> Result<Vec<Self>, String> {
        let text = |x: &Value, key: &str| {
            x.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let flag = |x: &Value, key: &str| x.get(key).and_then(Value::as_bool) == Some(true);
        let list = answer
            .get("extensions")
            .and_then(Value::as_array)
            .ok_or_else(|| error_of(answer))?;
        Ok(list
            .iter()
            .map(|x| Self {
                id: text(x, "id"),
                path: text(x, "path"),
                enabled: flag(x, "enabled"),
                blocked: flag(x, "blockedByPolicy"),
                state: text(x, "state"),
                error: x
                    .pointer("/errors/0")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect())
    }

    fn from(&self, path: &str) -> bool {
        !self.path.is_empty() && without_private(&self.path) == without_private(path)
    }
}

/// What an engine answer that isn't one says.
pub fn error_of(answer: &Value) -> String {
    answer
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("The engine didn't answer.")
        .to_owned()
}

/// /private/tmp is /tmp, and the engine may say either.
fn without_private(path: &str) -> &str {
    let linked = ["/private/tmp/", "/private/var/", "/private/etc/"];
    if linked.iter().any(|l| path.starts_with(l)) {
        &path["/private".len()..]
    } else {
        path
    }
}

/// What a pass asks of the engine and the folder.
pub trait Host {
    /// Whether the terminal control is on.
    fn enabled(&self) -> bool;
    fn targets(&self) -> Targets;
    fn read(&self) -> impl Future<Output = Folder>;
    fn list(&self, profile: &str) -> impl Future<Output = Result<Vec<Loaded>, String>>;
    /// Loads the unpacked extension at `path`, again if it's loaded; its id.
    fn install(&self, path: &str, profile: &str) -> impl Future<Output = Result<String, String>>;
    fn reload(&self, id: &str, profile: &str) -> impl Future<Output = Result<(), String>>;
    fn uninstall(&self, id: &str, profile: &str) -> impl Future<Output = Result<(), String>>;
    fn write_status(&self, json: String) -> impl Future<Output = ()>;
}

/// What came of the scripts in one profile (ScriptsOutcome).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Ok,
    /// The person turned the extension off in Extensions: its source is kept current, and it stays off.
    Disabled,
    Removed,
    Error(String),
}

impl Serialize for Outcome {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            Self::Ok => map.serialize_entry("ok", &true)?,
            Self::Disabled => map.serialize_entry("disabled", &true)?,
            Self::Removed => map.serialize_entry("removed", &true)?,
            Self::Error(error) => map.serialize_entry("error", error)?,
        }
        map.end()
    }
}

/// status.json, as the bay command waits for it.
#[derive(Serialize)]
struct Status {
    version: u32,
    generation: u64,
    profiles: IndexMap<String, Outcome>,
}

struct Applied {
    generation: u64,
    present: bool,
    outcome: Outcome,
}

/// How a pass ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Done,
    /// The bay command is publishing: another pass, RETRY_MS later.
    Retry,
}

/// What each profile was told last, and for which generation.
#[derive(Default)]
pub struct Scripts {
    applied: HashMap<String, Applied>,
    last_status: Option<String>,
}

impl Scripts {
    /// Brings every profile to what the folder holds now, and tells the bay command (reconcile).
    pub async fn pass(&mut self, host: &impl Host) -> Next {
        while host.enabled() {
            let folder = host.read().await;
            match folder.state {
                _ if !host.enabled() => break,
                FolderState::Busy | FolderState::Pending => return Next::Retry,
                FolderState::Empty => break,
                _ => {}
            }
            let targets = host.targets();
            let Some(outcomes) = self.apply(host, &folder, &targets).await else {
                continue;
            };
            if host.enabled() {
                self.report(host, &folder, &targets, outcomes).await;
            }
            break;
        }
        Next::Done
    }

    /// The folder in each profile; None when it changed meanwhile, and what was done is stale.
    async fn apply(
        &mut self,
        host: &impl Host,
        folder: &Folder,
        targets: &Targets,
    ) -> Option<HashMap<String, Outcome>> {
        let generation = folder.generation.unwrap_or(0);
        let present = folder.state == FolderState::Ready;
        let path = folder.path.as_deref();
        let mut outcomes = HashMap::new();
        for profile in targets.keys() {
            let cached = match (&folder.state, self.applied.get(profile)) {
                (FolderState::Invalid(_), _) => None,
                (_, Some(done)) if done.generation == generation && done.present == present => {
                    Some(done.outcome.clone())
                }
                _ => None,
            };
            let known = cached.is_some();
            let outcome = match (cached, &folder.state, path) {
                (Some(outcome), _, _) => outcome,
                (_, FolderState::Invalid(refused), Some(path)) => {
                    match unload(host, profile, path).await {
                        Err(error) => Outcome::Error(format!(
                            "{refused} (and the loaded copy couldn't be removed: {error})"
                        )),
                        Ok(()) => Outcome::Error(refused.clone()),
                    }
                }
                (_, FolderState::Invalid(refused), None) => Outcome::Error(refused.clone()),
                (_, FolderState::Ready, Some(path)) => load(host, profile, path)
                    .await
                    .unwrap_or_else(Outcome::Error),
                (_, _, Some(path)) => match unload(host, profile, path).await {
                    Ok(()) => Outcome::Removed,
                    Err(error) => Outcome::Error(error),
                },
                (_, _, None) => Outcome::Removed,
            };
            if host.read().await.token != folder.token {
                self.applied.remove(profile);
                return None;
            }
            outcomes.insert(profile.clone(), outcome.clone());
            if !known {
                self.applied.insert(
                    profile.clone(),
                    Applied {
                        generation,
                        present,
                        outcome,
                    },
                );
            }
            if !host.enabled() {
                break;
            }
        }
        Some(outcomes)
    }

    async fn report(
        &mut self,
        host: &impl Host,
        folder: &Folder,
        targets: &Targets,
        outcomes: HashMap<String, Outcome>,
    ) {
        let profiles = targets
            .iter()
            .filter_map(|(profile, names)| Some((outcomes.get(profile)?, names)))
            .flat_map(|(outcome, names)| names.iter().map(|n| (n.clone(), outcome.clone())))
            .collect();
        let status = Status {
            version: 1,
            generation: folder.generation.unwrap_or(0),
            profiles,
        };
        let Ok(json) = serde_json::to_string_pretty(&status) else {
            return;
        };
        if self.last_status.as_ref() != Some(&json) {
            host.write_status(json.clone()).await;
            self.last_status = Some(json);
        }
    }
}

async fn load(host: &impl Host, profile: &str, path: &str) -> Result<Outcome, String> {
    let list = host.list(profile).await?;
    if let Some(off) = list
        .iter()
        .find(|x| x.from(path))
        .filter(|x| !x.enabled && !x.blocked)
    {
        host.reload(&off.id, profile).await?;
        return Ok(Outcome::Disabled);
    }
    let id = host.install(path, profile).await?;
    let list = host.list(profile).await?;
    let loaded = list
        .into_iter()
        .find(|x| x.id == id)
        .ok_or("The extension didn't load.")?;
    if loaded.enabled {
        return Ok(Outcome::Ok);
    }
    if loaded.blocked {
        return Err(loaded.error.unwrap_or_else(|| BLOCKED.to_owned()));
    }
    if loaded.state == "DISABLED" {
        return Ok(Outcome::Disabled);
    }
    Err(format!("The extension is {}.", loaded.state.to_lowercase()))
}

async fn unload(host: &impl Host, profile: &str, path: &str) -> Result<(), String> {
    for extension in host.list(profile).await? {
        if extension.from(path) {
            host.uninstall(&extension.id, profile).await?;
        }
    }
    Ok(())
}
