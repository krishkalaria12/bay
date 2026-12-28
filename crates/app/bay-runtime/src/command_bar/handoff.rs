//! Desktop handoff choices are bound to a page and Space, never a position in a menu.
use super::{Disposition, searchable_tab, switch_to_tab};
use bay_core::sync::tab_search::SyncedTabSource;
use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab, is_incognito_space};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Switched,
    Opened,
    Copied,
    Resumed(i32),
}

impl Outcome {
    pub fn action(self) -> &'static str {
        match self {
            Self::Switched => "remote_tab_switched",
            Self::Opened => "remote_tab_opened",
            Self::Copied => "remote_tab_copied",
            Self::Resumed(_) => "remote_tab_resumed",
        }
    }
}

pub struct Handoff<'a> {
    pub source: &'a SyncedTabSource,
    pub local_id: Option<String>,
    key: String,
}

impl<'a> Handoff<'a> {
    pub fn new(
        b: &Browser,
        window: &str,
        space: &str,
        sync_id: &str,
        source: &'a SyncedTabSource,
    ) -> Option<Self> {
        let w = b.windows.get(window)?;
        if sync_id.is_empty() || w.incognito || w.space_id != space || is_incognito_space(space) {
            return None;
        }
        let active = b.active_tab_id_ref(window, None);
        let local_id = b
            .tabs
            .values()
            .filter(|t| t.space_id == space && t.url == source.url && searchable_tab(b, window, t))
            .max_by(|a, b| {
                (active == Some(a.id.as_str()))
                    .cmp(&(active == Some(b.id.as_str())))
                    .then_with(|| a.last_active_at.0.total_cmp(&b.last_active_at.0))
            })
            .map(|t| t.id.clone());
        let mut hash = Sha256::new();
        for part in [
            space,
            sync_id,
            &source.device_id,
            &source.url,
            local_id.as_deref().unwrap_or_default(),
        ] {
            hash.update((part.len() as u64).to_be_bytes());
            hash.update(part.as_bytes());
        }
        let key = format!("synced:{}", hex::encode(hash.finalize()));
        Some(Self {
            source,
            local_id,
            key,
        })
    }

    pub fn id(&self, verb: &str) -> String {
        if verb == "resume" {
            format!("{}:resume:{}", self.key, self.source.percent)
        } else {
            format!("{}:{verb}", self.key)
        }
    }

    /// Recreate this object from the current snapshot before resolving a choice.
    pub fn resolve(&self, id: &str) -> Option<Outcome> {
        let verb = id.strip_prefix(&self.key)?.strip_prefix(':')?;
        match verb {
            "switch" if self.local_id.is_some() => Some(Outcome::Switched),
            "start" | "behind" if self.local_id.is_some() => Some(Outcome::Copied),
            "start" | "behind" => Some(Outcome::Opened),
            _ if (1..=98).contains(&self.source.percent) && id == self.id("resume") => {
                Some(Outcome::Resumed(self.source.percent))
            }
            _ => None,
        }
    }

    pub fn open(
        &self,
        b: &mut Browser,
        window: &str,
        id: &str,
        disposition: Disposition,
        new_tab_panel: bool,
    ) -> Option<(String, Outcome)> {
        let outcome = self.resolve(id)?;
        if outcome == Outcome::Switched {
            let target = self.local_id.as_ref()?;
            return switch_to_tab(b, window, target).then(|| (target.clone(), outcome));
        }
        let url = &self.source.url;
        let background = id.ends_with(":behind");
        let tab = if disposition == Disposition::NewWindow {
            let space_id = b.windows.get(window)?.space_id.clone();
            b.close_panel(window);
            let created = b.create_window(CreateWindow {
                space_id: Some(space_id),
                url: Some(url.clone()),
                ..Default::default()
            });
            b.active_tab_id(&created, None)?
        } else if new_tab_panel && !background {
            b.submit_new_tab_panel(window, url)?
        } else {
            if !background {
                b.close_panel(window);
            }
            b.new_tab(
                window,
                NewTab {
                    url: Some(url.clone()),
                    background,
                    ..Default::default()
                },
            )?
        };
        Some((tab, outcome))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_rechecks_the_entire_selection_and_preserves_local_state() {
        let mut b = Browser::new(|raw, _| raw.to_owned(), crate::clock::now_ms);
        let window = b.create_window(CreateWindow::default());
        let space = b.windows[&window].space_id.clone();
        let private = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        let mut source = SyncedTabSource {
            url: "https://example.test/?a=1#intro".into(),
            device_id: "laptop".into(),
            name: "Laptop".into(),
            active_ms: 1,
            seen_ms: 2,
            percent: 62,
        };
        let add = |b: &mut Browser, w: &str, url: &str| {
            b.new_tab(
                w,
                NewTab {
                    url: Some(url.into()),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        add(&mut b, &private, &source.url);
        add(&mut b, &window, "https://example.test/?a=2#intro");
        add(&mut b, &window, "https://example.test/?a=1#next");
        assert!(Handoff::new(&b, &private, &space, "profile", &source).is_none());
        let little = b.create_window(CreateWindow {
            small: true,
            url: Some(source.url.clone()),
            space_id: Some(space.clone()),
            ..Default::default()
        });
        assert_eq!(
            b.tabs[&b.active_tab_id(&little, None).unwrap()].url,
            source.url
        );
        let initial = Handoff::new(&b, &window, &space, "profile", &source).unwrap();
        assert!(initial.local_id.is_none());
        let initial_start = initial.id("start");
        let relinked = Handoff::new(&b, &window, &space, "other-profile", &source).unwrap();
        assert!(relinked.resolve(&initial_start).is_none());
        let local = add(&mut b, &window, &source.url);
        let handoff = Handoff::new(&b, &window, &space, "profile", &source).unwrap();
        assert!(handoff.resolve(&initial_start).is_none());
        let n = b.tabs.len();
        for _ in 0..3 {
            let result = handoff.open(
                &mut b,
                &window,
                &handoff.id("switch"),
                Disposition::Current,
                false,
            );
            assert_eq!(result, Some((local.clone(), Outcome::Switched)));
            assert_eq!(b.tabs.len(), n);
        }
        let resume = handoff.id("resume");
        assert_eq!(handoff.resolve(&resume), Some(Outcome::Resumed(62)));
        let (_, outcome) = handoff
            .open(
                &mut b,
                &window,
                &handoff.id("start"),
                Disposition::NewTab,
                false,
            )
            .unwrap();
        assert_eq!(outcome, Outcome::Copied);
        assert_eq!(b.tabs.len(), n + 1);
        source.percent = 0;
        assert!(
            Handoff::new(&b, &window, &space, "profile", &source)
                .unwrap()
                .resolve(&resume)
                .is_none()
        );
        source.url.push('2');
        assert!(
            Handoff::new(&b, &window, &space, "profile", &source)
                .unwrap()
                .resolve(&initial_start)
                .is_none()
        );
        assert!(Handoff::new(&b, &window, "elsewhere", "profile", &source).is_none());
    }
}
