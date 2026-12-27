//! Portable Space v1. Only these fields cross the file boundary. All references are
//! zero-based offsets within the document, never profile or device identifiers.
use crate::store::PinKind;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use url::Url;

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const MAX_ITEMS: usize = 1000;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortableSpace {
    pub format: String,
    pub version: u32,
    pub name: String,
    pub color: String,
    pub icon: Option<String>,
    pub theme: Option<Theme>,
    pub folders: Vec<Folder>,
    pub pages: Vec<Page>,
    pub groups: Vec<Group>,
    #[serde(default)]
    pub layouts: Vec<Layout>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub colors: Vec<String>,
    pub intensity: f64,
    pub grain: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub parent: Option<usize>,
    /// The sibling that follows this folder when it has no pinned rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<Anchor>,
    pub icon: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Anchor {
    Folder(usize),
    Page(usize),
}

impl Anchor {
    pub fn local_id(self, folders: &[String], pages: &[String]) -> String {
        match self {
            Self::Folder(i) => folders[i].clone(),
            Self::Page(i) => pages[i].clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Page {
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub pin: Option<PinKind>,
    pub folder: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub pinned: bool,
    pub pages: Vec<usize>,
}

/// The most panes in a split.
pub const MAX_SPLIT_PANES: usize = 4;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Layout {
    Split {
        pages: Vec<usize>,
        orientation: String,
        sizes: Vec<f64>,
        /// One stacked pair, which is all that versions before four panes read. Other stacks are in `stacks`.
        stack: Option<Stack<[f64; 2]>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        stacks: Vec<Stack>,
        #[serde(default)]
        focus: usize,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Stack<S = Vec<f64>> {
    /// Where its first pane is in the split's pages.
    pub index: usize,
    pub sizes: S,
}

#[derive(Debug, uniffi::Record)]
pub struct SpacePreview {
    /// Re-encoded from the allowlist. The file is never reopened on confirmation.
    pub document: String,
    pub name: String,
    pub tabs: u32,
    pub pins: u32,
    pub folders: u32,
    pub groups: u32,
    pub layouts: u32,
    pub flattened: u32,
    pub skipped: u32,
    pub review: Vec<String>,
    pub addresses: Vec<String>,
}

fn display_char(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{061c}' | '\u{200e}' | '\u{200f}')
}

pub fn label(value: &str) -> String {
    value
        .chars()
        .filter(|c| display_char(*c))
        .take(512)
        .collect()
}

fn text(value: &str, max: usize) -> bool {
    value.len() <= max && value.chars().all(display_char)
}

fn name(value: &str) -> bool {
    !value.trim().is_empty() && text(value, 512)
}

fn tint(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'#' | b'-'))
}

/// Apply the existing public-link rules and reject signed links and common
/// credentials even when a parameter name uses escaping or mixed case.
pub fn shareable(address: &str) -> bool {
    if !text(address, 8192) || bay_url::has_signature(address) {
        return false;
    }
    let Ok(url) = Url::parse(address) else {
        return false;
    };
    if crate::shared_collection::validate_url(Some(&address.into()), "url").is_err()
        || crate::shared_collection::validate_url(Some(&url.as_str().into()), "url").is_err()
    {
        return false;
    }
    let secret = |key: &str| {
        let key = key.to_ascii_lowercase().replace(['-', '_'], "");
        matches!(
            key.as_str(),
            "key" | "code" | "sig" | "pwd" | "pass" | "sid" | "jwt" | "ticket"
        ) || [
            "token",
            "auth",
            "password",
            "passwd",
            "secret",
            "apikey",
            "session",
            "signature",
            "credential",
            "cookie",
        ]
        .iter()
        .any(|s| key.contains(*s))
    };
    !url.query_pairs().any(|(k, _)| secret(&k))
        && !url::form_urlencoded::parse(url.fragment().unwrap_or_default().as_bytes())
            .any(|(k, _)| secret(k.rsplit('?').next().unwrap_or_default()))
}

fn proportions(sizes: &[f64], count: usize) -> bool {
    sizes.len() == count
        && sizes.iter().all(|s| *s > 0. && *s < 1.)
        && (sizes.iter().sum::<f64>() - 1.).abs() < 0.001
}

/// Whether the stacks are whole, apart and in order, and leave the split `slots` slots.
fn stacked(stacks: &[(usize, &[f64])], count: usize, slots: usize) -> bool {
    let mut free = 0;
    let mut spare = 0;
    for (index, sizes) in stacks {
        let end = index.saturating_add(sizes.len());
        if *index < free || end > count || sizes.len() < 2 || !proportions(sizes, sizes.len()) {
            return false;
        }
        free = end;
        spare += sizes.len() - 1;
    }
    slots + spare == count
}

impl Layout {
    fn supported(&self, pages: &[Page], used: &mut HashSet<usize>, mobile: bool) -> bool {
        let Self::Split {
            pages: ids,
            orientation,
            sizes,
            stack,
            stacks,
            focus,
        } = self
        else {
            return false;
        };
        let count = ids.len();
        let pair = stack.iter().map(|s| (s.index, s.sizes.as_slice()));
        let more = stacks.iter().map(|s| (s.index, s.sizes.as_slice()));
        let stacks: Vec<(usize, &[f64])> = pair.chain(more).collect();
        if !(2..=MAX_SPLIT_PANES).contains(&count)
            || *focus >= count
            || !matches!(orientation.as_str(), "horizontal" | "vertical")
            || !proportions(sizes, sizes.len())
            || sizes.len() < 2
            || !stacked(&stacks, count, sizes.len())
            || mobile && (count != 2 || orientation != "horizontal")
            || ids.iter().any(|i| {
                used.contains(i) || pages.get(*i).is_none_or(|p| mobile && p.pin.is_some())
            })
            || ids.iter().collect::<HashSet<_>>().len() != count
        {
            return false;
        }
        used.extend(ids);
        true
    }
}

impl PortableSpace {
    pub fn new(name: String, color: String, icon: Option<String>, theme: Option<Theme>) -> Self {
        Self {
            format: "bay-space".into(),
            version: 1,
            name,
            color,
            icon,
            theme,
            folders: vec![],
            pages: vec![],
            groups: vec![],
            layouts: vec![],
        }
    }

    /// A desktop anchor can name a row deeper in a sibling subtree. Keep the
    /// sibling itself in the file and drop stale, removed or cyclic anchors.
    pub fn anchor_folder(&mut self, index: usize, target: Anchor) {
        let parent = self.folders[index].parent;
        let mut next = match target {
            Anchor::Page(i) => {
                let page = &self.pages[i];
                if page.pin != Some(PinKind::Row) {
                    return;
                }
                if page.folder == parent {
                    self.folders[index].before = Some(target);
                    return;
                }
                page.folder
            }
            Anchor::Folder(i) => Some(i),
        };
        for _ in 0..5 {
            let Some(i) = next else { return };
            next = self.folders[i].parent;
            if next == parent {
                self.folders[index].before = Some(Anchor::Folder(i));
                if !self.valid_anchor(index) {
                    self.folders[index].before = None;
                }
                return;
            }
        }
    }

    fn valid_anchor(&self, index: usize) -> bool {
        let folder = &self.folders[index];
        let mut next = folder.before;
        for _ in 0..self.folders.len() {
            match next {
                None => return true,
                Some(Anchor::Page(i)) => {
                    return self.pages.get(i).is_some_and(|page| {
                        page.pin == Some(PinKind::Row) && page.folder == folder.parent
                    });
                }
                Some(Anchor::Folder(i)) => {
                    let Some(sibling) = self.folders.get(i) else {
                        return false;
                    };
                    if sibling.parent != folder.parent || i == index {
                        return false;
                    }
                    next = sibling.before;
                }
            }
        }
        false
    }

    fn valid(&self) -> bool {
        if self.version != 1
            || self.format != "bay-space"
            || !name(&self.name)
            || !tint(&self.color)
            || self.icon.as_ref().is_some_and(|s| !text(s, 128))
            || self.folders.len() + self.pages.len() + self.groups.len() + self.layouts.len()
                > MAX_ITEMS
        {
            return false;
        }
        if let Some(t) = &self.theme
            && (!(1..=3).contains(&t.colors.len())
                || t.colors.iter().any(|s| {
                    s.len() != 7
                        || !s.starts_with('#')
                        || !s[1..].bytes().all(|b| b.is_ascii_hexdigit())
                })
                || !(0.0..=1.0).contains(&t.intensity)
                || !(0.0..=1.0).contains(&t.grain))
        {
            return false;
        }
        for (i, f) in self.folders.iter().enumerate() {
            if !self.valid_anchor(i)
                || !name(&f.name)
                || f.icon.as_ref().is_some_and(|s| !text(s, 128))
            {
                return false;
            }
            let mut parent = f.parent;
            let mut depth = 1;
            while let Some(index) = parent {
                if depth >= 5 || index >= self.folders.len() {
                    return false;
                }
                depth += 1;
                parent = self.folders[index].parent;
            }
        }
        let mut grouped = HashSet::new();
        self.pages.iter().all(|p| {
            shareable(&p.url)
                && text(&p.title, 2048)
                && p.folder
                    .is_none_or(|i| i < self.folders.len() && p.pin != Some(PinKind::Essential))
        }) && self.groups.iter().all(|g| {
            name(&g.name)
                && g.color.as_deref().is_none_or(tint)
                && g.icon.as_ref().is_none_or(|s| text(s, 128))
                && !g.pages.is_empty()
                && g.pages.iter().all(|i| {
                    self.pages.get(*i).is_some_and(|p| p.pin.is_none()) && grouped.insert(i)
                })
        })
    }

    pub fn parse(document: &str) -> Option<Self> {
        if document.len() > MAX_BYTES {
            return None;
        }
        let file: Self = serde_json::from_str(document).ok()?;
        file.valid().then_some(file)
    }

    /// Keep unsupported panes as ordinary tabs. Invalid references in structural
    /// data (folders or groups) instead reject the entire import.
    pub fn prepare(&mut self, mobile: bool) -> u32 {
        let mut used = HashSet::new();
        let count = self.layouts.len();
        self.layouts
            .retain(|l| l.supported(&self.pages, &mut used, mobile));
        if mobile {
            // Phone pins are unique by address. Make the preview, the applied
            // counts and the reloaded store agree even with duplicate desktop pins.
            let mut pinned = HashSet::new();
            for page in &mut self.pages {
                if page.pin.is_some() && !pinned.insert(&page.url) {
                    page.pin = None;
                }
            }
            for folder in &mut self.folders {
                if matches!(folder.before, Some(Anchor::Page(i)) if self.pages[i].pin.is_none()) {
                    folder.before = None;
                }
            }
        }
        (count - self.layouts.len()) as u32
    }

    pub fn preview(mut self, mobile: bool, skipped: u32) -> Option<SpacePreview> {
        if !self.valid() {
            return None;
        }
        let flattened = self.prepare(mobile);
        let document = serde_json::to_string(&self).ok()?;
        if document.len() > MAX_BYTES {
            return None;
        }
        let pins = self.pages.iter().filter(|p| p.pin.is_some()).count() as u32;
        let (review, addresses): (Vec<_>, Vec<_>) =
            self.pages.into_iter().map(|p| p.url).partition(|address| {
                !address.starts_with("https://")
                    || address.contains(['?', '#', '@'])
                    || Url::parse(address)
                        .is_ok_and(|url| url.path() != "/" || url.port().is_some())
            });
        Some(SpacePreview {
            document,
            name: self.name,
            tabs: (review.len() + addresses.len()) as u32 - pins,
            pins,
            folders: self.folders.len() as u32,
            groups: self.groups.len() as u32,
            layouts: self.layouts.len() as u32,
            skipped,
            flattened,
            review,
            addresses,
        })
    }

    /// Imports are copies. Reserve enough room for a suffix even after the phone
    /// parser applies its 40 UTF-16 unit Space name limit.
    pub fn import_name<'a>(&self, names: impl Iterator<Item = &'a str>, mobile: bool) -> String {
        let existing: HashSet<_> = names.map(|s| s.trim().to_lowercase()).collect();
        let base = self.name.trim();
        let mut n = 1;
        loop {
            let suffix = if n == 1 {
                String::new()
            } else {
                format!(" ({n})")
            };
            let mut candidate = if mobile {
                crate::js::slice(base, 40 - suffix.len())
            } else {
                base.to_owned()
            };
            candidate.push_str(&suffix);
            if !existing.contains(&candidate.to_lowercase()) {
                return candidate;
            }
            n += 1;
        }
    }
}
