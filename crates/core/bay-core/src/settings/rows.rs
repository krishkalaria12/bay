//! What a page of Settings is made of: rows, the choices and actions behind them, and sections of them.

use serde::Serialize;

use super::{
    ChoicePreview, CustomChoice, RowKind, RowStatus, SettingsAction, SettingsConfirm,
    SettingsOption, SettingsPage, SettingsRow, SettingsSection, SheetAction,
};
use crate::store::model::PreferencesUpdate;

/// An enum's name as it is saved: "dark", "edges", "browser".
pub(super) fn tag(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(super) fn change(update: PreferencesUpdate) -> SettingsAction {
    SettingsAction::Change { update }
}

pub(super) fn row(
    id: impl Into<String>,
    test_id: impl Into<String>,
    icon: &str,
    label: String,
    kind: RowKind,
) -> SettingsRow {
    SettingsRow {
        id: id.into(),
        test_id: test_id.into(),
        label,
        detail: None,
        value: None,
        icon: icon.into(),
        kind,
        status: None,
        danger: false,
        disabled: false,
        confirm: None,
    }
}

impl SettingsRow {
    pub(super) fn value(mut self, value: Option<String>) -> Self {
        self.value = value;
        self
    }

    pub(super) fn detail(mut self, detail: Option<String>) -> Self {
        self.detail = detail;
        self
    }

    pub(super) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub(super) fn confirm(mut self, confirm: Option<SettingsConfirm>) -> Self {
        self.confirm = confirm;
        self
    }

    pub(super) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(super) fn status(mut self, status: Option<RowStatus>) -> Self {
        self.status = status;
        self
    }
}

pub(super) fn toggle(
    id: &str,
    test_id: &str,
    icon: &str,
    label: String,
    on: bool,
    set: impl Fn(bool) -> SettingsAction,
) -> SettingsRow {
    let kind = RowKind::Toggle {
        on,
        when_on: set(true),
        when_off: set(false),
    };
    row(id, test_id, icon, label, kind)
}

pub(super) fn opens(
    id: &str,
    test_id: &str,
    icon: &str,
    label: String,
    page: SettingsPage,
) -> SettingsRow {
    row(id, test_id, icon, label, RowKind::Page { page })
}

pub(super) fn act(
    id: impl Into<String>,
    test_id: impl Into<String>,
    icon: &str,
    label: String,
    action: SettingsAction,
) -> SettingsRow {
    row(id, test_id, icon, label, RowKind::Action { action })
}

pub(super) fn says(id: &str, test_id: &str, icon: &str, label: String) -> SettingsRow {
    row(id, test_id, icon, label, RowKind::Info)
}

pub(super) fn option(
    id: impl Into<String>,
    test_id: impl Into<String>,
    label: String,
    selected: bool,
    action: SettingsAction,
) -> SettingsOption {
    SettingsOption {
        id: id.into(),
        test_id: test_id.into(),
        label,
        detail: None,
        selected,
        action,
    }
}

/// A row that opens its options. It shows the chosen one at the right.
pub(super) struct Choices {
    pub options: Vec<SettingsOption>,
    pub custom: Option<CustomChoice>,
    pub preview: ChoicePreview,
    pub note: Option<String>,
}

impl Choices {
    pub fn of(options: Vec<SettingsOption>, note: Option<String>) -> Self {
        Self {
            options,
            custom: None,
            preview: ChoicePreview::None,
            note,
        }
    }

    pub fn preview(mut self, preview: ChoicePreview) -> Self {
        self.preview = preview;
        self
    }

    pub fn custom(mut self, custom: CustomChoice) -> Self {
        self.custom = Some(custom);
        self
    }

    pub fn row(self, id: &str, test_id: &str, icon: &str, label: String) -> SettingsRow {
        let chosen = self
            .options
            .iter()
            .find(|option| option.selected)
            .map(|option| option.label.clone())
            .or_else(|| {
                let custom = self.custom.as_ref().filter(|custom| custom.selected)?;
                Some(custom.label.clone())
            });
        let kind = RowKind::Choices {
            options: self.options,
            custom: self.custom,
            preview: self.preview,
            note: self.note,
        };
        row(id, test_id, icon, label, kind).value(chosen)
    }
}

pub(super) fn sheet_action(
    id: &str,
    icon: &str,
    label: String,
    action: SettingsAction,
) -> SheetAction {
    SheetAction {
        id: id.into(),
        test_id: id.into(),
        icon: icon.into(),
        label,
        detail: None,
        action,
        danger: false,
        confirm: None,
    }
}

pub(super) fn section(id: &str, rows: Vec<SettingsRow>) -> SettingsSection {
    SettingsSection {
        id: id.into(),
        title: None,
        rows,
        footer: None,
        footer_test_id: None,
    }
}

impl SettingsSection {
    pub(super) fn title(mut self, title: String) -> Self {
        self.title = Some(title);
        self
    }

    pub(super) fn footer(mut self, footer: String) -> Self {
        self.footer = Some(footer);
        self
    }

    pub(super) fn footer_test_id(mut self, id: &str) -> Self {
        self.footer_test_id = Some(id.into());
        self
    }
}
