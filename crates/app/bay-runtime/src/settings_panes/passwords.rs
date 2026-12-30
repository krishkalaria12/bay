//! Settings › Passwords (Passwords.tsx, secretStorage.ts, workflows.ts): the saved logins as the pane lists them and
//! the words around them. The passwords stay in the engine until a sheet reveals one, and only while they're unlocked.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Deref;
use std::time::Duration;

use serde_json::Value;

use super::{flag, grouped, plural, text, texts};
use crate::history_page::matches_query;

/// How long an unlock lasts, as Chrome's password page (kPasswordManagerAuthValidity).
pub const UNLOCK_MS: f64 = 5. * 60. * 1000.;

/// How often an unlock's end is looked for at least: a timer stands still while the computer sleeps, the clock doesn't.
const LOCK_CHECK_MS: f64 = 5_000.;

/// Whether passwords unlocked until then still are.
pub fn unlocked(until: Option<f64>, now: f64) -> bool {
    until.is_some_and(|until| now < until)
}

/// Until when passwords are unlocked once one was revealed. The engine's own unlock ends no later than Bay's, so after
/// that a reveal means the person has just authenticated: a new unlock starts. Until then nothing is extended.
pub fn unlocked_by_reveal(until: Option<f64>, now: f64) -> f64 {
    until
        .filter(|_| unlocked(until, now))
        .unwrap_or(now + UNLOCK_MS)
}

/// How long to wait before looking whether an unlock has ended; None with nothing unlocked.
pub fn next_lock_check(untils: impl IntoIterator<Item = f64>, now: f64) -> Option<Duration> {
    let first = untils.into_iter().reduce(f64::min)?;
    let wait = (first - now).clamp(0., LOCK_CHECK_MS);
    Some(Duration::from_millis(wait.ceil() as u64))
}

/// Why the engine didn't do what a login's sheet asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The person didn't unlock it (Touch ID or the login password).
    Cancelled,
    /// The login isn't saved any more.
    Gone,
    Failed,
}

impl Refusal {
    fn named(answer: &Value) -> Self {
        match answer.get("error").and_then(Value::as_str) {
            Some("Not authenticated") => Self::Cancelled,
            Some("No such password") => Self::Gone,
            _ => Self::Failed,
        }
    }

    /// What the sheet says when a login's changes weren't saved.
    pub fn save_line(self) -> &'static str {
        match self {
            Self::Cancelled => {
                "Nothing was changed because the password wasn’t unlocked. Click Save to try again."
            }
            Self::Gone => "This login is no longer saved, so nothing was changed.",
            Self::Failed => "Couldn’t save your changes. Nothing was changed.",
        }
    }
}

/// Whether the engine made a change (nn_passwords_add, _update, _remove, _allow): only an answer that says so counts.
pub fn changed(answer: &Value) -> Result<(), Refusal> {
    if flag(answer, "ok") {
        Ok(())
    } else {
        Err(Refusal::named(answer))
    }
}

/// What the sheet says when its login wasn't deleted.
pub const DELETE_FAILED: &str = "Couldn’t delete this password. Nothing was changed.";

/// What the sheet says when the passwords locked before the person agreed to delete one.
pub const DELETE_LOCKED: &str = "Passwords are locked again, so nothing was deleted.";

/// What “Never saved” says when a site couldn't be taken off it.
pub const ALLOW_FAILED: &str = "Couldn’t remove that site. Nothing was changed.";

/// The list's row when the engine couldn't read the logins.
pub const LIST_FAILED: &str = "Couldn’t read your saved passwords";

/// What a password is being asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// To have it, shown as dots.
    Hold,
    Show,
    Edit,
}

/// Why a sheet doesn't have its password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    Refused(Refusal),
    /// The unlock ended.
    Locked,
    /// The unlock ended while the login was being edited, and the edit with it.
    LockedWhileEditing,
}

/// What a press in the sheet, or the engine's answer, leads to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// Ask the engine to reveal the password.
    Ask,
    /// Open the fields with the password now known.
    Edit,
}

/// The password of the login a sheet shows. `P` is how the app holds one (wiped when dropped).
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub enum Secret<P> {
    Loading(Purpose),
    Hidden(Hidden),
    Known { password: P, shown: bool },
}

impl<P: From<String> + Deref<Target = String>> Secret<P> {
    /// The engine's answer to nn_passwords_reveal. A null password is a cancelled unlock, never an empty password.
    pub fn answered(&mut self, mut answer: Value) -> Next {
        let Self::Loading(purpose) = *self else {
            return Next::Nothing;
        };
        *self = match answer.get_mut("password").map(Value::take) {
            Some(Value::String(password)) => Self::Known {
                password: P::from(password),
                shown: purpose == Purpose::Show,
            },
            Some(Value::Null) => Self::Hidden(Hidden::Refused(Refusal::Cancelled)),
            _ => Self::Hidden(Hidden::Refused(Refusal::named(&answer))),
        };
        if purpose == Purpose::Edit && self.password().is_some() {
            Next::Edit
        } else {
            Next::Nothing
        }
    }

    /// The eye: shows or hides a known password, and asks for one that isn't.
    pub fn press_eye(&mut self) -> Next {
        match self {
            Self::Known { shown, .. } => *shown = !*shown,
            Self::Loading(purpose @ Purpose::Hold) => *purpose = Purpose::Show,
            Self::Loading(purpose @ Purpose::Show) => *purpose = Purpose::Hold,
            Self::Loading(Purpose::Edit) => {}
            Self::Hidden(_) => {
                *self = Self::Loading(Purpose::Show);
                return Next::Ask;
            }
        }
        Next::Nothing
    }

    /// Edit: at once with a known password, else once it has been revealed.
    pub fn press_edit(&mut self) -> Next {
        match self {
            Self::Known { .. } => Next::Edit,
            Self::Loading(purpose) => {
                *purpose = Purpose::Edit;
                Next::Nothing
            }
            Self::Hidden(_) => {
                *self = Self::Loading(Purpose::Edit);
                Next::Ask
            }
        }
    }

    /// The unlock ended: drops a known password. One still being asked for stays so; its answer is a new unlock.
    pub fn lock(&mut self, editing: bool) {
        if matches!(self, Self::Known { .. }) {
            *self = Self::Hidden(if editing {
                Hidden::LockedWhileEditing
            } else {
                Hidden::Locked
            });
        }
    }

    pub fn password(&self) -> Option<&P> {
        match self {
            Self::Known { password, .. } => Some(password),
            _ => None,
        }
    }

    /// Whether the password is spelled out, or will be once it's there.
    pub fn is_shown(&self) -> bool {
        matches!(
            self,
            Self::Known { shown: true, .. } | Self::Loading(Purpose::Show)
        )
    }

    /// What stands in the password's place.
    pub fn label(&self) -> String {
        match self {
            Self::Loading(_) => "…".to_owned(),
            Self::Hidden(_) => "Hidden".to_owned(),
            Self::Known {
                password,
                shown: true,
            } => String::clone(password),
            Self::Known { password, .. } => masked(password),
        }
    }

    /// Why the password isn't there, under the login.
    pub fn note(&self) -> Option<&'static str> {
        let Self::Hidden(why) = self else {
            return None;
        };
        Some(match why {
            Hidden::Refused(Refusal::Cancelled) => {
                "This password stays hidden because it wasn’t unlocked. Click the eye to try again."
            }
            Hidden::Refused(Refusal::Gone) => "This login is no longer saved.",
            Hidden::Refused(Refusal::Failed) => {
                "Couldn’t read this password. Click the eye to try again."
            }
            Hidden::Locked => {
                "Passwords lock again after 5 minutes. Click the eye to unlock this one."
            }
            Hidden::LockedWhileEditing => {
                "Passwords lock again after 5 minutes, so your changes weren’t saved."
            }
        })
    }
}

/// Where saved passwords live and what protects their key.
pub fn storage() -> String {
    format!(
        "Saved on this computer and encrypted with a key protected by {}.",
        super::DATA_PROTECTION
    )
}

/// A saved login, by site and username (SavedPassword).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Login {
    pub origin: String,
    pub username: String,
}

/// The logins nn_passwords_list answers.
pub fn logins(answer: &Value) -> Option<Vec<Login>> {
    let list = answer.get("passwords")?.as_array()?;
    Some(
        list.iter()
            .map(|p| Login {
                origin: text(p, "origin"),
                username: text(p, "username"),
            })
            .collect(),
    )
}

/// The sites never saved for (nn_passwords_exceptions).
pub fn never_saved(answer: &Value) -> Vec<String> {
    texts(answer, "origins")
}

/// The logins a search finds, by site or username: the place of each in `list`, and a number that tells it from the
/// others wherever it is.
pub fn matching(list: &[Login], query: &str) -> (Vec<usize>, Vec<u64>) {
    list.iter()
        .enumerate()
        .filter(|(_, l)| matches_query(query, &[&l.origin, &l.username]))
        .map(|(at, login)| {
            let mut key = DefaultHasher::new();
            login.hash(&mut key);
            (at, key.finish())
        })
        .unzip()
}

/// The list's header: how many, once known.
pub fn list_title(count: Option<usize>) -> String {
    count.map_or_else(
        || "Saved passwords".to_owned(),
        |n| plural(n, "saved password"),
    )
}

/// What a row says under its site.
pub fn username_label(username: &str) -> &str {
    if username.is_empty() {
        "(no username)"
    } else {
        username
    }
}

/// The empty list's row.
pub fn empty_title(query: &str) -> &'static str {
    if query.trim().is_empty() {
        "No saved passwords"
    } else {
        "No passwords match"
    }
}

/// Spaces that share a space's website data share its password manager (sharedNote).
pub fn shared_note(names: &[String]) -> Option<String> {
    let others = match names {
        [] => return None,
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [first, rest @ ..] => format!("{first} and {} others", rest.len()),
    };
    Some(format!(
        "This space shares saved passwords and website data with {others}."
    ))
}

/// The effective preference can be owned by an extension or by policy.
#[derive(Debug, PartialEq, Eq)]
pub struct Manager {
    pub autofill: bool,
    pub control: Option<String>,
}

impl Manager {
    pub fn parse(answer: &Value) -> Option<Self> {
        let autofill = answer.get("value")?.as_bool()?;
        let control = if answer["managed"] == true {
            Some("Your organization manages this setting.".to_owned())
        } else if answer["extensionControlled"] == true {
            let name = answer["extensionName"]
                .as_str()
                .filter(|n| !n.is_empty())
                .unwrap_or("An extension");
            Some(format!(
                "{name} controls this setting. Turn it off in Extensions to change it here."
            ))
        } else {
            None
        };
        Some(Self { autofill, control })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasskeyStatus {
    Unavailable,
    NotConfigured,
    Ask,
    Denied,
    Authorized,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasskeyAccess {
    pub status: PasskeyStatus,
    pub apple_passwords: bool,
}

impl PasskeyAccess {
    pub fn parse(answer: &Value) -> Option<Self> {
        let entitled = answer.get("entitled")?.as_bool()?;
        let status = if !entitled {
            PasskeyStatus::Unavailable
        } else {
            match answer.get("status")?.as_str()? {
                "deviceNotConfigured" => PasskeyStatus::NotConfigured,
                "notDetermined" => PasskeyStatus::Ask,
                "denied" => PasskeyStatus::Denied,
                "authorized" => PasskeyStatus::Authorized,
                _ => return None,
            }
        };
        // Pairing the extension doesn't depend on passkey discovery permission.
        Some(Self {
            status,
            apple_passwords: entitled && answer["applePasswords"] == true,
        })
    }
}

pub const ICLOUD_PASSWORDS_STORE: &str =
    "https://chromewebstore.google.com/detail/pejdijmoenmkgeppbflobdenhhabjlaj";

/// The password manager row's line: what Bay does with logins here, and who else it applies to.
pub fn manager_description(autofill: bool, shared: Option<&str>) -> String {
    let what = if autofill {
        "Bay offers to save a login after you sign in, and suggests saved ones when you click a login field."
    } else {
        "Bay doesn’t offer to save or fill logins here, so your password manager extension’s own prompts are the only ones."
    };
    match shared {
        Some(note) => format!("{what} {note}"),
        None => what.to_owned(),
    }
}

/// The password manager's choices: Bay, or none (an extension).
pub const MANAGERS: [(&str, &str); 2] = [
    ("bay", "Bay"),
    ("none", "None (an extension handles logins)"),
];

/// Password manager apps' note: 1Password connects only to a browser in Applications that it was told to trust
/// (passwordManagerAppsNote).
pub fn apps_note(in_applications: bool) -> String {
    let apps =
        "1Password, Bitwarden, KeePassXC and Proton Pass extensions connect to their Mac apps.";
    if in_applications {
        format!(
            "{apps} For 1Password, add Bay once: in the 1Password app, open Settings › Browser › Add Browser and choose Bay."
        )
    } else {
        format!(
            "{apps} For 1Password, move Bay to your Applications folder and reopen it (1Password only connects to browsers there), then in the 1Password app open Settings › Browser › Add Browser and choose it."
        )
    }
}

/// What an export says (exportCsv): saved, or why not; nothing when cancelled.
pub fn export_status(answer: &Value, path: Option<&str>) -> String {
    let folder = path
        .and_then(|p| std::path::Path::new(p).parent())
        .and_then(std::path::Path::file_name)
        .and_then(std::ffi::OsStr::to_str);
    match answer.get("status").and_then(Value::as_str) {
        Some("succeeded") => {
            let saved =
                folder.map_or_else(|| "Saved".to_owned(), |name| format!("Saved to “{name}”"));
            format!("{saved}. Delete the file once you’re done with it.")
        }
        Some("writeFailed") => "Couldn’t write the file. Try another folder.".to_owned(),
        Some("inProgress") => "An export is already running.".to_owned(),
        _ => String::new(),
    }
}

/// What an import says while it runs.
pub const IMPORTING: &str = "Importing…";

/// What an import says about a file it couldn't open or that isn't text.
pub const IMPORT_UNREADABLE: &str =
    "Couldn’t read that file. Choose a CSV file exported from a browser or a password manager.";

/// An import's logins, counted as the engine answers for each. The engine refuses an invalid login and one it already
/// has in the same words, so the logins saved before the import, and each one it saves, tell the two apart.
#[derive(Debug, Default)]
pub struct Import {
    pub saved: usize,
    pub already_saved: usize,
    pub not_saved: usize,
    known: HashSet<Login>,
}

impl Import {
    /// An import into a profile that has these logins (none when they couldn't be read).
    pub fn new(existing: Vec<Login>) -> Self {
        Self {
            known: existing.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Counts the engine's answer (nn_passwords_add) for a login.
    pub fn count(&mut self, login: Login, answer: &Value) {
        if changed(answer).is_ok() {
            self.saved += 1;
            self.known.insert(login);
        } else if self.known.contains(&login) {
            self.already_saved += 1;
        } else {
            self.not_saved += 1;
        }
    }

    /// What the import says once it's done: how many, never which.
    pub fn text(&self) -> String {
        let mut said = match self.saved {
            0 => "No passwords were imported.".to_owned(),
            n => format!("Imported {}.", plural(n, "password")),
        };
        match self.already_saved {
            0 => {}
            1 => said += " 1 was already saved.",
            n => said += &format!(" {} were already saved.", grouped(n as u64)),
        }
        if self.not_saved > 0 {
            said += &format!(" {} couldn’t be saved.", grouped(self.not_saved as u64));
        }
        if self.saved + self.already_saved + self.not_saved == 0 {
            said += " That file has no logins with both a website and a password.";
        }
        said
    }
}

/// The site a password belongs to, as the engine keeps it: scheme and host (originOf), spelled its way (`HTTPS://A.test`
/// and `https://a.test:443` are both `https://a.test`).
pub fn origin_of(url: &str) -> String {
    if let Ok(parsed) = url::Url::parse(url)
        && matches!(parsed.scheme(), "http" | "https")
    {
        return parsed.origin().ascii_serialization();
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    let ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if !ok || host.is_empty() {
        return url.to_owned();
    }
    format!("{scheme}://{host}")
}

/// The logins of an imported CSV (bay-import's rows) the engine is asked to save: those with an address and password.
pub fn importable(rows: &Value) -> Vec<(String, String, String)> {
    rows.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| {
                    let (url, password) = (text(r, "url"), text(r, "password"));
                    (!url.is_empty() && !password.is_empty())
                        .then(|| (origin_of(&url), text(r, "username"), password))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A hidden password's dots: one each, at most twelve.
pub fn masked(password: &str) -> String {
    "•".repeat(password.chars().count().min(12))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extension_control_uses_the_effective_value_and_policy_takes_priority() {
        let mut answer =
            json!({"value": false, "extensionControlled":true, "extensionName":"iCloud Passwords"});
        let manager = Manager::parse(&answer).unwrap();
        assert!(!manager.autofill);
        assert!(manager.control.unwrap().contains("iCloud Passwords"));
        answer["managed"] = json!(true);
        assert!(
            Manager::parse(&answer)
                .unwrap()
                .control
                .unwrap()
                .contains("organization")
        );
        assert!(Manager::parse(&json!({"error":"managed"})).is_none());
        assert_eq!(
            Manager::parse(&json!({"value":true})).unwrap().control,
            None
        );
    }

    #[test]
    fn apple_passwords_and_passkey_permission_are_independent_after_signing() {
        for (status, expected) in [
            ("deviceNotConfigured", PasskeyStatus::NotConfigured),
            ("notDetermined", PasskeyStatus::Ask),
            ("denied", PasskeyStatus::Denied),
            ("authorized", PasskeyStatus::Authorized),
        ] {
            let mut answer = json!({"status":status, "entitled":true, "applePasswords":true});
            assert_eq!(
                PasskeyAccess::parse(&answer),
                Some(PasskeyAccess {
                    status: expected,
                    apple_passwords: true
                })
            );
            answer["applePasswords"] = json!(false);
            assert!(!PasskeyAccess::parse(&answer).unwrap().apple_passwords);
        }
        let unentitled = json!({"entitled":false, "status":"authorized", "applePasswords":true});
        assert_eq!(
            PasskeyAccess::parse(&unentitled),
            Some(PasskeyAccess {
                status: PasskeyStatus::Unavailable,
                apple_passwords: false
            })
        );
        assert!(PasskeyAccess::parse(&json!({"entitled":true,"status":"unknown"})).is_none());
        assert!(PasskeyAccess::parse(&Value::Null).is_none());
    }

    #[test]
    fn lists_and_searches() {
        let list = logins(&json!({"passwords": [
            {"origin": "https://github.com", "username": "octo"},
            {"origin": "https://example.com", "username": ""}
        ]}))
        .unwrap();
        let (all, keys) = matching(&list, "");
        assert_eq!(all, [0, 1]);
        assert_ne!(keys[0], keys[1]);
        assert_eq!(matching(&list, "git"), (vec![0], vec![keys[0]]));
        assert_eq!(matching(&list, "octo hub").0, [0]);
        assert_eq!(matching(&list, "example"), (vec![1], vec![keys[1]]));
        assert!(logins(&json!({"error": "x"})).is_none());
        assert_eq!(username_label(""), "(no username)");
        assert_eq!(list_title(None), "Saved passwords");
        assert_eq!(list_title(Some(1)), "1 saved password");
        assert_eq!(empty_title("x"), "No passwords match");
        assert_eq!(
            never_saved(&json!({"origins": ["https://a.test"]})),
            vec!["https://a.test"]
        );
    }

    #[test]
    fn changing_the_query_or_reloading_preserves_login_order_and_identity() {
        let mut seed = 11_u32;
        let mut list: Vec<_> = (0..10_000)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                Login {
                    origin: format!("https://site{}.example", seed % 43),
                    username: format!("User {i}"),
                }
            })
            .collect();
        let (_, keys) = matching(&list, "");
        for query in ["u", "us", "user", "user 9", "site4 user 99", "absent", ""] {
            let (positions, found) = matching(&list, query);
            let expected = list
                .iter()
                .filter(|l| matches_query(query, &[&l.origin, &l.username]));
            assert!(positions.iter().map(|&i| &list[i]).eq(expected), "{query}");
            assert!(positions.iter().map(|&i| keys[i]).eq(found), "{query}");
        }
        list.pop();
        list.remove(0);
        assert_eq!(matching(&list, "").1, keys[1..9_999]);
    }

    #[test]
    fn export_and_import() {
        #[cfg(windows)]
        assert!(
            export_status(
                &json!({"status": "succeeded"}),
                Some(r"C:\Users\Ada\Downloads\Bay Passwords.csv")
            )
            .contains("“Downloads”")
        );
        assert!(!export_status(&json!({"status": "succeeded"}), None).contains("“”"));
        assert!(
            shared_note(&["Work".into()])
                .unwrap()
                .contains("saved passwords")
        );
        assert_eq!(
            export_status(
                &json!({"status": "succeeded"}),
                Some("/Users/a/Desktop/Bay Passwords.csv")
            ),
            "Saved to “Desktop”. Delete the file once you’re done with it."
        );
        assert_eq!(export_status(&json!({"status": "cancelled"}), None), "");
        assert!(export_status(&json!({"status": "writeFailed"}), None).starts_with("Couldn’t"));
        assert_eq!(
            origin_of("https://a.test:8443/login?x"),
            "https://a.test:8443"
        );
        assert_eq!(origin_of("HTTPS://A.test:443/login"), "https://a.test");
        assert_eq!(origin_of("android://x"), "android://x");
        assert_eq!(origin_of("nope"), "nope");
        let rows = importable(&json!([
            {"url": "https://a.test/l", "username": "u", "password": "p"},
            {"url": "", "username": "u", "password": "p"},
            {"url": "https://b.test", "username": "u", "password": ""}
        ]));
        assert_eq!(
            rows,
            vec![("https://a.test".into(), "u".into(), "p".into())]
        );
        assert_eq!(masked("abc"), "•••");
        assert_eq!(masked(&"x".repeat(40)).chars().count(), 12);
    }

    /// Stands in for the app's wiped string.
    type Held = std::rc::Rc<String>;

    fn asked(purpose: Purpose, answer: Value) -> (Secret<Held>, Next) {
        let mut secret = Secret::Loading(purpose);
        let next = secret.answered(answer);
        (secret, next)
    }

    fn known(password: &str, shown: bool) -> Secret<Held> {
        Secret::Known {
            password: Held::new(password.to_owned()),
            shown,
        }
    }

    #[test]
    fn a_cancelled_reveal_is_not_an_empty_password() {
        let (secret, _) = asked(Purpose::Show, json!({"password": null}));
        assert_eq!(secret, Secret::Hidden(Hidden::Refused(Refusal::Cancelled)));
        assert_eq!(secret.password(), None);
        assert_eq!(secret.label(), "Hidden");
        assert!(secret.note().unwrap().contains("wasn’t unlocked"));

        let (secret, _) = asked(Purpose::Show, json!({"password": ""}));
        assert_eq!(secret, known("", true));
        assert_eq!(secret.note(), None);

        for answer in [
            json!({"error": "closed"}),
            json!({"error": "no answer"}),
            json!({}),
            Value::Null,
        ] {
            let (secret, _) = asked(Purpose::Hold, answer);
            assert_eq!(secret, Secret::Hidden(Hidden::Refused(Refusal::Failed)));
            assert!(secret.note().unwrap().starts_with("Couldn’t read"));
        }
        let (secret, _) = asked(Purpose::Hold, json!({"error": "No such password"}));
        assert_eq!(secret.note(), Some("This login is no longer saved."));
    }

    #[test]
    fn the_eye_shows_hides_and_asks_again() {
        let mut secret = known("abc", false);
        assert_eq!(secret.label(), "•••");
        assert_eq!(secret.press_eye(), Next::Nothing);
        assert_eq!(secret.label(), "abc");
        assert_eq!(secret.press_eye(), Next::Nothing);
        assert!(!secret.is_shown());

        let mut secret: Secret<Held> = Secret::Hidden(Hidden::Refused(Refusal::Cancelled));
        assert_eq!(secret.press_eye(), Next::Ask);
        assert_eq!(secret.press_eye(), Next::Nothing);
        assert_eq!(secret, Secret::Loading(Purpose::Hold));
        secret.press_eye();
        assert_eq!(secret.answered(json!({"password": "abc"})), Next::Nothing);
        assert_eq!(secret, known("abc", true));
        // Nothing is being asked for any more: another answer changes nothing.
        secret.answered(json!({"password": null}));
        assert_eq!(secret, known("abc", true));
    }

    #[test]
    fn an_edit_opens_only_with_a_revealed_password() {
        assert_eq!(known("abc", false).press_edit(), Next::Edit);

        let mut secret: Secret<Held> = Secret::Hidden(Hidden::Refused(Refusal::Cancelled));
        assert_eq!(secret.press_edit(), Next::Ask);
        assert_eq!(secret.press_edit(), Next::Nothing);
        assert_eq!(secret.answered(json!({"password": null})), Next::Nothing);
        assert_eq!(secret.password(), None);
        assert_eq!(secret.press_edit(), Next::Ask);
        assert_eq!(secret.answered(json!({"password": "abc"})), Next::Edit);
        assert_eq!(secret, known("abc", false));

        let mut loading: Secret<Held> = Secret::Loading(Purpose::Hold);
        assert_eq!(loading.press_edit(), Next::Nothing);
        assert_eq!(loading.answered(json!({"password": "abc"})), Next::Edit);
    }

    #[test]
    fn a_change_counts_only_when_the_engine_says_so() {
        assert_eq!(changed(&json!({"ok": true})), Ok(()));
        for (error, refusal) in [
            ("Not authenticated", Refusal::Cancelled),
            ("No such password", Refusal::Gone),
            ("Could not change the password", Refusal::Failed),
            ("The password store didn’t take the change", Refusal::Failed),
            ("closed", Refusal::Failed),
        ] {
            assert_eq!(changed(&json!({"error": error})), Err(refusal));
            assert!(
                refusal
                    .save_line()
                    .to_lowercase()
                    .contains("nothing was changed")
            );
        }
        assert_eq!(changed(&Value::Null), Err(Refusal::Failed));
        assert_ne!(Refusal::Cancelled.save_line(), Refusal::Failed.save_line());
    }

    #[test]
    fn an_import_goes_past_logins_already_saved() {
        let login = |n: usize| Login {
            origin: format!("https://site{n}.test"),
            username: "u".to_owned(),
        };
        let refused = json!({"error": "Could not save the password (invalid, or already saved)"});
        // Ten rows, the first and fifth of them saved before.
        let existing = vec![login(0), login(4)];
        let mut import = Import::new(existing.clone());
        for n in 0..10 {
            let answer = if existing.contains(&login(n)) {
                refused.clone()
            } else {
                json!({"ok": true})
            };
            import.count(login(n), &answer);
        }
        assert_eq!(import.saved, 8);
        assert_eq!(import.text(), "Imported 8 passwords. 2 were already saved.");

        // A row the file repeats, one the engine won't have, and one it never answered for.
        import.count(login(9), &refused);
        import.count(login(10), &refused);
        import.count(login(11), &json!({"error": "no answer"}));
        assert_eq!(
            import.text(),
            "Imported 8 passwords. 3 were already saved. 2 couldn’t be saved."
        );

        // Without the list, a refusal can only be counted as not saved.
        let mut import = Import::new(Vec::new());
        import.count(login(0), &refused);
        assert_eq!((import.already_saved, import.not_saved), (0, 1));
    }

    #[test]
    fn an_import_says_how_many_and_never_calls_none_a_success() {
        let said = |saved, already_saved, not_saved| {
            Import {
                saved,
                already_saved,
                not_saved,
                ..Import::default()
            }
            .text()
        };
        assert_eq!(said(1, 0, 0), "Imported 1 password.");
        assert_eq!(
            said(1, 1, 1),
            "Imported 1 password. 1 was already saved. 1 couldn’t be saved."
        );
        assert_eq!(
            said(0, 2, 0),
            "No passwords were imported. 2 were already saved."
        );
        assert_eq!(
            said(0, 0, 0),
            "No passwords were imported. That file has no logins with both a website and a password."
        );
    }

    #[test]
    fn an_unlock_ends_and_takes_the_password_with_it() {
        let until = Some(UNLOCK_MS);
        assert!(unlocked(until, UNLOCK_MS - 1.));
        assert!(!unlocked(until, UNLOCK_MS));
        assert!(!unlocked(None, 0.));

        let mut secret = known("abc", true);
        secret.lock(false);
        assert_eq!(secret, Secret::Hidden(Hidden::Locked));
        assert_eq!(secret.password(), None);

        let mut secret = known("abc", true);
        secret.lock(true);
        assert!(secret.note().unwrap().contains("changes weren’t saved"));

        // One being asked for waits for its answer.
        let mut secret: Secret<Held> = Secret::Loading(Purpose::Show);
        secret.lock(false);
        assert_eq!(secret, Secret::Loading(Purpose::Show));
    }

    #[test]
    fn a_reveal_after_the_unlock_ended_starts_a_new_one() {
        let until = Some(1_000.);
        assert_eq!(unlocked_by_reveal(until, 999.), 1_000.);
        assert_eq!(unlocked_by_reveal(until, 1_000.), 1_000. + UNLOCK_MS);
        assert_eq!(unlocked_by_reveal(None, 5.), 5. + UNLOCK_MS);
    }

    #[test]
    fn the_lock_is_looked_for_often_and_on_time() {
        let ms = Duration::from_millis;
        assert_eq!(next_lock_check([], 0.), None);
        assert_eq!(next_lock_check([UNLOCK_MS], 0.), Some(ms(5_000)));
        assert_eq!(next_lock_check([90_000., 10_000.], 9_000.), Some(ms(1_000)));
        assert_eq!(next_lock_check([1_000.], 9_000.), Some(ms(0)));
    }
}
