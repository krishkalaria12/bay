//! Coding agents asking for access of their own (components/cli/agentApprovals.ts, `bay mcp serve --agent …`, the
//! engine's nn_cli_agents.h): the app asks the person once, in the window they're using, and an allowed agent reaches
//! only that window's space until Settings › Extensions & Apps gives it more. Its tools never reach private windows.

use std::collections::HashSet;

use bay_state::Browser;
use bay_state::store::is_incognito_space;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::prompts::dialog::ConfirmOptions;

/// An agent with access: the profiles it reaches, by directory name (None: every one).
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Agent {
    pub id: String,
    pub name: String,
    pub created: f64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub profiles: Option<Vec<String>>,
}

/// An agent waiting for the person's answer.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Request {
    pub agent: String,
    pub name: String,
    pub at: f64,
}

/// What the engine says of the agents (nn_cli_agents, and its "cliAgents" event).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Agents {
    pub agents: Vec<Agent>,
    pub requests: Vec<Request>,
    pub loaded: bool,
}

impl Agents {
    /// None when the engine's answer isn't one.
    pub fn parse(payload: &Value) -> Option<Self> {
        Self::deserialize(payload).ok()
    }
}

/// An engine profile id ("" the default) as the directory name the engine keeps a grant under.
pub fn profile_dir(profile: &str) -> String {
    if profile.is_empty() {
        "Default".to_owned()
    } else {
        #[cfg(target_os = "macos")]
        {
            format!("Profile {profile}")
        }
        #[cfg(not(target_os = "macos"))]
        {
            profile.to_owned()
        }
    }
}

/// The spaces an agent can be given, in order: their ids and names (never a private window's).
pub fn spaces(b: &Browser) -> Vec<(String, String)> {
    b.space_order
        .iter()
        .filter(|id| !is_incognito_space(id))
        .filter_map(|id| b.spaces.get(id).map(|s| (id.clone(), s.name.clone())))
        .collect()
}

/// The spaces whose pages an agent reaches, of `ids`; None for every one.
pub fn agent_spaces(b: &Browser, agent: &Agent, ids: &[String]) -> Option<Vec<String>> {
    let dirs = agent.profiles.as_ref()?;
    Some(
        ids.iter()
            .filter(|id| !is_incognito_space(id))
            .filter(|id| dirs.contains(&profile_dir(&b.engine_profile(id))))
            .cloned()
            .collect(),
    )
}

/// The engine profiles of these spaces, each once; None (every space) stays None.
pub fn space_profiles(b: &Browser, space_ids: Option<&[String]>) -> Option<Vec<String>> {
    let mut profiles: Vec<String> = Vec::new();
    for id in space_ids?.iter().filter(|id| !is_incognito_space(id)) {
        let profile = b.engine_profile(id);
        if !profiles.contains(&profile) {
            profiles.push(profile);
        }
    }
    Some(profiles)
}

/// Where an agent reaches, as its row in Settings says it.
pub fn reach(b: &Browser, agent: &Agent) -> String {
    let spaces = spaces(b);
    let ids: Vec<String> = spaces.iter().map(|(id, _)| id.clone()).collect();
    match agent_spaces(b, agent, &ids) {
        None => "Every space, never Incognito windows".to_owned(),
        Some(reached) if reached.is_empty() => "No spaces".to_owned(),
        Some(reached) => spaces
            .into_iter()
            .filter(|(id, _)| reached.contains(id))
            .map(|(_, name)| name)
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// nn_cli_agent_answer's arguments allowing an agent in these spaces (None: every one).
pub fn allow_args(b: &Browser, agent: &str, space_ids: Option<&[String]>) -> Value {
    json!({ "agent": agent, "allow": true, "profiles": space_profiles(b, space_ids) })
}

/// nn_cli_agent_answer's arguments refusing one.
pub fn refuse_args(agent: &str) -> Value {
    json!({ "agent": agent, "allow": false })
}

/// The question about one agent, asked in the window in use, and the space it's allowed in.
#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub agent: String,
    pub space_id: String,
    pub options: ConfirmOptions,
}

/// The agents asked about and not answered yet: each is asked about once.
#[derive(Debug, Default)]
pub struct Asked(HashSet<String>);

impl Asked {
    /// The questions for the agents newly waiting. One asked about with no window open is asked later; one that stopped
    /// waiting can ask again.
    pub fn questions(&mut self, b: &Browser, agents: &Agents) -> Vec<Question> {
        self.0
            .retain(|agent| agents.requests.iter().any(|r| r.agent == *agent));
        let Some((window_id, space_id, space)) = asking_window(b) else {
            return Vec::new();
        };
        agents
            .requests
            .iter()
            .filter(|request| self.0.insert(request.agent.clone()))
            .map(|request| Question {
                agent: request.agent.clone(),
                space_id: space_id.clone(),
                options: question(&request.name, &space).within(&window_id),
            })
            .collect()
    }

    /// Whether any agent is still remembered as asked about.
    pub fn waiting(&self) -> bool {
        !self.0.is_empty()
    }

    /// The engine didn't take the answer: the agent is asked about again.
    pub fn failed(&mut self, agent: &str) {
        self.0.remove(agent);
    }
}

fn question(name: &str, space: &str) -> ConfirmOptions {
    let mut options = ConfirmOptions::new(
        &format!("Allow {name} to use Bay?"),
        &format!(
            "{name} asked through the bay command. It could open, read and use the web pages in {space}, but never Incognito windows. Settings › Extensions & Apps can give it more spaces, or take this back."
        ),
        &format!("Allow in {space}"),
    );
    options.cancel_title = Some("Don’t Allow".to_owned());
    options
}

/// The window the person is using, its space and the space's name: where the app asks, and what an agent gets first.
fn asking_window(b: &Browser) -> Option<(String, String, String)> {
    let window =
        b.ui.focus_order
            .iter()
            .filter_map(|id| b.windows.get(id))
            .find(|w| !w.incognito)?;
    let name = b
        .spaces
        .get(&window.space_id)
        .map_or("this space", |s| s.name.as_str());
    Some((window.id.clone(), window.space_id.clone(), name.to_owned()))
}
