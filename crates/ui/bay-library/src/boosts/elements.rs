//! The editor stores one reversible batch per gesture. A site reset includes
//! all of that site's Boosts but never rewrites colours, CSS, or scripts.

use super::{Boost, BoostPages, Editor, boost, model, now_ms};
use gpui::{App, Context};
use model::elements::Edits;
use serde_json::Value;
use std::{cell::RefCell, collections::HashSet};

pub(super) type Batch = Vec<(String, Edits)>;

pub(super) fn read(b: &Boost, cx: &App) -> Edits {
    crate::library::state(cx)
        .map(|s| Edits::read(&s.boosts.0, b))
        .unwrap_or_default()
}

// Navigation and live Boost changes both reach this path. A tab may
// navigate to an edited site without remounting its engine page.
pub(super) fn apply(host: &dyn BoostPages, tab: &str, url: &str, cx: &App) {
    thread_local! {
        static EDITED: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    }
    let Some(token) = host.page_token(tab) else {
        return;
    };
    let Some(site) = model::for_url(url) else {
        return;
    };
    let Some(state) = crate::library::state(cx) else {
        return;
    };
    let rules = model::elements::for_site(&state.boosts.0, &site);
    let needed = EDITED.with_borrow_mut(|edited| {
        if rules.is_empty() {
            return edited.remove(&token);
        }
        if edited.len() > 512 {
            edited.clear();
        }
        edited.insert(token);
        true
    });
    if needed {
        host.evaluate_picker(tab, &model::picker::install(&site, &rules));
    }
}

impl Editor {
    pub(super) fn can_edit_elements(&self, cx: &App) -> bool {
        self.host
            .store(cx)
            .windows
            .get(&self.window)
            .is_some_and(|w| !w.incognito)
    }

    /// Saves the edits; false when they couldn't be, and nothing changed.
    fn commit_elements(&mut self, batch: Batch, remember: bool, cx: &mut App) -> bool {
        let mut previous = Vec::new();
        let saved = crate::library::try_change_boosts(cx, |doc| {
            let boosts = model::all(&doc.0);
            let Some(current) = boosts.iter().find(|b| b.id == self.id) else {
                return false;
            };
            for (id, edits) in batch {
                let Some(b) = boosts.iter().find(|b| b.id == id && b.host == current.host) else {
                    continue;
                };
                let old = Edits::read(&doc.0, b);
                if old == edits {
                    continue;
                }
                previous.push((id, old));
                edits.write(&mut doc.0, b, now_ms());
            }
            !previous.is_empty()
        });
        self.review = None;
        if !saved {
            return previous.is_empty();
        }
        if remember {
            if self.element_undo.len() == 20 {
                self.element_undo.remove(0);
            }
            self.element_undo.push(previous);
        }
        true
    }

    // During a page event the Shell is already borrowed. Use only the supplied
    // host here, never the editor's entity-backed host.
    pub(super) fn picked_elements(
        &mut self,
        host: &dyn BoostPages,
        b: &Boost,
        data: &Value,
        layout: bool,
        cx: &mut App,
    ) {
        if host
            .browser()
            .windows
            .get(&self.window)
            .is_none_or(|w| w.incognito)
        {
            return;
        }
        let mut edits = read(b, cx);
        if !edits.save(&b.host, data, layout) {
            return;
        }
        if self.commit_elements(vec![(b.id.clone(), edits)], true, cx) {
            host.record_element_edit(layout);
        }
        if layout {
            self.picking = None;
        }
    }

    pub(super) fn review_element(&mut self, rule: Option<String>, cx: &mut Context<Self>) {
        if !self.valid(cx) {
            return;
        }
        self.picker_id = crate::easel::fresh_id();
        let pages = self.host.boost_pages(cx);
        if self.picking.take().is_some() {
            pages.evaluate_picker(&self.tab, &model::picker::picker(None, None));
        }
        pages.evaluate_picker(
            &self.tab,
            &model::picker::preview(rule.as_deref(), &self.picker_id),
        );
        self.review = rule.map(|r| (r, None));
        cx.notify();
    }

    pub(super) fn restore_element(&mut self, cx: &mut Context<Self>) {
        let Some((rule, Some(_))) = self.review.clone() else {
            return;
        };
        if !self.valid(cx) {
            return;
        }
        let Some(b) = boost(&self.id, cx) else { return };
        let mut edits = read(&b, cx);
        edits.local.retain(|r| r != &rule);
        edits.legacy.retain(|r| r != &rule);
        self.review_element(None, cx);
        self.commit_elements(vec![(b.id, edits)], true, cx);
    }

    pub(super) fn undo_element(&mut self, cx: &mut Context<Self>) {
        if !self.valid(cx) {
            return;
        }
        if let Some(batch) = self.element_undo.pop() {
            self.review_element(None, cx);
            if !self.commit_elements(batch.clone(), false, cx) {
                self.element_undo.push(batch);
            }
        }
    }

    /// False when the reset couldn't be saved.
    pub(super) fn reset_elements(&mut self, site: bool, cx: &mut Context<Self>) -> bool {
        if !self.valid(cx) {
            return false;
        }
        let Some(current) = boost(&self.id, cx) else {
            return false;
        };
        let Some(state) = crate::library::state(cx) else {
            return false;
        };
        let batch = model::all(&state.boosts.0)
            .into_iter()
            .filter(|b| b.host == current.host && (site || b.id == current.id))
            .map(|b| (b.id, Edits::default()))
            .collect();
        self.review_element(None, cx);
        self.commit_elements(batch, true, cx)
    }
}
