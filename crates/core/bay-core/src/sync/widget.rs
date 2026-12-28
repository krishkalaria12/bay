//! Only these display fields leave the app. A widget URL carries one key, never a site or device name.
use super::phone::engine::{SyncDoc, space_profile, space_tabs, synced_devices};
use super::tab_search::{SyncedTabMatch, grouped_tabs};
use crate::store::BrowserSpace;
use sha2::{Digest, Sha256};

#[derive(uniffi::Record)]
pub struct WidgetTab {
    pub key: String,
    pub title: String,
    pub percent: i32,
}

#[derive(uniffi::Record)]
pub struct WidgetGroup {
    pub key: String,
    pub space_id: String,
    pub device: String,
    pub seen_ms: i64,
    pub rows: Vec<WidgetTab>,
}

#[derive(uniffi::Record)]
pub struct WidgetTarget {
    pub space_id: String,
    pub tab: SyncedTabMatch,
}

// The installation gets a new random device id on joining. An old shortcut can't follow a new chain.
pub(super) fn key(parts: &[&str]) -> String {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update((part.len() as u64).to_be_bytes());
        digest.update(part.as_bytes());
    }
    hex::encode(digest.finalize())
}

pub(super) fn project(
    doc: &SyncDoc,
    spaces: &[BrowserSpace],
    now_ms: i64,
    reading: bool,
    requested: Option<&str>,
) -> (Vec<WidgetGroup>, Option<WidgetTarget>) {
    if !doc.types.tabs {
        return (vec![], None);
    }
    let devices = synced_devices(doc);
    let mut groups = Vec::new();
    for space in spaces {
        let Some(profile) = space_profile(doc, &space.id) else {
            continue;
        };
        let peers = space_tabs(doc, &space.id);
        for device in devices.iter().filter(|device| !device.current) {
            let group_key = key(&[&doc.device_id, &space.id, profile, &device.id]);
            let mut rows = Vec::new();
            let mut seen_ms = 0;
            if let Some(peer) = peers.iter().find(|peer| peer.device_id == device.id) {
                seen_ms = peer.last_seen_ms.min(now_ms);
                let mut pages = grouped_tabs(std::slice::from_ref(peer), now_ms, reading);
                // A displayed page can move below third place before the widget refreshes.
                if let Some(requested) = requested {
                    if let Some(tab) = pages
                        .into_iter()
                        .find(|tab| key(&[&group_key, &tab.url]) == requested)
                    {
                        return (
                            vec![],
                            Some(WidgetTarget {
                                space_id: space.id.clone(),
                                tab,
                            }),
                        );
                    }
                    continue;
                }
                pages.sort_by_key(|tab| std::cmp::Reverse(tab.sources[0].active_ms));
                for tab in pages.into_iter().take(3) {
                    let row_key = key(&[&group_key, &tab.url]);
                    let title = if tab.title == tab.url {
                        url::Url::parse(&tab.url)
                            .ok()
                            .and_then(|url| url.host_str().map(str::to_owned))
                            .unwrap_or_default()
                    } else {
                        tab.title
                    };
                    rows.push(WidgetTab {
                        key: row_key,
                        title: title.chars().take(120).collect(),
                        percent: tab.sources[0].percent,
                    });
                }
            }
            groups.push(WidgetGroup {
                key: group_key,
                space_id: space.id.clone(),
                device: device.name.chars().take(80).collect(),
                seen_ms,
                rows,
            });
        }
    }
    groups.sort_by_key(|group| (group.rows.is_empty(), std::cmp::Reverse(group.seen_ms)));
    (groups, None)
}
