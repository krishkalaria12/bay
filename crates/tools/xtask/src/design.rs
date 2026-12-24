//! `cargo xtask design`: finds text sizes, corners, shadows, colours and animation lengths typed into the desktop
//! app's screens, and glass they draw themselves, which belong to the design values (`bay_theme::design`) and the shared controls
//! (`bay_widgets::ui`). What was there before the check is listed in `design.txt`, which can only get shorter.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

/// Where the desktop app's screens are.
const SCREENS: &str = "crates/ui";
/// The cases there were, by file and kind.
const LIST: &str = "crates/tools/xtask/design.txt";
const LIST_HEAD: &str = "\
# Design values typed into screens, by file and kind (cargo xtask design). This list can only get shorter:
# take a value from bay_theme::design or a control from bay_widgets::ui, then run cargo xtask design --update.
";

/// The shared controls, which turn the design values into elements.
const SHARED: &[&str] = &["crates/ui/bay-widgets/src/ui/"];

/// Drawings, whose numbers are the picture, and colors that aren't the design's to choose.
const ARTWORK: &[&str] = &[
    "crates/ui/bay-app/src/cli/marks.rs",
    "crates/ui/bay-library/src/artwork.rs",
    "crates/ui/bay-live-ui/src/artwork.rs",
    "crates/ui/bay-new-tab/src/postcard.rs",
    "crates/ui/bay-onboarding/src/artwork.rs",
    "crates/ui/bay-plugins-ui/src/artwork.rs",
    "crates/ui/bay-settings/src/artwork.rs",
    "crates/ui/bay-widgets/src/backdrop.rs",
    "crates/ui/bay-widgets/src/icon.rs",
    "crates/ui/bay-widgets/src/icon/",
    "crates/ui/bay-widgets/src/power_up.rs",
];

struct Kind {
    name: &'static str,
    /// What to use in its place.
    instead: &'static str,
    pattern: LazyLock<Regex>,
}

macro_rules! kind {
    ($name:literal, $instead:literal, $pattern:literal) => {
        Kind {
            name: $name,
            instead: $instead,
            pattern: LazyLock::new(|| Regex::new($pattern).expect("a valid pattern")),
        }
    };
}

static KINDS: [Kind; 7] = [
    kind!(
        "text",
        "bay_widgets::ui::text or typed, with a TextRole",
        r"\btext_size\(\s*(?:gpui::)?px\(\s*[\d.]|\btext_(?:xs|sm|base|lg|xl|2xl|3xl)\(\)|\btext_in\(\s*[\d.]"
    ),
    kind!(
        "corner",
        "bay_theme::design::corner",
        r"\brounded(?:_[a-z]+)?\(\s*(?:gpui::)?px\(\s*[\d.]|\brounded(?:_[a-z]{1,2})?_(?:xs|sm|md|lg|xl|2xl|3xl)\(\)|\bcorner_radii\s*[:=]\s*(?:gpui::)?px\(\s*[\d.]"
    ),
    kind!(
        "shadow",
        "bay_widgets::ui::shadow with a Depth, or Surface",
        r"\bBoxShadow\s*\{|\bshadow_(?:2xs|xs|sm|md|lg|xl|2xl)\(\)"
    ),
    kind!(
        "color",
        "a role from bay_theme::design::Roles",
        r##""#[0-9A-Fa-f]{6}(?:[0-9A-Fa-f]{2})?"|"rgba?\(\s*\d|\brgba?\(\s*0x|\bhsla\(|\bRgba\s*\{\s*r:\s*[\d.]+,"##
    ),
    kind!(
        "motion",
        "bay_theme::design::motion",
        r"\bAnimation::new\(\s*(?:std::time::)?Duration::from_\w+\(\s*[\d.]|[(,]\s*\d*\.\d+,\s*(?:\w+::)*Curve::"
    ),
    kind!(
        "glass",
        "bay_widgets::ui::Surface",
        r"\bliquid_glass\(|\bvisual_effect\(|\.glass\b"
    ),
    kind!(
        "words",
        "a curly \u{2019}, one \u{2026}, American spelling and \u{201c}Couldn\u{2019}t\u{201d} in what people read",
        r#""(?:[^"\\\n]|\\.)*?(?:[a-z]'(?:s|t|re|ll|ve|d|m)\b|[a-z]\.\.\."|\b[Cc]olour|\bCould not\b)"#
    ),
];

/// Cases by file, then kind: the lines they're on.
type Found = BTreeMap<String, BTreeMap<&'static str, Vec<usize>>>;
/// How many a file may have of a kind.
type Listed = BTreeMap<(String, String), usize>;

pub fn check(repo: &Path) -> Result<(), String> {
    let found = scan(repo)?;
    let listed =
        read_list(&std::fs::read_to_string(repo.join(LIST)).map_err(|e| format!("{LIST}: {e}"))?)?;
    compare(&found, &listed)?;
    let left: usize = listed.values().sum();
    println!("design: no new values typed into screens, {left} old ones left");
    Ok(())
}

/// Rewrites the list with what's there now. A kind that has grown in all is refused; one that moved between files isn't.
pub fn update(repo: &Path) -> Result<(), String> {
    let found = scan(repo)?;
    if let Ok(text) = std::fs::read_to_string(repo.join(LIST)) {
        let listed = read_list(&text)?;
        for kind in &KINDS {
            let now = total(&found, kind.name);
            let before: usize = listed
                .iter()
                .filter(|((_, k), _)| k == kind.name)
                .map(|(_, count)| count)
                .sum();
            if now > before {
                return Err(format!(
                    "{} {} values are typed into screens, up from {before}; use {} instead.\n{}",
                    now,
                    kind.name,
                    kind.instead,
                    compare(&found, &listed).err().unwrap_or_default()
                ));
            }
        }
    }
    std::fs::write(repo.join(LIST), write_list(&found)).map_err(|e| format!("{LIST}: {e}"))
}

fn total(found: &Found, kind: &str) -> usize {
    found
        .values()
        .filter_map(|kinds| kinds.get(kind))
        .map(Vec::len)
        .sum()
}

fn compare(found: &Found, listed: &Listed) -> Result<(), String> {
    let mut problems = String::new();
    let mut fewer = false;
    let files: BTreeSet<&String> = found
        .keys()
        .chain(listed.keys().map(|(file, _)| file))
        .collect();
    for file in files {
        for kind in &KINDS {
            let lines = found
                .get(file)
                .and_then(|kinds| kinds.get(kind.name))
                .map_or(&[][..], Vec::as_slice);
            let allowed = listed
                .get(&(file.clone(), kind.name.to_owned()))
                .copied()
                .unwrap_or(0);
            if lines.len() > allowed {
                let at = lines
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let _ = writeln!(
                    problems,
                    "{file}: {} {} values, {allowed} allowed; use {} (lines {at})",
                    lines.len(),
                    kind.name,
                    kind.instead
                );
            }
            fewer |= lines.len() < allowed;
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    if fewer {
        return Err(format!(
            "Fewer design values are typed into screens than {LIST} lists; run cargo xtask design --update to keep it so."
        ));
    }
    Ok(())
}

fn read_list(text: &str) -> Result<Listed, String> {
    text.lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let mut parts = line.splitn(3, ' ');
            match (parts.next(), parts.next(), parts.next()) {
                (Some(file), Some(kind), Some(count)) => count
                    .parse()
                    .map(|count| ((file.to_owned(), kind.to_owned()), count))
                    .map_err(|e| format!("{LIST}: {line}: {e}")),
                _ => Err(format!(
                    "{LIST}: {line}: expected a file, a kind and a count"
                )),
            }
        })
        .collect()
}

fn write_list(found: &Found) -> String {
    let mut text = LIST_HEAD.to_owned();
    for (file, kinds) in found {
        for (kind, lines) in kinds {
            let _ = writeln!(text, "{file} {kind} {}", lines.len());
        }
    }
    text
}

fn scan(repo: &Path) -> Result<Found, String> {
    let mut files = Vec::new();
    rust_files(&repo.join(SCREENS), &mut files)?;
    let mut found = Found::new();
    for path in files {
        let name = path
            .strip_prefix(repo)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if exempt(&name) {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{name}: {e}"))?;
        let kinds = values(&text);
        if !kinds.is_empty() {
            found.insert(name, kinds);
        }
    }
    Ok(found)
}

fn exempt(file: &str) -> bool {
    SHARED
        .iter()
        .chain(ARTWORK)
        .any(|path| file.starts_with(path))
}

/// The Rust files under `dir` that make the app: no tests, examples or benches.
fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| format!("{}: {e}", dir.display()))?.path();
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if !matches!(name.as_str(), "tests" | "examples" | "benches" | "target") {
                rust_files(&path, files)?;
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            files.push(path);
        }
    }
    Ok(())
}

/// Whether the words at `at` go to a log or a crash report, not to a person.
fn logged(code: &str, at: usize) -> bool {
    let line = code[..at].rfind('\n').map_or(0, |end| end + 1);
    let line = code[line..].lines().next().unwrap_or_default();
    ["\"bay: ", "expect(", "panic!(", "assert"]
        .iter()
        .any(|log| line.contains(log))
}

/// The typed-in values of a file, by kind.
fn values(text: &str) -> BTreeMap<&'static str, Vec<usize>> {
    static COMMENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)(?:^|\s)//.*$").expect("a valid pattern"));
    static TESTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?m)^#\[cfg\(test\)\]\s*mod \w+ \{").expect("a valid pattern")
    });
    let code = COMMENT.replace_all(text, |found: &regex::Captures| {
        // Its line breaks stay, so lines keep their numbers.
        "\n".repeat(found[0].matches('\n').count())
    });
    let code = TESTS
        .find(&code)
        .map_or(&*code, |tests| &code[..tests.start()]);
    KINDS
        .iter()
        .filter_map(|kind| {
            let lines: Vec<usize> = kind
                .pattern
                .find_iter(code)
                .filter(|found| kind.name != "words" || !logged(code, found.start()))
                .map(|found| code[..found.start()].matches('\n').count() + 1)
                .collect();
            (!lines.is_empty()).then_some((kind.name, lines))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Found {
        Found::from([("screen.rs".to_owned(), values(text))])
    }

    #[test]
    fn typed_in_values_are_found_by_kind_and_line() {
        let kinds = values(
            "fn a() {\n    div().text_size(px(13.))\n        .rounded(\n            px(8.))\n        .shadow_lg()\n        .bg(color(\"#1C1C1E\"))\n        .border_color(rgba(0xffffff24))\n}\nfn b() { Animation::new(Duration::from_millis(150)); fade.set(true, 0.150, Curve::OutQuad, now) }\n",
        );
        assert_eq!(kinds["text"], [2]);
        assert_eq!(kinds["corner"], [3]);
        assert_eq!(kinds["shadow"], [5]);
        assert_eq!(kinds["color"], [6, 7]);
        assert_eq!(kinds["motion"], [9, 9]);
    }

    #[test]
    fn named_values_comments_and_tests_are_not_cases() {
        let text = "// text_size(px(13.)) was here\nlet a = div().text_size(px(role.size())).rounded(px(corner::CARD)); // \"#FFFFFF\"\nmotion.set(on, motion::SWITCH, Curve::OutQuad, now);\n\n#[cfg(test)]\nmod tests {\n    const INK: &str = \"#FFFFFF\";\n}\n";
        assert!(values(text).is_empty());
    }

    #[test]
    fn glass_outside_the_shared_surface_is_found() {
        let kinds = values(
            "liquid_glass().tint(tint)\nvisual_effect()\nif theme.glass {}\nSurface::new(\"menu\", &look)\nsettings.str(\"windowMaterial\")\n",
        );
        assert_eq!(kinds["glass"], [1, 2, 3]);
        assert!(exempt("crates/ui/bay-widgets/src/ui/surface.rs"));
    }

    #[test]
    fn words_people_read_have_one_spelling_and_logs_any() {
        let kinds = values(
            "text(\"Couldn't open it\")\ntext(\"Couldn\u{2019}t open it\")\n\"Share...\"\n\"Space colours\"\neprintln!(\"bay: it couldn't be saved\")\nlet it's = \"a\";\n",
        );
        assert_eq!(kinds["words"], [1, 3, 4]);
    }

    #[test]
    fn the_list_allows_what_was_there_and_must_follow_it_down() {
        let two = found("text_size(px(1.)) text_size(px(2.))");
        let listed = read_list(&write_list(&two)).unwrap();
        assert!(compare(&two, &listed).is_ok());

        let three = found("text_size(px(1.)) text_size(px(2.))\ntext_size(px(3.))");
        let problem = compare(&three, &listed).unwrap_err();
        assert!(
            problem.contains("screen.rs: 3 text values, 2 allowed"),
            "{problem}"
        );

        let one = found("text_size(px(1.))");
        assert!(compare(&one, &listed).unwrap_err().contains("--update"));
        assert!(compare(&Found::new(), &listed).is_err());
    }
}
