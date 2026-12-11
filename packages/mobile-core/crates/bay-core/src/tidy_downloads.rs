//! Tidy Downloads without the cloud (@bay/core tidyDownloads.ts): a readable name from a download's file and the page
//! it came from. `IMG_20261024_8812.pdf` on a page called "Q3 2026 Report" becomes "Q3 2026 Report.pdf". Nothing is
//! renamed here; the app does that and offers the way back. Deterministic: the on-device model only refines it.

use std::sync::LazyLock;

use fancy_regex::Regex as Fancy;
use regex::Regex;

use crate::input::{fancy, pattern};

/// What a download is called, and the page it came from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TidyNameInput {
    pub filename: String,
    pub page_title: Option<String>,
    pub page_url: Option<String>,
    pub mime_type: Option<String>,
}

/// Where a tidy name's words came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TidyBasis {
    File,
    Page,
}

/// A readable name: the whole filename, its stem and extension.
#[derive(Clone, Debug, PartialEq)]
pub struct TidyName {
    pub filename: String,
    pub stem: String,
    pub extension: String,
    pub basis: TidyBasis,
}

/// A file's name split at its extension; an archive keeps its whole `.tar.gz`.
#[derive(Clone, Debug, PartialEq)]
pub struct FilenameParts {
    pub stem: String,
    pub extension: String,
}

macro_rules! re {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| pattern($source));
    };
}
macro_rules! fre {
    ($name:ident, $source:expr) => {
        static $name: LazyLock<Fancy> = LazyLock::new(|| fancy($source));
    };
}

re!(
    COMPOUND_EXTENSION,
    r"(?i)\.(tar\.(?:gz|bz2|xz|zst)|tbz2|txz)$"
);
re!(SIMPLE_EXTENSION, r"(?i)\.([a-z0-9]{1,10})$");

fre!(
    UUID,
    r"(?i)(?<![0-9a-f])[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?![0-9a-f])"
);
fre!(HEX, r"(?i)(?<![0-9a-f])[0-9a-f]{12,}(?![0-9a-f])");
re!(
    DATE,
    r"(?:19|20)[0-9]{2}[-_.]?(?:0[1-9]|1[0-2])[-_.]?(?:0[1-9]|[12][0-9]|3[01])"
);
fre!(EPOCH, r"(?<![0-9])[0-9]{10,13}(?![0-9])");
fre!(LONG_NUMBER, r"(?<![0-9])[0-9]{5,}(?![0-9])");
fre!(
    CAMERA,
    r"(?i)(?:^|[^a-z0-9])(?:img|dscf?|pxl|gopr|dji)[\s_-]?[0-9]+(?=$|[^a-z0-9])"
);
re!(
    SCREENSHOT,
    r"(?i)(?:^|[^a-z0-9])(?:screenshot|screen shot|cleanshot|snip|screen recording)(?:$|[^a-z0-9])(?:\s*(?:at\s+)?[0-9][0-9\s.:_-]*)?"
);
fre!(
    VERSION,
    r"(?i)(?:^|[^a-z0-9])(?:v|ver|version)[\s._-]?[0-9]+(?=$|[^a-z0-9․])"
);
re!(DUPLICATE, r"\s*\([0-9]+\)\s*$");
fre!(
    DOTTED_VERSION,
    r"(?<![0-9.])[0-9]+(?:\.[0-9]+){1,3}(?![0-9.])"
);
const VERSION_DOT: char = '․';
fre!(
    NOISY_WORD,
    r"(?i)(?:^|[\s._-])(?:final|copy|untitled|original|download|export|output|tmp|temp|image|images|photo|photos|pic|pics|picture|file|files|document|scan)(?=$|[\s._-])"
);
re!(TRAILING_BYLINE, r"(?i)\s+(?:by|from)\s+[^|—–]{1,48}$");
re!(
    SCREENSHOT_NAME,
    r"(?i)(?:^|[^a-z0-9])(?:screenshot|screen shot|cleanshot|snip|screen recording)(?:$|[^a-z0-9])"
);
fre!(
    CAMERA_NAME,
    r"(?i)(?:^|[^a-z0-9])(?:img|dscf?|pxl|gopr|dji)[\s._-]?[0-9]+(?=$|[^a-z0-9])"
);
fre!(
    VERSION_NAME,
    r"(?i)(?:^|[\s._-])(?:v|ver|version)[\s._-]?[0-9]+(?=$|[\s._-])"
);
re!(
    SCREENSHOT_WORD,
    r"(?i)(?:^|[\s._-])(?:screenshot|screen shot|cleanshot|snip)(?:$|[\s._-])"
);
re!(SHORT_COUNTER, r"(?:^|[\s._-])[0-9]{1,3}(?:$|[\s._-])");
re!(SLUG, r"(?i)[a-z]{2,}-[a-z0-9]");
re!(HANDLE, r"(?i)^([a-z]{8,})[._]");
re!(WORD_BREAKS, r"[._\s-]+");
re!(CAMEL, r"([a-z])([A-Z])");
re!(SEPARATORS, r"[._~-]+");
re!(NOT_WORD, r"[^\p{L}\p{N}\p{M}'’ ․]+");
re!(SPACES, r"\s+");
re!(COUNTER_PREFIX, r"^\([0-9]+\)\s*");
re!(
    DOWNLOAD_PREFIX,
    r"(?i)^(?:Download|Downloading)\s*[-–—:]?\s+"
);
re!(TITLE_PARTS, r"\s+(?:[|•·]|[—–])\s+|\s+-\s+");
re!(
    DOWNLOAD_SUFFIX,
    r"(?i)\s*[-–—|]\s*(?:Download|Downloads|PDF|PDFs?)\s*$"
);
re!(
    TITLE_EXTENSION,
    r"(?i)\.(?:pdf|zip|png|jpe?g|gif|webp|avif|svg|mp4|mov|webm|mp3|m4a|wav|docx?|xlsx?|pptx?|txt|md|csv)$"
);
re!(STEM_END, r"[\s\-–—,.;:]+$");
fre!(DUPLICATE_SUFFIX, r"\s*\([0-9]+\)(?=\.[^.]*$|$)");

const SMALL_WORDS: &[&str] = &[
    "a", "an", "and", "as", "at", "but", "by", "for", "from", "in", "into", "of", "on", "or",
    "the", "to", "vs", "with",
];

const NOISE_WORDS: &[&str] = &[
    "img",
    "image",
    "images",
    "photo",
    "photos",
    "pic",
    "pics",
    "picture",
    "screenshot",
    "screen",
    "shot",
    "capture",
    "untitled",
    "download",
    "downloads",
    "document",
    "doc",
    "file",
    "files",
    "original",
    "final",
    "copy",
    "new",
    "edit",
    "edited",
    "export",
    "output",
    "tmp",
    "temp",
    "version",
    "ver",
];

const GENERIC_NAMES: &[&str] = &[
    "download",
    "downloads",
    "file",
    "files",
    "document",
    "documents",
    "image",
    "images",
    "photo",
    "photos",
    "picture",
    "pictures",
    "untitled",
    "screenshot",
    "original",
    "export",
    "output",
    "attachment",
    "data",
];

fn fancy_is(re: &Fancy, text: &str) -> bool {
    re.is_match(text).unwrap_or(false)
}

fn fancy_replace(re: &Fancy, text: &str, with: &str) -> String {
    re.replace_all(text, with).into_owned()
}

fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

/// `IMG_8812.JPG` → `IMG_8812` and `JPG`; `backup.tar.gz` keeps `tar.gz`.
pub fn split_filename(filename: &str) -> FilenameParts {
    let base = base_name(filename);
    for re in [&*COMPOUND_EXTENSION, &*SIMPLE_EXTENSION] {
        if let Some(m) = re.find(base).filter(|m| m.start() > 0) {
            return FilenameParts {
                stem: base[..m.start()].to_owned(),
                extension: m.as_str()[1..].to_owned(),
            };
        }
    }
    FilenameParts {
        stem: base.to_owned(),
        extension: String::new(),
    }
}

/// decodeURIComponent, or the name as it is when it isn't valid.
fn decoded(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = name
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            match hex {
                Some(byte) => {
                    out.push(byte);
                    i += 3;
                    continue;
                }
                None => return name.to_owned(),
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| name.to_owned())
}

fn normalised(name: &str) -> String {
    SPACES.replace_all(name.trim(), " ").to_lowercase()
}

/// Whether a file's name is machine-made: a camera's, a screen's, a hash, a version, a save-panel default.
pub fn looks_generated(stem: &str) -> bool {
    let name = stem.trim();
    if name.is_empty() {
        return true;
    }
    if fancy_is(&UUID, name)
        || fancy_is(&HEX, name)
        || DATE.is_match(name)
        || fancy_is(&EPOCH, name)
        || fancy_is(&LONG_NUMBER, name)
        || fancy_is(&CAMERA_NAME, name)
        || name.contains(['_', '~'])
        || fancy_is(&NOISY_WORD, name)
        || fancy_is(&VERSION_NAME, name)
        || SCREENSHOT_WORD.is_match(name)
    {
        return true;
    }
    let spaced = name.chars().any(char::is_whitespace);
    // A single run of words with short counters.
    if !spaced && SHORT_COUNTER.is_match(name) && name.chars().any(|c| c.is_ascii_alphabetic()) {
        return true;
    }
    // A web address's slug: "hello-world-master".
    !spaced && SLUG.is_match(name)
}

/// The page's title without its site's name, counters, "Download" or a file extension.
pub fn clean_page_title(title: Option<&str>) -> String {
    let mut text = SPACES
        .replace_all(title.unwrap_or_default(), " ")
        .trim()
        .to_owned();
    if text.is_empty() {
        return text;
    }
    text = COUNTER_PREFIX.replace(&text, "").into_owned();
    text = DOWNLOAD_PREFIX.replace(&text, "").into_owned();
    // "Q3 Report | Acme" keeps the subject; a short leading part is more likely the site's own name.
    let parts: Vec<&str> = TITLE_PARTS.split(&text).collect();
    if parts.len() > 1 && parts[0].encode_utf16().count() >= 4 {
        text = parts[0].to_owned();
    }
    if text.encode_utf16().count() > 10 {
        text = TRAILING_BYLINE.replace(&text, "").into_owned();
    }
    text = DOWNLOAD_SUFFIX.replace(&text, "").into_owned();
    text = TITLE_EXTENSION.replace(&text, "").into_owned();
    text.trim().to_owned()
}

fn title_case(words: &[String]) -> String {
    let last = words.len().saturating_sub(1);
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            let upper_short = (2..=5).contains(&word.chars().count())
                && word
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                && word.chars().any(|c| c.is_ascii_uppercase());
            // A short acronym (NASA), or a brand's own capitals (VSCode).
            let brand = {
                let mut chars = word.chars();
                let caps = chars
                    .by_ref()
                    .take_while(|c| c.is_ascii_uppercase())
                    .count();
                caps >= 2
                    && word
                        .chars()
                        .nth(caps)
                        .is_some_and(|c| c.is_ascii_lowercase())
            };
            if upper_short || brand {
                return word.clone();
            }
            let lower = word.to_lowercase();
            if index > 0 && index < last && SMALL_WORDS.contains(&lower.as_str()) {
                return lower;
            }
            let mut chars = lower.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => lower,
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A filename or title's words, with hashes, dates, camera prefixes, versions and filler removed.
fn clean_words(input: &str, title: bool) -> Vec<String> {
    let mut text = input.to_owned();
    // A generator's handle before its prompt: "rahulchowdhury._close_up_portrait_of_…".
    if HANDLE.is_match(&text) && WORD_BREAKS.split(&text).filter(|w| !w.is_empty()).count() >= 7 {
        text = HANDLE.replace(&text, "").into_owned();
    }
    text = fancy_replace(&UUID, &text, " ");
    text = fancy_replace(&HEX, &text, " ");
    text = DATE.replace_all(&text, " ").into_owned();
    text = CAMEL.replace_all(&text, "${1} ${2}").into_owned();
    // A screenshot's "at 12.34.56" is a time; anywhere else, dots between numbers are a version.
    if !SCREENSHOT_NAME.is_match(&text) {
        text = DOTTED_VERSION
            .replace_all(&text, |c: &fancy_regex::Captures<'_, str>| {
                c[0].replace('.', &VERSION_DOT.to_string())
            })
            .into_owned();
    }
    text = SEPARATORS.replace_all(&text, " ").into_owned();
    text = fancy_replace(&EPOCH, &text, " ");
    text = fancy_replace(&LONG_NUMBER, &text, " ");
    text = DUPLICATE.replace(&text, " ").into_owned();
    text = fancy_replace(&VERSION, &text, " ");
    if !title {
        text = fancy_replace(&CAMERA, &text, " ");
        text = SCREENSHOT.replace_all(&text, " ").into_owned();
        text = fancy_replace(&NOISY_WORD, &text, " ");
    }
    text = NOT_WORD.replace_all(&text, " ").into_owned();
    let words: Vec<&str> = text.split_whitespace().collect();
    let digits = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit());
    let keep_short_numbers = words.iter().any(|w| !digits(w));
    let vowel = |c: char| "aeiouy".contains(c);
    let mut words: Vec<String> = words
        .into_iter()
        .filter(|word| {
            let lower = word.to_lowercase();
            if lower.encode_utf16().count() == 1 {
                return word.chars().all(|c| c.is_ascii_alphabetic()) && keep_short_numbers;
            }
            if digits(&lower) {
                return keep_short_numbers && lower.len() <= 4;
            }
            if !title && NOISE_WORDS.contains(&lower.as_str()) {
                return false;
            }
            // "gw" and "pxl" are camera noise; "Q3" keeps its letter-digit pair.
            let letters = lower.len() >= 2 && lower.chars().all(|c| c.is_ascii_lowercase());
            !(!title && letters && !lower.chars().any(vowel))
        })
        .map(str::to_owned)
        .collect();
    // The helper words a prompt leaves at the end, and a dangling letter.
    while let Some(last) = words.last() {
        let lower = last.to_lowercase();
        let filler = lower.encode_utf16().count() == 1
            || SMALL_WORDS.contains(&lower.as_str())
            || lower == "upload"
            || lower == "version";
        if !filler {
            break;
        }
        words.pop();
    }
    // "final final" reads like a save dialog, not a title.
    let original = words.clone();
    let words: Vec<String> = original
        .iter()
        .enumerate()
        .filter(|(i, w)| *i == 0 || w.to_lowercase() != original[i - 1].to_lowercase())
        .map(|(_, w)| w.replace(VERSION_DOT, "."))
        .collect();
    words
}

fn limit_stem(stem: &str, max: usize) -> String {
    let chars: Vec<char> = stem.chars().collect();
    if chars.len() <= max {
        return stem.to_owned();
    }
    let cut: String = chars[..max].iter().collect();
    let kept = match cut.rfind(' ') {
        Some(space) if cut[..space].chars().count() as f64 > max as f64 * 0.5 => &cut[..space],
        _ => cut.as_str(),
    };
    STEM_END.replace(kept, "").into_owned()
}

/// A word in common, or one spelling out the other ("hura" and "Huracan"). Single letters prove nothing.
fn shares_word(a: &[String], b: &[String]) -> bool {
    let others: Vec<String> = b.iter().map(|w| w.to_lowercase()).collect();
    a.iter().any(|word| {
        let lower = word.to_lowercase();
        lower.chars().count() > 1
            && others.iter().any(|other| {
                other.chars().count() > 1
                    && (other.starts_with(&lower) || lower.starts_with(other.as_str()))
            })
    })
}

fn is_generic(words: &[String]) -> bool {
    words.iter().all(|word| {
        GENERIC_NAMES.contains(&word.to_lowercase().as_str())
            || (!word.is_empty() && word.chars().all(|c| c.is_ascii_digit()))
    })
}

fn named(stem: &str, original_filename: &str, basis: TidyBasis) -> Option<TidyName> {
    let original = split_filename(&decoded(original_filename));
    if original.extension.is_empty() || stem.is_empty() {
        return None;
    }
    let filename = format!("{stem}.{}", original.extension);
    if normalised(&filename) == normalised(&decoded(original_filename)) {
        return None;
    }
    Some(TidyName {
        filename,
        stem: stem.to_owned(),
        extension: original.extension,
        basis,
    })
}

/// A model's answer as a name with the download's own extension, or None when it can't be one (tidyNameFor). It
/// already reads like a person's ("DM with Sara"), so it only loses what a file name can't hold; the page's title is in
/// the model's prompt, so an answer is never trusted to be safe.
pub fn tidy_name_for(answer: &str, original_filename: &str, basis: TidyBasis) -> Option<TidyName> {
    re!(UNSAFE, r#"[/\\:*?"<>|\p{Cc}]+"#);
    let quotes = |c: char| "\"'“”‘’`".contains(c);
    let dots = |c: char| c.is_whitespace() || c == '.';
    // No hidden files: the leading dots go before ".hidden" could be taken for an extension.
    let mut proposed = answer
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .trim_matches(quotes)
        .trim_start_matches(dots);
    // The ".30" of "Cra 0.1.30" is part of the name, not an extension to swap out.
    if let Some(caps) = SIMPLE_EXTENSION.captures(proposed) {
        let (whole, ext) = (caps.get(0)?, caps.get(1)?.as_str());
        if whole.start() > 0 && !ext.chars().all(|c| c.is_ascii_digit()) {
            proposed = &proposed[..whole.start()];
        }
    }
    let spaced = UNSAFE.replace_all(proposed, " ");
    let spaced = SPACES.replace_all(&spaced, " ");
    let stem = limit_stem(spaced.trim_start_matches(dots).trim_end_matches(dots), 64);
    let words: Vec<String> = stem
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect();
    if is_generic(&words) {
        return None;
    }
    named(&stem, original_filename, basis)
}

/// tidy_name_for for an answer that has to keep the file's subject (modelTidyName). The model leans hard on the page's
/// title, and a file isn't always what its page is about: Cra-0.1.30.dmg from "Q3 2026 Report" came back as "Acme Q3
/// 2026 Report". When the file's own name says something, the answer shares a word with it (or spells one out); a name
/// that says nothing (IMG_8812, 387494875) leaves the model free.
pub fn model_tidy_name(answer: &str, original_filename: &str) -> Option<TidyName> {
    let file_words = clean_words(&split_filename(&decoded(original_filename)).stem, false);
    if !is_generic(&file_words) && !shares_word(&file_words, &clean_words(answer, true)) {
        return None;
    }
    tidy_name_for(answer, original_filename, TidyBasis::Page)
}

/// A readable name for a download, or None when the name is already a person's or there's nothing better.
pub fn tidy_download_name(input: &TidyNameInput) -> Option<TidyName> {
    let filename = decoded(base_name(&input.filename));
    let original = split_filename(&filename);
    if original.extension.is_empty() || !looks_generated(&original.stem) {
        return None;
    }
    let file_words = clean_words(&original.stem, false);
    let page_words = clean_words(&clean_page_title(input.page_title.as_deref()), true);
    let page_usable = !page_words.is_empty() && !is_generic(&page_words);
    // A page that spells out a clipped name ("Hura" → "Huracan") names the subject better than the file does.
    let spells_out = file_words.iter().any(|f| {
        f.chars().count() >= 3
            && page_words.iter().any(|p| {
                p.chars().count() > f.chars().count()
                    && p.to_lowercase().starts_with(&f.to_lowercase())
            })
    });
    static PAGE_HINT: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)untitled|screenshot|screen shot|original|download"));
    let prefer_page = page_usable
        && (file_words.is_empty()
            || is_generic(&file_words)
            || spells_out
            || PAGE_HINT.is_match(&original.stem)
            || (file_words.len() <= 3
                && page_words.len() > file_words.len()
                && shares_word(&file_words, &page_words)));
    let words = if prefer_page {
        &page_words
    } else {
        &file_words
    };
    if words.is_empty() || is_generic(words) {
        return None;
    }
    let basis = if prefer_page {
        TidyBasis::Page
    } else {
        TidyBasis::File
    };
    named(&limit_stem(&title_case(words), 64), &filename, basis)
}

/// The server's name differs from the saved one: a person chose it, and Tidy Downloads leaves it alone.
pub fn is_user_named_download(filename: &str, suggested_filename: Option<&str>) -> bool {
    let Some(suggested) = suggested_filename.filter(|s| !s.is_empty()) else {
        return false;
    };
    let strip = |name: &str| normalised(&DUPLICATE_SUFFIX.replace(name, ""));
    strip(filename) != strip(suggested)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tidy(filename: &str, title: Option<&str>) -> Option<String> {
        tidy_download_name(&TidyNameInput {
            filename: filename.into(),
            page_title: title.map(str::to_owned),
            ..Default::default()
        })
        .map(|t| t.filename)
    }

    #[test]
    fn split_filename_keeps_a_whole_archive_extension() {
        let parts = |s: &str, e: &str| FilenameParts {
            stem: s.into(),
            extension: e.into(),
        };
        assert_eq!(split_filename("IMG_8812.JPG"), parts("IMG_8812", "JPG"));
        assert_eq!(split_filename("backup.tar.gz"), parts("backup", "tar.gz"));
        assert_eq!(split_filename("README"), parts("README", ""));
        assert_eq!(
            split_filename("/Users/owner/Downloads/Report.pdf"),
            parts("Report", "pdf")
        );
    }

    #[test]
    fn looks_generated_knows_machine_names() {
        for name in [
            "IMG_20261024_8812",
            "DSC_0042",
            "Screenshot 2026-10-24 at 12.34.56",
            "original",
            "report_final_final_v2",
            "photo-2026-01-02-abc123def456",
            "gw_hura_s_02",
            "57557750-3c95-4ba0-957f-63e12bcba39e",
        ] {
            assert!(looks_generated(name), "{name}");
        }
        for name in [
            "Q4 2025 Roadmap",
            "How to feel less stressed",
            "NASA Artemis 2 launch",
            "My Report",
        ] {
            assert!(!looks_generated(name), "{name}");
        }
    }

    #[test]
    fn clean_page_title_keeps_the_subject() {
        let c = |t: &str| clean_page_title(Some(t));
        assert_eq!(
            c("How to feel less stressed | Psyche Guides"),
            "How to feel less stressed"
        );
        assert_eq!(c("Q3 2026 Report — Acme"), "Q3 2026 Report");
        assert_eq!(c("Huracan S 02 by The Browser Company"), "Huracan S 02");
        assert_eq!(c("(3) Inbox — Mail"), "Inbox");
        assert_eq!(c("Download Q3 2026 Report | Acme"), "Q3 2026 Report");
    }

    #[test]
    fn page_names_and_file_names() {
        let t = tidy_download_name(&TidyNameInput {
            filename: "IMG_20261024_8812.pdf".into(),
            page_title: Some("Q3 2026 Report | Acme".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(t.filename, "Q3 2026 Report.pdf");
        assert_eq!(t.stem, "Q3 2026 Report");
        assert_eq!(t.basis, TidyBasis::Page);
        assert_eq!(
            tidy("original.avif", Some("How to feel less stressed")).as_deref(),
            Some("How to Feel Less Stressed.avif")
        );
        assert_eq!(
            tidy(
                "rahulchowdhury._close_up_portrait_of_an_astronaut_floating_in_s_57557750-3c95-4ba0-957f-63e12bcba39e.png",
                Some("Midjourney")
            )
            .as_deref(),
            Some("Close Up Portrait of an Astronaut Floating.png")
        );
        assert_eq!(
            tidy(
                "gw_hura_s_02.webp",
                Some("Huracan S 02 by Someone | Unsplash")
            )
            .as_deref(),
            Some("Huracan S 02.webp")
        );
    }

    #[test]
    fn underscores_versions_and_counters() {
        assert_eq!(
            tidy("how_to_feel_less_stressed.avif", None).as_deref(),
            Some("How to Feel Less Stressed.avif")
        );
        assert_eq!(tidy("my_notes.txt", None).as_deref(), Some("My Notes.txt"));
        assert_eq!(
            tidy("Project_Plan_v3.docx", Some("Launch Plan | Notion")).as_deref(),
            Some("Project Plan.docx")
        );
        assert_eq!(
            tidy("report_final_final_v2 (1).pdf", None).as_deref(),
            Some("Report.pdf")
        );
        assert_eq!(
            tidy("annual_report_2025_final.tar.gz", None).as_deref(),
            Some("Annual Report 2025.tar.gz")
        );
    }

    #[test]
    fn screenshots_and_slugs() {
        assert_eq!(tidy("Screenshot 2026-10-24 at 12.34.56.png", None), None);
        assert_eq!(tidy("IMG_20261024_8812.pdf", None), None);
        assert_eq!(tidy("image.png", None), None);
        assert_eq!(tidy("57557750-3c95-4ba0-957f-63e12bcba39e.jpg", None), None);
        assert_eq!(
            tidy(
                "Screenshot 2026-10-24 at 12.34.56.png",
                Some("Dashboard — Linear")
            )
            .as_deref(),
            Some("Dashboard.png")
        );
        assert_eq!(
            tidy("image.png", Some("A cat on a sofa")).as_deref(),
            Some("A Cat on a Sofa.png")
        );
        assert_eq!(
            tidy("Untitled design (1).png", Some("Poster — Figma")).as_deref(),
            Some("Poster.png")
        );
        assert_eq!(
            tidy("Hello-World-master.zip", None).as_deref(),
            Some("Hello World Master.zip")
        );
        assert_eq!(
            tidy("annual-report.pdf", None).as_deref(),
            Some("Annual Report.pdf")
        );
        assert_eq!(
            tidy("Cra-0.1.30.dmg", None).as_deref(),
            Some("Cra 0.1.30.dmg")
        );
        assert!(
            tidy("node-v22.11.0-darwin-arm64.tar.gz", None)
                .unwrap()
                .contains("22.11.0")
        );
    }

    #[test]
    fn names_a_person_made_are_left_alone() {
        assert_eq!(tidy("My Report.pdf", None), None);
        assert_eq!(tidy("Q4 2025 Roadmap.pdf", None), None);
        assert_eq!(tidy("NASA Artemis 2 launch.avif", None), None);
        assert!(is_user_named_download("My Report.pdf", Some("invoice.pdf")));
        assert!(!is_user_named_download("invoice.pdf", Some("invoice.pdf")));
        assert!(!is_user_named_download(
            "invoice (1).pdf",
            Some("invoice.pdf")
        ));
        assert!(!is_user_named_download("invoice.pdf", None));
    }

    #[test]
    fn a_model_answer_becomes_a_safe_name() {
        let name = |a: &str, f: &str| tidy_name_for(a, f, TidyBasis::Page).map(|t| t.filename);
        assert_eq!(
            name("Cra 0.1.30", "Cra-0.1.30.dmg").as_deref(),
            Some("Cra 0.1.30.dmg")
        );
        assert_eq!(
            name("DM with Sara", "Screenshot 2026-09-26.png").as_deref(),
            Some("DM with Sara.png")
        );
        assert_eq!(
            name("Fly.io Invoice Nov 3", "invoice_771100.pdf").as_deref(),
            Some("Fly.io Invoice Nov 3.pdf")
        );
        assert_eq!(
            name("“Q3 Report.PDF”\nHope that helps", "x_1.pdf").as_deref(),
            Some("Q3 Report.pdf")
        );
        assert_eq!(
            name("../../etc/passwd: a/b", "x_1.pdf").as_deref(),
            Some("etc passwd a b.pdf")
        );
        assert_eq!(name("...hidden", "x_1.pdf").as_deref(), Some("hidden.pdf"));
        assert_eq!(name("Report.app", "x_1.pdf").as_deref(), Some("Report.pdf"));
        assert_eq!(name("download", "x_1.pdf"), None);
        assert_eq!(name("Same", "Same.pdf"), None);
        assert_eq!(
            name("Close Up Astronaut Floating", "midjourney.png").as_deref(),
            Some("Close Up Astronaut Floating.png")
        );
        assert_eq!(
            name("Huracan S 02.webp", "gw.webp").as_deref(),
            Some("Huracan S 02.webp")
        );
        assert_eq!(name("  ", "gw.webp"), None);
        assert_eq!(name("image", "gw.webp"), None);
    }

    #[test]
    fn a_model_answer_keeps_the_files_subject() {
        let name = |a: &str, f: &str| model_tidy_name(a, f).map(|t| t.filename);
        assert_eq!(name("Acme Q3 2026 Report", "Cra-0.1.30.dmg"), None);
        assert_eq!(name("CV", "resume_final_v2.docx"), None);
        assert_eq!(
            name("Cra 0.1.30", "Cra-0.1.30.dmg").as_deref(),
            Some("Cra 0.1.30.dmg")
        );
        assert_eq!(
            name("Fly.io Invoice Nov 3", "invoice_771100_2026-11-03.pdf").as_deref(),
            Some("Fly.io Invoice Nov 3.pdf")
        );
        assert_eq!(
            name("Hello World", "Hello-World-master.zip").as_deref(),
            Some("Hello World.zip")
        );
        assert_eq!(
            name("Huracan S 02", "gw_hura_s_02.webp").as_deref(),
            Some("Huracan S 02.webp")
        );
        assert_eq!(
            name("Navan Lisbon Trip", "387494875.pdf").as_deref(),
            Some("Navan Lisbon Trip.pdf")
        );
        assert_eq!(
            name("Acme Q3 Report", "IMG_20261024_8812.pdf").as_deref(),
            Some("Acme Q3 Report.pdf")
        );
        assert_eq!(
            name("DM with Sara", "Screenshot 2026-09-26 at 11.12.18 PM.png").as_deref(),
            Some("DM with Sara.png")
        );
        assert_eq!(
            name("Stripe Payments", "data_export_1730000000.csv").as_deref(),
            Some("Stripe Payments.csv")
        );
    }
}
