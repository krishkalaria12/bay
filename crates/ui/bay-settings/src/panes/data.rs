//! What Privacy, Passwords, Autofill and Extensions read from the engine while Settings is open, the sheet one of them
//! shows, and the way their engine calls answer back into the window.

use crate::SettingsWindow;
use bay_engine_api::calls::{ExternalApp, SavedAddress, SavedCard};
use bay_engine_api::{Refused, Service};
use bay_runtime::settings_panes::{extensions, passwords, privacy};
use bay_theme::design::Roles;
use bay_widgets::text_input::TextInput;
use gpui::{AnyElement, Context, Entity, Image, Task};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// A value read for one key (a profile, mostly): asked once per key, and an answer for a key since left dropped.
pub struct Slot<T> {
    key: Option<String>,
    pub value: Option<T>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Self {
            key: None,
            value: None,
        }
    }
}

impl<T> Slot<T> {
    /// Whether an answer still belongs to this slot's current profile.
    pub fn is_for(&self, key: &str) -> bool {
        self.key.as_deref() == Some(key)
    }

    /// Whether `key` needs asking for: the first time, or a different key (the old value goes).
    pub fn want(&mut self, key: &str) -> bool {
        if self.is_for(key) {
            return false;
        }
        self.key = Some(key.to_owned());
        self.value = None;
        true
    }

    /// Asks again for the same key.
    pub fn reset(&mut self) {
        self.key = None;
    }

    /// Keeps an answer for `key`, unless the slot has moved on.
    pub fn answer(&mut self, key: &str, value: T) {
        if self.is_for(key) {
            self.value = Some(value);
        }
    }
}

/// The sheet over Settings that one of these panes opened.
pub enum Sheet {
    Preferences(super::preferences::Review),
    Site(super::privacy::SiteSheet),
    AddList(super::privacy::AddListSheet),
    MyFilters(super::privacy::MyFiltersSheet),
    DnsTemplate(super::privacy::DnsSheet),
    WhatsSent,
    Password(super::passwords::PasswordSheet),
    Address(super::autofill::AddressSheet),
    Card(super::autofill::CardSheet),
}

#[derive(Default)]
pub struct PaneData {
    /// The space each pane shows, once picked in it.
    pub space: HashMap<&'static str, String>,
    pub blocker: Slot<Option<privacy::Blocker>>,
    pub dns: Slot<Option<privacy::SecureDns>>,
    pub origins: Slot<Vec<String>>,
    pub apps: Slot<Vec<ExternalApp>>,
    pub zoom: Slot<Vec<(String, String)>>,
    /// A profile's logins and never-saved sites; None when the engine couldn't read them.
    pub logins: Slot<Option<Rc<super::passwords::Saved>>>,
    pub password_autofill: Slot<Option<passwords::Manager>>,
    /// Until when each profile's passwords are unlocked.
    pub unlocked_until: HashMap<String, f64>,
    /// Locks them again when that ends.
    pub lock_timer: Option<Task<()>>,
    pub never_saved_problem: Option<&'static str>,
    pub password_search: Option<Entity<TextInput>>,
    pub preference_status: Option<&'static str>,
    pub transferring: bool,
    pub import_status: String,
    pub importing: bool,
    pub export_status: String,
    pub addresses: Slot<Option<Vec<SavedAddress>>>,
    pub cards: Slot<Option<Vec<SavedCard>>>,
    pub autofill_on: Slot<[Option<bay_runtime::settings_panes::SwitchPref>; 2]>,
    pub extensions: Slot<Vec<extensions::Extension>>,
    /// The extension whose details show: its id and name.
    pub extension: Option<(String, String)>,
    pub extension_link: Option<Entity<TextInput>>,
    pub images: HashMap<String, Option<Arc<Image>>>,
    pub sheet: Option<Sheet>,
    /// The pane last drawn: coming back to one reads it again, as a pane mounting does.
    shown: String,
}

impl PaneData {
    /// The extension whose details show on `page`, by its name.
    pub fn extension_name(&self, page: &str) -> Option<String> {
        self.extension
            .as_ref()
            .filter(|_| page == "extensions")
            .map(|(_, name)| name.clone())
    }

    /// Forgets what was read when Settings moves to another pane.
    pub fn follow(&mut self, pane: &str) {
        if self.shown == pane {
            return;
        }
        self.shown = pane.to_owned();
        self.space.clear();
        self.blocker.reset();
        self.dns.reset();
        self.origins.reset();
        self.apps.reset();
        self.zoom.reset();
        self.logins.reset();
        self.password_autofill.reset();
        self.addresses.reset();
        self.cards.reset();
        self.autofill_on.reset();
        self.extensions.reset();
        self.extension = None;
        self.sheet = None;
    }
}

/// Calls the engine for a profile; `then` gets its answer in the window.
pub fn ask<S: Service>(
    view: &SettingsWindow,
    profile: &str,
    service: S,
    cx: &mut Context<SettingsWindow>,
    then: impl FnOnce(&mut SettingsWindow, Result<S::Answer, Refused>, &mut Context<SettingsWindow>)
    + 'static,
) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    view.host.send_engine(
        service.to(profile),
        cx,
        Box::new(move |answer| {
            let _ = tx.send(answer);
        }),
    );
    answer_with(rx, cx, move |this, answer, cx| {
        then(this, S::read(answer), cx)
    });
}

/// Reads `slot`'s value for `profile` from the engine, unless it's already read or being read.
pub fn fetch<S: Service, T: 'static>(
    view: &mut SettingsWindow,
    slot: fn(&mut PaneData) -> &mut Slot<T>,
    profile: &str,
    service: S,
    read: impl FnOnce(Result<S::Answer, Refused>) -> T + 'static,
    cx: &mut Context<SettingsWindow>,
) {
    if !slot(&mut view.data).want(profile) {
        return;
    }
    let key = profile.to_owned();
    ask(view, profile, service, cx, move |this, answer, _| {
        slot(&mut this.data).answer(&key, read(answer))
    });
}

/// A content blocker command (shell::content_blocker); `then` gets its answer in the window.
pub fn blocker(
    command: &str,
    args: Value,
    cx: &mut Context<SettingsWindow>,
    then: impl FnOnce(&mut SettingsWindow, Value, &mut Context<SettingsWindow>) + 'static,
) {
    let (tx, rx) = futures::channel::oneshot::channel::<Value>();
    bay_platform::privacy::content_blocker(command, args, move |answer| {
        let _ = tx.send(answer);
    });
    answer_with(rx, cx, then);
}

/// Runs `then` with what comes on `rx`, then redraws.
pub fn answer_with(
    rx: futures::channel::oneshot::Receiver<Value>,
    cx: &mut Context<SettingsWindow>,
    then: impl FnOnce(&mut SettingsWindow, Value, &mut Context<SettingsWindow>) + 'static,
) {
    cx.spawn(async move |this, cx| {
        let answer = rx.await.unwrap_or_else(|_| json!({ "error": "no answer" }));
        let _ = this.update(cx, |this, cx| {
            then(this, answer, cx);
            cx.notify();
        });
    })
    .detach();
}

/// The engine profile a space's pages run in.
pub fn profile_of(view: &SettingsWindow, space: &str, cx: &gpui::App) -> String {
    view.host.store(cx).engine_profile(space)
}

/// The sheet one of these panes shows, drawn over Settings.
pub fn sheet(
    view: &mut SettingsWindow,
    roles: &Roles,
    cx: &mut Context<SettingsWindow>,
) -> Option<AnyElement> {
    let pane = view.nav.pane.clone();
    view.data.follow(&pane);
    let kind = view.data.sheet.as_ref()?;
    Some(match kind {
        Sheet::Preferences(review) => super::preferences::sheet(review, roles, cx),
        Sheet::Site(_)
        | Sheet::AddList(_)
        | Sheet::MyFilters(_)
        | Sheet::DnsTemplate(_)
        | Sheet::WhatsSent => super::privacy::sheet(view, roles, cx)?,
        Sheet::Password(_) => super::passwords::sheet(view, roles, cx)?,
        Sheet::Address(sheet) => super::autofill::address_sheet(sheet, roles, cx),
        Sheet::Card(sheet) => super::autofill::card_sheet(sheet, roles, cx),
    })
}

/// Now, in the app's milliseconds.
pub fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0., |d| d.as_millis() as f64)
}
