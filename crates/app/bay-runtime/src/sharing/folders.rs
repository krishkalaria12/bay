//! Folders that stay shared (lib/sharedFolders.ts, G11): a pinned folder bound to a real directory of link files, which
//! iCloud Drive, Dropbox or any synced folder shares with other people. The three kinds of link file are read
//! (.webloc, .url, .desktop); this Mac writes .webloc.
//!
//! Sync is three-way: what the folder and the directory hold now, against what both held after the last sync. A
//! change on one side only goes to the other; a link changed on both takes the directory's (someone else's) version.

use std::collections::{BTreeMap, HashMap, HashSet};

use bay_state::{DataDir, DocumentError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub url: String,
    pub title: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkFormat {
    Webloc,
    Url,
    Desktop,
}

impl LinkFormat {
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Webloc => "webloc",
            Self::Url => "url",
            Self::Desktop => "desktop",
        }
    }

    /// The format this platform writes (FORMAT).
    pub const fn native() -> Self {
        if cfg!(target_os = "macos") {
            Self::Webloc
        } else if cfg!(target_os = "windows") {
            Self::Url
        } else {
            Self::Desktop
        }
    }
}

const FORMATS: [LinkFormat; 3] = [LinkFormat::Webloc, LinkFormat::Url, LinkFormat::Desktop];

/// The kind of link file a name is (formatOf).
pub fn format_of(name: &str) -> Option<LinkFormat> {
    let lower = name.to_lowercase();
    FORMATS
        .into_iter()
        .find(|f| lower.ends_with(&format!(".{}", f.extension())))
}

/// The title a link file's name gives it: the name without its extension (titleOf).
pub fn title_of(name: &str) -> String {
    let base = format_of(name).map_or(name, |f| &name[..name.len() - f.extension().len() - 1]);
    base.trim().to_owned()
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn unescape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(end) = rest.find(';').filter(|e| *e <= 12) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = rest[1..end].to_lowercase();
        let decoded = match name.as_str() {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n if n.starts_with("#x") => u32::from_str_radix(&n[2..], 16)
                .ok()
                .and_then(char::from_u32),
            n if n.starts_with('#') => n[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match decoded {
            Some(c) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// An INI-style file's value for `key` in `[section]` (.url and .desktop files).
fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.len() >= 2 && line.starts_with('[') && line.ends_with(']') {
            inside = line[1..line.len() - 1].eq_ignore_ascii_case(section);
            continue;
        }
        if let Some(eq) = line.find('=').filter(|eq| *eq > 0)
            && inside
            && line[..eq].trim().eq_ignore_ascii_case(key)
        {
            return Some(line[eq + 1..].trim().to_owned());
        }
    }
    None
}

fn web_address(url: Option<String>) -> Option<String> {
    let url = url?;
    let lower = url.to_lowercase();
    ["http://", "https://", "file://"]
        .iter()
        .any(|p| lower.starts_with(p))
        .then_some(url)
}

/// A link file's address and title (parseLink); none for one that isn't a web link.
pub fn parse_link(name: &str, text: &str) -> Option<Link> {
    let format = format_of(name)?;
    let mut title = title_of(name);
    let url = match format {
        LinkFormat::Webloc => {
            let lower = text.to_ascii_lowercase();
            let key = lower.find("<key>")?;
            let after_key = &lower[key..];
            let close = after_key.find("</key>")?;
            (after_key[5..close].trim() == "url")
                .then(|| {
                    let from = key + close + 6;
                    let open = lower[from..].find("<string>")? + from + 8;
                    lower[from..open - 8].trim().is_empty().then_some(())?;
                    let end = lower[open..].find("</string>")? + open;
                    Some(unescape_xml(text[open..end].trim()))
                })
                .flatten()
        }
        LinkFormat::Url => ini_value(text, "InternetShortcut", "URL"),
        LinkFormat::Desktop => {
            if ini_value(text, "Desktop Entry", "Type")
                .map(|t| t.to_lowercase())
                .as_deref()
                != Some("link")
            {
                return None;
            }
            if let Some(name) = ini_value(text, "Desktop Entry", "Name").filter(|n| !n.is_empty()) {
                title = name;
            }
            ini_value(text, "Desktop Entry", "URL")
        }
    };
    let url = web_address(url)?;
    Some(Link {
        title: if title.is_empty() { url.clone() } else { title },
        url,
    })
}

/// A link as the file `format` writes (linkText).
pub fn link_text(link: &Link, format: LinkFormat) -> String {
    match format {
        LinkFormat::Url => format!("[InternetShortcut]\r\nURL={}\r\n", link.url),
        LinkFormat::Desktop => format!(
            "[Desktop Entry]\nVersion=1.0\nType=Link\nName={}\nURL={}\nIcon=text-html\n",
            link.title.replace(['\r', '\n'], " "),
            link.url
        ),
        LinkFormat::Webloc => [
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#,
            r#"<plist version="1.0">"#,
            "<dict>",
            "\t<key>URL</key>",
            &format!("\t<string>{}</string>", escape_xml(&link.url)),
            "</dict>",
            "</plist>",
            "",
        ]
        .join("\n"),
    }
}

/// The longest a link file's name is before its extension, in bytes: a name holds 255, and the extension, a number for a
/// taken name and what `replace_file` adds to its draft's name take the rest.
const MAX_BASE: usize = 210;

/// A file name for a link's title, safe on every platform and not already `taken` (compared ignoring case).
pub fn file_name_for(title: &str, format: LinkFormat, taken: &HashSet<String>) -> String {
    let replaced: String = title
        .chars()
        .map(|c| {
            if (c as u32) < 0x20 || c as u32 == 0x7f || "/\\:*?\"<>|".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let mut base: String = trimmed.chars().take(100).collect();
    base.truncate(base.floor_char_boundary(MAX_BASE));
    base.truncate(base.trim_end_matches([' ', '.']).len());
    if base.is_empty() {
        base = "Link".into();
    }
    let lower: HashSet<String> = taken.iter().map(|n| n.to_lowercase()).collect();
    (1..)
        .map(|n| {
            if n == 1 {
                format!("{base}.{}", format.extension())
            } else {
                format!("{base} {n}.{}", format.extension())
            }
        })
        .find(|name| !lower.contains(&name.to_lowercase()))
        .unwrap_or_default()
}

/// A link both sides held after the last sync, and the tab it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownLink {
    pub url: String,
    pub title: String,
    pub tab_id: String,
}

/// What both sides held after the last sync, by file name.
pub type Known = BTreeMap<String, KnownLink>;

/// A pinned row of the folder, as a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderTab {
    pub id: String,
    pub url: String,
    pub title: String,
}

/// A link file in the directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryLink {
    pub name: String,
    pub url: String,
    pub title: String,
}

/// A file to write: its name, its link, the tab it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteFile {
    pub name: String,
    pub url: String,
    pub title: String,
    pub tab_id: String,
    /// The directory had no file of this name, so writing it must not replace one.
    pub new: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncPlan {
    /// New tabs for links that appeared in the directory.
    pub add_tabs: Vec<DirectoryLink>,
    pub remove_tabs: Vec<String>,
    /// (tab, address, title)
    pub update_tabs: Vec<(String, String, String)>,
    pub write_files: Vec<WriteFile>,
    pub remove_files: Vec<String>,
    /// What both hold once it's done; added tabs are filled in by name once they exist.
    pub known: Known,
}

impl SyncPlan {
    /// Whether it changes anything (planChanges).
    pub fn changes(&self) -> bool {
        !(self.add_tabs.is_empty()
            && self.remove_tabs.is_empty()
            && self.update_tabs.is_empty()
            && self.write_files.is_empty()
            && self.remove_files.is_empty())
    }
}

fn known(url: &str, title: &str, tab_id: &str) -> KnownLink {
    KnownLink {
        url: url.to_owned(),
        title: title.to_owned(),
        tab_id: tab_id.to_owned(),
    }
}

/// What the file `name` reads as once a link is written to it: its title is the name's, or as much of the link's as the
/// format keeps.
fn exported_link(name: &str, url: &str, title: &str) -> Option<Link> {
    let link = Link {
        url: url.to_owned(),
        title: title.to_owned(),
    };
    parse_link(name, &link_text(&link, format_of(name)?))
}

fn matches_export(file: &DirectoryLink, url: &str, title: &str) -> bool {
    exported_link(&file.name, url, title)
        .is_some_and(|expected| file.url == expected.url && file.title == expected.title)
}

impl SyncPlan {
    /// The tab goes to the file `name`, which both then hold.
    fn write_tab(&mut self, name: String, tab: &FolderTab, new: bool) {
        self.write_files.push(WriteFile {
            name: name.clone(),
            url: tab.url.clone(),
            title: tab.title.clone(),
            tab_id: tab.id.clone(),
            new,
        });
        self.known
            .insert(name, known(&tab.url, &tab.title, &tab.id));
    }
}

/// The three-way sync (planSync). `others`: the names in the directory that aren't links Bay reads, which it leaves alone.
pub fn plan_sync(
    was: &Known,
    files: &[DirectoryLink],
    tabs: &[FolderTab],
    format: LinkFormat,
    others: &[String],
) -> SyncPlan {
    let mut plan = SyncPlan::default();
    let file_by_name: HashMap<&str, &DirectoryLink> =
        files.iter().map(|f| (f.name.as_str(), f)).collect();
    let tab_by_id: HashMap<&str, &FolderTab> = tabs.iter().map(|t| (t.id.as_str(), t)).collect();
    let mut seen_files = HashSet::new();
    let mut seen_tabs = HashSet::new();
    let mut taken: HashSet<String> = files
        .iter()
        .map(|f| &f.name)
        .chain(others)
        .cloned()
        .collect();
    // A link gone from the directory whose tab changed here since gets its file back under its own name.
    taken.extend(was.iter().filter_map(|(name, before)| {
        let changed = tab_by_id
            .get(before.tab_id.as_str())
            .is_some_and(|t| t.url != before.url || t.title != before.title);
        (changed && !file_by_name.contains_key(name.as_str())).then(|| name.clone())
    }));
    // A previous attempt may have exported some links before a later write or Trash failed.
    // Recognize those exact exports without treating them as new collaborators' tabs.
    let was_by_tab: HashMap<&str, (&String, &KnownLink)> = was
        .iter()
        .map(|(name, link)| (link.tab_id.as_str(), (name, link)))
        .collect();
    let mut files_by_url: HashMap<&str, Vec<&DirectoryLink>> = HashMap::new();
    for file in files {
        files_by_url.entry(&file.url).or_default().push(file);
    }
    let mut exported: HashMap<&str, &DirectoryLink> = HashMap::new();
    for tab in tabs {
        let before = was_by_tab.get(tab.id.as_str()).copied();
        if before.is_some_and(|(_, old)| old.url == tab.url && old.title == tab.title)
            || before.is_some_and(|(name, old)| {
                file_by_name
                    .get(name.as_str())
                    .is_some_and(|file| !matches_export(file, &old.url, &old.title))
            })
        {
            continue;
        }
        let Some(candidates) = files_by_url.get(tab.url.as_str()) else {
            continue;
        };
        for file in candidates {
            if seen_files.contains(&file.name)
                || was.get(&file.name).is_some_and(|old| old.tab_id != tab.id)
            {
                continue;
            }
            let expected = if let Some((name, _)) = before.filter(|(_, old)| old.title == tab.title)
            {
                name.clone()
            } else {
                let others: HashSet<String> = taken
                    .iter()
                    .filter(|name| {
                        *name != &file.name && before.is_none_or(|(old_name, _)| *name != old_name)
                    })
                    .cloned()
                    .collect();
                let format = before
                    .and_then(|(name, _)| format_of(name))
                    .unwrap_or(format);
                file_name_for(&tab.title, format, &others)
            };
            if file.name == expected && matches_export(file, &tab.url, &tab.title) {
                exported.insert(tab.id.as_str(), *file);
                seen_files.insert(file.name.clone());
                seen_tabs.insert(tab.id.clone());
                plan.known
                    .insert(file.name.clone(), known(&tab.url, &tab.title, &tab.id));
                break;
            }
        }
    }
    for (name, before) in was {
        let file = file_by_name.get(name.as_str()).copied();
        let tab = tab_by_id.get(before.tab_id.as_str()).copied();
        if file.is_some() {
            seen_files.insert(name.clone());
        }
        if let Some(tab) = tab {
            seen_tabs.insert(tab.id.clone());
            if let Some(exported) = exported.get(tab.id.as_str()) {
                if exported.name != *name && file.is_some() {
                    plan.remove_files.push(name.clone());
                }
                continue;
            }
        }
        let file_changed = file.is_some_and(|f| !matches_export(f, &before.url, &before.title));
        let tab_changed = tab.is_some_and(|t| t.url != before.url || t.title != before.title);
        match (file, tab) {
            (None, None) => {}
            // Removed from the directory: the tab goes, unless it changed here since.
            (None, Some(tab)) => {
                if tab_changed {
                    plan.write_tab(name.clone(), tab, true);
                } else {
                    plan.remove_tabs.push(tab.id.clone());
                }
            }
            // Removed from the folder: the file goes, unless someone changed it since.
            (Some(file), None) => {
                if file_changed {
                    plan.add_tabs.push(file.clone());
                } else {
                    plan.remove_files.push(name.clone());
                }
            }
            (Some(file), Some(tab)) => {
                if file_changed {
                    // The title is the tab's own unless someone gave the file another: its name can't hold every one.
                    let title = exported_link(name, &before.url, &before.title)
                        .filter(|link| link.title == file.title)
                        .map_or(&file.title, |_| &before.title);
                    plan.update_tabs
                        .push((tab.id.clone(), file.url.clone(), title.clone()));
                    plan.known
                        .insert(name.clone(), known(&file.url, title, &tab.id));
                } else if tab_changed {
                    // A file's name is its title: a renamed tab renames its file.
                    let renamed = if tab.title == before.title {
                        name.clone()
                    } else {
                        let others: HashSet<String> =
                            taken.iter().filter(|n| *n != name).cloned().collect();
                        file_name_for(&tab.title, format_of(name).unwrap_or(format), &others)
                    };
                    let new = renamed != *name;
                    if new {
                        plan.remove_files.push(name.clone());
                        taken.insert(renamed.clone());
                    }
                    plan.write_tab(renamed, tab, new);
                } else {
                    plan.known.insert(name.clone(), before.clone());
                }
            }
        }
    }
    for file in files {
        if !seen_files.contains(&file.name) {
            plan.add_tabs.push(file.clone());
        }
    }
    for tab in tabs {
        if seen_tabs.contains(&tab.id) {
            continue;
        }
        let name = file_name_for(&tab.title, format, &taken);
        taken.insert(name.clone());
        plan.write_tab(name, tab, true);
    }
    plan
}

/// One folder's binding: its directory, the directory's name, and what both held after the last sync.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub path: String,
    pub name: String,
    pub known: Known,
}

/// shared-folders.json: each bound pinned folder's binding. This computer's own; it never syncs.
pub const BINDINGS: &str = "shared-folders.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct BindingsDoc {
    folders: BTreeMap<String, Binding>,
}

/// The bindings the data folder holds; none when there's no document. One that can't be read is an error, and nothing may
/// be written over it.
pub fn load_bindings(dir: &DataDir) -> Result<BTreeMap<String, Binding>, DocumentError> {
    let Some(text) = dir.read(BINDINGS)? else {
        return Ok(BTreeMap::new());
    };
    let mut doc: BindingsDoc =
        serde_json::from_str(&text).map_err(|source| DocumentError::Unreadable {
            name: BINDINGS.to_owned(),
            source,
        })?;
    doc.folders.retain(|_, binding| !binding.path.is_empty());
    Ok(doc.folders)
}

pub fn bindings_json(folders: &BTreeMap<String, Binding>) -> String {
    serde_json::json!({ "folders": folders }).to_string()
}

/// A folder's pinned rows as links (folderTabs): the page each is pinned at, and its name.
pub fn folder_tabs(b: &bay_state::Browser, folder_id: &str) -> Vec<FolderTab> {
    b.tabs
        .values()
        .filter(|t| t.folder_id.as_deref() == Some(folder_id) && t.pinned_row == Some(true))
        .map(|t| {
            let url = t.pinned_url.clone().unwrap_or_else(|| t.url.clone());
            let title = [
                t.custom_title.as_deref(),
                Some(t.title.as_str()),
                Some(url.as_str()),
            ]
            .into_iter()
            .flatten()
            .find(|s| !s.is_empty())
            .unwrap_or(&t.url)
            .to_owned();
            FolderTab {
                id: t.id.clone(),
                url,
                title,
            }
        })
        .collect()
}

/// The folder's tabs as one string, to tell when they changed (signature).
pub fn signature(tabs: &[FolderTab]) -> String {
    let mut parts: Vec<String> = tabs
        .iter()
        .map(|t| format!("{}\u{0}{}\u{0}{}", t.id, t.url, t.title))
        .collect();
    parts.sort();
    parts.join("\u{1}")
}

/// What a shared folder shows in its menu (SharedFolderStatus).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FolderStatus {
    Synced,
    Syncing,
    Paused,
    /// The person stopped it, and that couldn't be saved.
    Stopped,
    Missing,
    Inaccessible,
}

/// The menu item's title for a bound folder (sharedFolderItems).
pub fn status_title(status: FolderStatus, name: &str) -> String {
    match status {
        FolderStatus::Missing | FolderStatus::Inaccessible => {
            format!("Shared Folder Missing: {name}")
        }
        FolderStatus::Paused => format!("Shared Folder (Turned Off by Bay): {name}"),
        FolderStatus::Stopped => format!("Shared Folder (Stopped): {name}"),
        _ => format!("Shared Folder: {name}"),
    }
}

/// A name a link file in a shared folder may have (SharedFolderFiles.validName).
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && format_of(name).is_some()
        && name
            .chars()
            .all(|c| c as u32 >= 0x20 && !"/\\:*?\"<>|".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a() -> Link {
        Link {
            url: "https://a.example/".into(),
            title: "A".into(),
        }
    }

    fn file(name: &str, url: &str, title: &str) -> DirectoryLink {
        DirectoryLink {
            name: name.into(),
            url: url.into(),
            title: title.into(),
        }
    }

    fn tab(id: &str, url: &str, title: &str) -> FolderTab {
        FolderTab {
            id: id.into(),
            url: url.into(),
            title: title.into(),
        }
    }

    fn was(entries: &[(&str, &str, &str, &str)]) -> Known {
        entries
            .iter()
            .map(|(name, url, title, tab)| ((*name).to_owned(), known(url, title, tab)))
            .collect()
    }

    #[test]
    fn each_kind_of_link_file_reads_back_what_it_writes() {
        for format in FORMATS {
            let link = Link {
                url: "https://a.example/?q=1&r=<2>".into(),
                title: "A & B".into(),
            };
            let name = format!("A & B.{}", format.extension());
            assert_eq!(
                parse_link(&name, &link_text(&link, format)),
                Some(link),
                "{format:?}"
            );
        }
    }

    #[test]
    fn webloc_unicode_urls_keep_their_original_byte_offsets() {
        let url = format!("https://example.com/{}", "İȺ".repeat(40));
        let link = Link {
            url,
            title: "Unicode".into(),
        };
        assert_eq!(
            parse_link("Unicode.webloc", &link_text(&link, LinkFormat::Webloc)),
            Some(link)
        );
    }

    #[test]
    fn links_from_other_apps_and_files_that_arent_web_links() {
        assert_eq!(
            parse_link(
                "Docs.url",
                "[InternetShortcut]\r\nIDList=\r\nURL=https://docs.example/\r\nIconIndex=0"
            ),
            Some(Link {
                url: "https://docs.example/".into(),
                title: "Docs".into()
            })
        );
        assert_eq!(
            parse_link(
                "x.desktop",
                "[Desktop Entry]\nType=Link\nName=Wiki\nURL=https://wiki.example/"
            ),
            Some(Link {
                url: "https://wiki.example/".into(),
                title: "Wiki".into()
            })
        );
        assert_eq!(
            parse_link(
                "app.desktop",
                "[Desktop Entry]\nType=Application\nExec=rm -rf ~"
            ),
            None
        );
        assert_eq!(
            parse_link("js.url", "[InternetShortcut]\nURL=javascript:alert(1)"),
            None
        );
        assert_eq!(parse_link("bin.webloc", "bplist00\u{0}\u{1}"), None);
        assert_eq!(parse_link("notes.txt", "https://a.example/"), None);
    }

    #[test]
    fn file_names_are_safe_everywhere_and_never_clash() {
        let none = HashSet::new();
        assert_eq!(
            file_name_for("a/b:c*?\"<>|", LinkFormat::Url, &none),
            "a b c.url"
        );
        assert_eq!(
            file_name_for(
                "A",
                LinkFormat::Webloc,
                &HashSet::from(["a.webloc".to_owned()])
            ),
            "A 2.webloc"
        );
        assert_eq!(
            file_name_for("...", LinkFormat::Desktop, &none),
            "Link.desktop"
        );
        assert!(valid_file_name("A 2.webloc"));
        assert!(
            !valid_file_name(".hidden.url")
                && !valid_file_name("a/b.url")
                && !valid_file_name("a.txt")
        );
    }

    #[test]
    fn a_change_on_one_side_goes_to_the_other() {
        let known = was(&[
            ("A.webloc", "https://a.example/", "A", "t1"),
            ("B.webloc", "https://b.example/", "B", "t2"),
        ]);
        let files = [
            file("A.webloc", "https://a.example/", "A"),
            file("C.webloc", "https://c.example/", "C"),
        ];
        let tabs = [
            tab("t1", "https://a.example/", "A"),
            tab("t2", "https://b.example/", "B"),
            tab("t3", "https://d.example/", "D"),
        ];
        let plan = plan_sync(&known, &files, &tabs, LinkFormat::Webloc, &[]);
        // B left the directory: its tab goes. C arrived: a tab for it. D is new here: a file for it.
        assert_eq!(plan.remove_tabs, ["t2"]);
        assert_eq!(plan.add_tabs, [file("C.webloc", "https://c.example/", "C")]);
        assert_eq!(
            plan.write_files,
            [WriteFile {
                name: "D.webloc".into(),
                url: "https://d.example/".into(),
                title: "D".into(),
                tab_id: "t3".into(),
                new: true
            }]
        );
        assert_eq!(
            plan.known.keys().collect::<Vec<_>>(),
            ["A.webloc", "D.webloc"]
        );
    }

    #[test]
    fn a_confirmed_file_never_absorbs_a_second_identical_tab() {
        let known = was(&[("A.url", "https://a.example/", "A", "t1")]);
        let files = [file("A.url", "https://a.example/", "A")];
        let tabs = [
            tab("t1", "https://a.example/", "A"),
            tab("t2", "https://a.example/", "A"),
        ];
        let plan = plan_sync(&known, &files, &tabs, LinkFormat::Url, &[]);
        assert_eq!(plan.known["A.url"].tab_id, "t1");
        assert_eq!(plan.write_files.len(), 1);
        assert_eq!(plan.write_files[0].tab_id, "t2");
        assert_eq!(plan.write_files[0].name, "A 2.url");
    }

    // 632727cee: replay any subset of completed writes, in reverse directory order.
    #[test]
    fn retry_only_exports_missing_tabs_even_when_addresses_repeat() {
        let tabs: Vec<_> = (0..4)
            .map(|i| {
                tab(
                    &format!("t{i}"),
                    "https://same.example/",
                    &format!("Page {i}"),
                )
            })
            .collect();
        for format in FORMATS {
            let first = plan_sync(&Known::new(), &[], &tabs, format, &[]);
            assert_eq!(first.write_files.len(), tabs.len());
            for mask in 1..(1 << tabs.len()) {
                let mut files = Vec::new();
                let mut missing = Vec::new();
                for (i, write) in first.write_files.iter().enumerate() {
                    if mask & (1 << i) == 0 {
                        missing.push(write.clone());
                    } else {
                        let link = Link {
                            url: write.url.clone(),
                            title: write.title.clone(),
                        };
                        let parsed = parse_link(&write.name, &link_text(&link, format)).unwrap();
                        files.push(file(&write.name, &parsed.url, &parsed.title));
                    }
                }
                files.reverse();
                // A collaborator happened to share the same URL under a different name.
                let other = file(
                    &format!("Other.{}", format.extension()),
                    &tabs[0].url,
                    "Other",
                );
                files.insert(0, other.clone());
                let retry = plan_sync(&Known::new(), &files, &tabs, format, &[]);
                assert_eq!(
                    retry,
                    SyncPlan {
                        add_tabs: vec![other],
                        write_files: missing,
                        known: first.known.clone(),
                        ..Default::default()
                    },
                    "{format:?} mask {mask}"
                );
            }
        }
    }

    #[test]
    fn a_partially_exported_rename_retries_trash_without_importing_or_renaming_again() {
        let known = was(&[("A.url", "https://a.example/", "A", "t1")]);
        let tabs = [tab("t1", "https://a.example/", "Alpha")];
        let files = [
            file("A.url", "https://a.example/", "A"),
            file("Alpha.url", "https://a.example/", "Alpha"),
        ];
        let retry = plan_sync(&known, &files, &tabs, LinkFormat::Url, &[]);
        assert!(retry.add_tabs.is_empty());
        assert!(retry.write_files.is_empty());
        assert!(retry.remove_tabs.is_empty());
        assert_eq!(retry.remove_files, ["A.url"]);
        assert_eq!(
            retry.known,
            was(&[("Alpha.url", "https://a.example/", "Alpha", "t1")])
        );
        let still_failed = plan_sync(&known, &files, &tabs, LinkFormat::Url, &[]);
        assert_eq!(still_failed, retry);
        assert!(!plan_sync(&retry.known, &files[1..], &tabs, LinkFormat::Url, &[]).changes());
    }

    #[test]
    fn a_tab_removed_here_removes_its_file_unless_someone_changed_the_file_since() {
        let known = was(&[("A.url", "https://a.example/", "A", "t1")]);
        let same = [file("A.url", &a().url, &a().title)];
        assert_eq!(
            plan_sync(&known, &same, &[], LinkFormat::Url, &[]).remove_files,
            ["A.url"]
        );
        let changed = [file("A.url", "https://a2.example/", "A")];
        assert_eq!(
            plan_sync(&known, &changed, &[], LinkFormat::Url, &[])
                .add_tabs
                .len(),
            1
        );
    }

    #[test]
    fn an_address_changed_in_the_directory_updates_the_tab_and_a_renamed_tab_renames_its_file() {
        let known = was(&[("A.url", "https://a.example/", "A", "t1")]);
        let moved = plan_sync(
            &known,
            &[file("A.url", "https://a2.example/", "A")],
            &[tab("t1", "https://a.example/", "A")],
            LinkFormat::Url,
            &[],
        );
        assert_eq!(
            moved.update_tabs,
            [("t1".into(), "https://a2.example/".into(), "A".into())]
        );
        let renamed = plan_sync(
            &known,
            &[file("A.url", "https://a.example/", "A")],
            &[tab("t1", "https://a.example/", "Alpha")],
            LinkFormat::Url,
            &[],
        );
        assert_eq!(renamed.remove_files, ["A.url"]);
        assert_eq!(renamed.write_files[0].name, "Alpha.url");
        let still = plan_sync(
            &known,
            &[file("A.url", "https://a.example/", "A")],
            &[tab("t1", "https://a.example/", "A")],
            LinkFormat::Url,
            &[],
        );
        assert!(!still.changes());
    }

    #[test]
    fn a_title_a_file_name_cant_hold_is_not_read_as_a_rename() {
        for (format, name) in [
            (LinkFormat::Url, "A B.url"),
            (LinkFormat::Webloc, "A B.webloc"),
            (LinkFormat::Desktop, "A B.desktop"),
        ] {
            let tabs = [tab("t1", "https://a.example/", "A/B")];
            let first = plan_sync(&Known::new(), &[], &tabs, format, &[]);
            assert_eq!(first.write_files[0].name, name);
            let on_disk = |url: &str| {
                let link = exported_link(name, url, "A/B").unwrap();
                [file(name, &link.url, &link.title)]
            };
            let same = on_disk("https://a.example/");
            assert!(!plan_sync(&first.known, &same, &tabs, format, &[]).changes());
            // An address changed here goes to the file; one changed there comes here and leaves the title alone.
            let moved = [tab("t1", "https://a2.example/", "A/B")];
            let out = plan_sync(&first.known, &same, &moved, format, &[]);
            assert!(out.update_tabs.is_empty());
            assert_eq!(out.write_files[0].url, "https://a2.example/");
            let there = on_disk("https://a3.example/");
            let back = plan_sync(&first.known, &there, &tabs, format, &[]);
            assert_eq!(
                back.update_tabs,
                [("t1".into(), "https://a3.example/".into(), "A/B".into())]
            );
            assert!(
                !plan_sync(
                    &back.known,
                    &there,
                    &[tab("t1", "https://a3.example/", "A/B")],
                    format,
                    &[]
                )
                .changes()
            );
        }
    }

    #[test]
    fn a_file_written_again_keeps_its_name_from_a_new_tab() {
        let known = was(&[("A.url", "https://a.example/", "A", "t1")]);
        let tabs = [
            tab("t1", "https://a2.example/", "A"),
            tab("t2", "https://b.example/", "A"),
        ];
        let plan = plan_sync(&known, &[], &tabs, LinkFormat::Url, &[]);
        let names: Vec<_> = plan.write_files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["A.url", "A 2.url"]);
        assert_eq!(plan.known["A.url"].tab_id, "t1");
        assert_eq!(plan.known["A 2.url"].tab_id, "t2");
    }

    #[test]
    fn long_names_are_cut_between_characters_and_fit_with_their_draft() {
        let taken = HashSet::from([format!("{}.desktop", "漢".repeat(70)).to_lowercase()]);
        for title in [
            "漢".repeat(90),
            "🙂".repeat(90),
            format!("a{}", "漢".repeat(90)),
        ] {
            let name = file_name_for(&title, LinkFormat::Desktop, &taken);
            assert!(valid_file_name(&name) && name.len() <= 230, "{name}");
            assert!(title.starts_with(title_of(&name).trim_end_matches(" 2")));
        }
        assert_eq!(
            file_name_for(&"a".repeat(100), LinkFormat::Url, &taken),
            format!("{}.url", "a".repeat(100))
        );
    }

    #[test]
    fn the_bindings_document_reads_back_and_a_damaged_one_is_an_error() {
        let mut folders = BTreeMap::new();
        folders.insert(
            "pf-1".to_owned(),
            Binding {
                path: "/Users/a/Shared".into(),
                name: "Shared".into(),
                known: was(&[("A.webloc", "https://a.example/", "A", "t1")]),
            },
        );
        let root = tempfile::tempdir().unwrap();
        let dir = DataDir::new(root.path());
        assert!(load_bindings(&dir).unwrap().is_empty());
        dir.write(BINDINGS, &bindings_json(&folders)).unwrap();
        assert_eq!(load_bindings(&dir).unwrap(), folders);
        for damaged in ["[]", "{\"folders\": {\"pf-1\": {\"pa", ""] {
            dir.write(BINDINGS, damaged).unwrap();
            assert!(load_bindings(&dir).is_err());
        }
        std::fs::remove_file(root.path().join(BINDINGS)).unwrap();
        std::fs::create_dir(root.path().join(BINDINGS)).unwrap();
        assert!(load_bindings(&dir).is_err());
    }
}
