//! WebKit pages' visits, for Chromium's history (store/engines.ts visitRecorder): one per committed address, with the
//! page's own title once it has one (the previous page's title lingers while the next loads), else whatever it has once
//! loading settles.

use std::collections::HashMap;

pub const VISIT_SETTLE_MS: f64 = 1500.;

/// What a WebKit page says of itself: the address it shows, and the one it has committed to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WebKitPage<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub is_loading: bool,
    pub committed_url: &'a str,
}

/// A visit to write to `profile`'s history.
#[derive(Clone, Debug, PartialEq)]
pub struct Visit {
    pub profile: String,
    pub url: String,
    pub title: String,
    pub at: f64,
}

struct Open {
    url: String,
    title: String,
    at: f64,
    stale_title: String,
    profile: Option<String>,
    settles_at: Option<f64>,
}

#[derive(Default)]
pub struct Visits {
    open: HashMap<String, Open>,
    /// The page each tab's last visit was of: a reload of it isn't a new one.
    done: HashMap<String, String>,
    written: Vec<Visit>,
}

fn is_web(url: &str) -> bool {
    let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
    lower.starts_with("http:") || lower.starts_with("https:")
}

impl Visits {
    fn finish(&mut self, tab_id: &str, visit: Open) {
        self.done.insert(tab_id.to_owned(), visit.url.clone());
        if let Some(profile) = visit.profile {
            self.written.push(Visit {
                profile,
                url: visit.url,
                title: visit.title,
                at: visit.at,
            });
        }
    }

    /// The tab's page reported; `profile` is None in a private window, whose visits are never written.
    pub fn note(&mut self, tab_id: &str, profile: Option<&str>, page: WebKitPage, now: f64) {
        if !is_web(page.url) || page.url != page.committed_url {
            return;
        }
        if self.open.get(tab_id).is_some_and(|v| v.url != page.url)
            && let Some(visit) = self.open.remove(tab_id)
        {
            self.finish(tab_id, visit);
        }
        if let Some(visit) = self.open.get_mut(tab_id) {
            if !page.title.is_empty() {
                visit.title = page.title.to_owned();
            }
        } else {
            if self.done.get(tab_id).is_some_and(|url| url == page.url) {
                return;
            }
            self.done.remove(tab_id);
            let visit = Open {
                url: page.url.to_owned(),
                title: page.title.to_owned(),
                at: now,
                stale_title: page.title.to_owned(),
                profile: profile.map(str::to_owned),
                settles_at: None,
            };
            self.open.insert(tab_id.to_owned(), visit);
        }
        let Some(visit) = self.open.get_mut(tab_id) else {
            return;
        };
        if !page.title.is_empty() && page.title != visit.stale_title {
            if let Some(visit) = self.open.remove(tab_id) {
                self.finish(tab_id, visit);
            }
        } else if !page.is_loading && visit.settles_at.is_none() {
            visit.settles_at = Some(now + VISIT_SETTLE_MS);
        }
    }

    /// The tab closed: its unsettled visit is recorded, and the tab forgotten.
    pub fn close(&mut self, tab_id: &str) {
        if let Some(visit) = self.open.remove(tab_id) {
            self.finish(tab_id, visit);
        }
        self.done.remove(tab_id);
    }

    /// The tabs with a visit open or recorded.
    pub fn tabs(&self) -> Vec<String> {
        self.open.keys().chain(self.done.keys()).cloned().collect()
    }

    /// When a completed visit can be written, or the next page settles.
    pub fn next_due(&self) -> Option<f64> {
        self.written
            .first()
            .map(|v| v.at)
            .into_iter()
            .chain(self.open.values().filter_map(|v| v.settles_at))
            .min_by(f64::total_cmp)
    }

    /// The visits to write by now.
    pub fn take(&mut self, now: f64) -> Vec<Visit> {
        let settled: Vec<String> = self
            .open
            .iter()
            .filter(|(_, v)| v.settles_at.is_some_and(|at| at <= now))
            .map(|(id, _)| id.clone())
            .collect();
        for id in settled {
            if let Some(visit) = self.open.remove(&id) {
                self.finish(&id, visit);
            }
        }
        std::mem::take(&mut self.written)
    }
}
