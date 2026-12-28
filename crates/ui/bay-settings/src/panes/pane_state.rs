//! What the Shortcuts, Links, Engines and Passwords panes keep while Settings is open: fields, the
//! shortcut being recorded, an open editor sheet.

use bay_runtime::shortcuts::Filter;
use bay_widgets::text_input::TextInput;
use gpui::{Entity, Subscription};

/// What a recording is for: an action's shortcut (its id), or Little Bay's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    Action(String),
    LittleBay,
}

/// A shortcut being recorded: the next key pressed anywhere in the app is its, until Escape or a click elsewhere.
pub struct Recording {
    pub target: RecordTarget,
    pub _keys: Subscription,
}

/// Add Link Rule, or a rule being edited (LinkRules.tsx RuleSheet).
pub struct RuleSheet {
    pub editing: Option<String>,
    pub pattern: Entity<TextInput>,
    pub source_app: Entity<TextInput>,
    /// "contains", "equals", or "wildcard" (an older rule's).
    pub match_type: String,
    /// "space:<id>", "mostRecentSpace", "littleBay" or "newWindow".
    pub destination: String,
    pub error: Option<String>,
}

pub struct EngineRuleSheet {
    pub editing: Option<String>,
    pub site: Entity<TextInput>,
    pub engine: String,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct PaneState {
    pub shortcut_query: Option<Entity<TextInput>>,
    pub shortcut_filter: Filter,
    pub assign_pin: Option<String>,
    pub featured_pin: Option<String>,
    pub shortcut_error: Option<(String, String)>,
    pub recording: Option<Recording>,
    /// The shortcut field the pointer is over (its Remove button shows).
    pub hovered_field: Option<String>,
    pub rule_sheet: Option<RuleSheet>,
    /// Spelling's switch, as the engine's first profile has it (None until it answers).
    pub spell_check: Option<bay_runtime::settings_panes::SwitchPref>,
    pub asked_spelling: bool,
    pub engine_rule: Option<EngineRuleSheet>,
    pub engine_differences: bool,
    pub passkey_access: Option<bay_runtime::settings_panes::passwords::PasskeyAccess>,
    pub asked_passkeys: bool,
    pub asking_passkeys: bool,
}

impl PaneState {
    pub fn recording(&self, target: &RecordTarget) -> bool {
        self.recording.as_ref().is_some_and(|r| &r.target == target)
    }
}
