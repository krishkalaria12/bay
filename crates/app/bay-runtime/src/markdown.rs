//! File access belongs to the native editor. A web document never supplies a path or a save request.
use crate::easel::{editor::new_item, geometry::Point};
use crate::library::doc::EaselItem;
use crate::library::doc::MAX_EXTENT;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAX_BYTES: usize = 1_000_000;

#[derive(Clone)]
pub struct MarkdownFile {
    path: PathBuf,
    original: String,
}

fn read(path: &Path) -> Result<String, &'static str> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Couldn’t access this Markdown file.")?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return Err("Choose a regular Markdown file up to 1 MB.");
    }
    let mut source = String::new();
    File::open(path)
        .map_err(|_| "Couldn’t open this Markdown file.")?
        .take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut source)
        .map_err(|_| "Couldn’t read this file as UTF-8.")?;
    if source.contains('\0') || source.len() > MAX_BYTES {
        return Err("Choose a UTF-8 Markdown file up to 1 MB.");
    }
    Ok(source)
}

impl MarkdownFile {
    pub fn open(path: PathBuf) -> Result<Self, &'static str> {
        if !path.is_absolute()
            || !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "md" | "markdown" | "mdown" | "mkd"
                )
            })
        {
            return Err("Choose a local Markdown file.");
        }
        let original = read(&path)?;
        Ok(Self { path, original })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn text(&self) -> &str {
        &self.original
    }

    pub fn dirty(&self, draft: &str) -> bool {
        self.original != draft
    }

    /// Stage beside the file, preserving permissions. Leave both the draft and the previous
    /// file intact if the write fails, the source disappeared or another editor changed it.
    pub fn save(&mut self, draft: &str) -> Result<(), &'static str> {
        if !self.dirty(draft) {
            return Ok(());
        }
        if draft.len() > MAX_BYTES || draft.contains('\0') {
            return Err("Save up to 1 MB of UTF-8 text.");
        }
        let fail = "Couldn’t save changes. Check file permissions.";
        let permissions = fs::symlink_metadata(&self.path)
            .map_err(|_| fail)?
            .permissions();
        if permissions.readonly() {
            return Err("This file is read-only.");
        }
        let mut temp =
            tempfile::NamedTempFile::new_in(self.path.parent().ok_or(fail)?).map_err(|_| fail)?;
        temp.write_all(draft.as_bytes()).map_err(|_| fail)?;
        temp.as_file()
            .set_permissions(permissions)
            .map_err(|_| fail)?;
        temp.as_file().sync_all().map_err(|_| fail)?;
        if read(&self.path)? != self.original {
            return Err("File changed on disk. Copy your edits before reopening.");
        }
        temp.persist(&self.path).map_err(|_| fail)?;
        draft.clone_into(&mut self.original);
        Ok(())
    }
}

const NOTE_WIDTH: f64 = 640.;
const ROW_HEIGHT: f64 = 26.;

/// The source becomes plain editable text. Never infer live cards, links or attachments from it. Text too long for one
/// item goes on in the next, to its right: an Easel with an item past the canvas's limit can't be opened again.
pub fn easel_notes(mut new_id: impl FnMut() -> String, source: &str) -> Vec<EaselItem> {
    const MAX_ROWS: usize = (MAX_EXTENT / ROW_HEIGHT) as usize;
    if source.len() > MAX_BYTES || source.trim().is_empty() {
        return Vec::new();
    }
    let mut parts = vec![(String::new(), 0)];
    for line in source.split_inclusive('\n') {
        let rows = line
            .trim_end_matches(['\r', '\n'])
            .chars()
            .count()
            .div_ceil(56)
            .max(1);
        if parts
            .last()
            .is_some_and(|(text, all)| !text.is_empty() && all + rows > MAX_ROWS)
        {
            parts.push((String::new(), 0));
        }
        let (text, all) = parts.last_mut().unwrap();
        text.push_str(line);
        *all += rows;
    }
    parts
        .into_iter()
        .enumerate()
        .map(|(at, (text, rows))| {
            let mut item = new_item(
                new_id(),
                "text",
                Point::new(40. + at as f64 * (NOTE_WIDTH + 40.), 40.),
                NOTE_WIDTH,
                (rows as f64 * ROW_HEIGHT).max(48.),
            );
            item.text = Some(text);
            item.font_size = Some(18.0.into());
            item
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_until_explicit_save_and_undo_clears_warning() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Notes.MD");
        fs::write(&path, "first").unwrap();
        let mut file = MarkdownFile::open(path.clone()).unwrap();
        assert!(!file.dirty("first"));
        assert!(file.dirty("# 第二\n"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        file.save("# 第二\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "# 第二\n");
        assert!(!file.dirty("# 第二\n"));
    }

    #[test]
    fn conflicting_or_failed_saves_keep_the_draft_dirty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.markdown");
        fs::write(&path, "first").unwrap();
        let mut file = MarkdownFile::open(path.clone()).unwrap();
        fs::write(&path, "external").unwrap();
        assert!(file.save("mine").is_err());
        assert!(file.dirty("mine"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        fs::remove_file(&path).unwrap();
        assert!(file.save("mine").is_err());
        assert!(!path.exists());
        assert!(file.dirty("mine"));
    }

    #[test]
    fn refuses_urls_binary_or_non_markdown_files() {
        let dir = tempfile::tempdir().unwrap();
        assert!(MarkdownFile::open("https://example.com/secret.md".into()).is_err());
        for (name, body) in [("file.html", "# heading"), ("file.md", "x\0y")] {
            let path = dir.path().join(name);
            fs::write(&path, body).unwrap();
            assert!(MarkdownFile::open(path).is_err());
        }
    }

    #[test]
    fn easel_carries_text_without_active_content_or_source_address() {
        let source = "# Hi\n<script>bad()</script>\n![pixel](//a)".to_owned();
        let notes = easel_notes(|| "note".into(), &source);
        let [note] = &notes[..] else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(note.kind, "text");
        assert_eq!(note.text.as_ref(), Some(&source));
        assert!(note.url.is_none() && note.path.is_none() && note.source.is_none());
        assert!(note.extra.is_empty());
        assert!(easel_notes(|| "note".into(), " ").is_empty());
    }

    #[test]
    fn a_long_document_makes_an_easel_that_opens_again_with_all_its_text() {
        // As many lines as a file may have, and one line as long as a file may be.
        for source in ["\n".repeat(MAX_BYTES - 1) + "z", "é".repeat(MAX_BYTES / 2)] {
            let mut ids = 0..;
            let notes = easel_notes(|| format!("note-{}", ids.next().unwrap()), &source);
            let text: String = notes.iter().flat_map(|n| n.text.as_deref()).collect();
            assert!(text == source);
            let mut data = crate::library::doc::LibraryData::default();
            data.create_easel("easel".into(), "space", "Markdown", 1.);
            let easel = std::sync::Arc::make_mut(data.easels.get_mut("easel").unwrap());
            easel.items = notes;
            let saved = serde_json::to_value(&*easel).unwrap();
            assert!(crate::library::doc::parse_easel(&saved).as_ref() == Some(&*easel));
        }
    }
}
