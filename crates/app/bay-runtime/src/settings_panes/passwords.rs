//! Settings › Passwords (Passwords.tsx, secretStorage.ts, workflows.ts): the saved logins as the pane lists them and
//! the words around them. Never a password itself: those stay in the engine until a sheet reveals one.

use serde::Deserialize;
use serde_json::Value;

use super::{lossy_string, parse_array, plural};
use crate::history_page::matches_query;

/// How long an unlock lasts, as Chrome's password page (kPasswordManagerAuthValidity).
pub const UNLOCK_MS: f64 = 5. * 60. * 1000.;

/// Where saved passwords live and what holds their key (PASSWORD_STORAGE, macOS).
pub const STORAGE: &str =
    "Saved on this Mac, separately for each space, and encrypted with a key in your Keychain.";

/// A saved login, by site and username (SavedPassword).
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Login {
    #[serde(deserialize_with = "lossy_string")]
    pub origin: String,
    #[serde(deserialize_with = "lossy_string")]
    pub username: String,
}

/// The logins nn_passwords_list answers.
pub fn logins(answer: &Value) -> Option<Vec<Login>> {
    parse_array(answer, "passwords")
}

/// The sites never saved for (nn_passwords_exceptions).
pub fn never_saved(answer: &Value) -> Vec<String> {
    super::privacy::origins(answer)
}

/// The logins a search finds, by site or username.
pub fn matching<'a>(list: &'a [Login], query: &str) -> Vec<&'a Login> {
    list.iter()
        .filter(|l| matches_query(query, &[&l.origin, &l.username]))
        .collect()
}

/// The list's header: how many, once known.
pub fn list_title(count: Option<usize>) -> String {
    count.map_or_else(
        || "Saved Passwords".to_owned(),
        |n| plural(n, "Saved Password"),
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
        "Also applies to {others}, which {} this space's website data.",
        if names.len() == 1 { "shares" } else { "share" }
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
        "Bay doesn't offer to save or fill logins here, so your password manager extension's own prompts are the only ones."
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
    let folder = path.and_then(|p| p.rsplit('/').nth(1)).unwrap_or_default();
    match answer.get("status").and_then(Value::as_str) {
        Some("succeeded") => {
            format!("Saved to “{folder}”. Delete the file once you're done with it.")
        }
        Some("writeFailed") => "Couldn't write the file. Try another folder.".to_owned(),
        Some("inProgress") => "An export is already running.".to_owned(),
        _ => String::new(),
    }
}

/// What an import says once it's done.
pub fn imported_text(saved: usize) -> String {
    format!("Imported {}.", plural(saved, "password"))
}

pub(crate) fn origin_prefix(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let ok = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    let host = rest.split(['/', '?', '#']).next()?;
    (ok && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// The site a password belongs to, as the engine keeps it: scheme and host (originOf).
pub fn origin_of(url: &str) -> String {
    origin_prefix(url).unwrap_or_else(|| url.to_owned())
}

/// The logins of an imported CSV (bay-import's rows) the engine is asked to save: those with an address and password.
pub fn importable(rows: &Value) -> Vec<(String, String, String)> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Row {
        url: String,
        username: String,
        password: String,
    }
    serde_json::from_value::<Vec<Row>>(rows.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|r| !r.url.is_empty() && !r.password.is_empty())
        .map(|r| (origin_of(&r.url), r.username, r.password))
        .collect()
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
        assert_eq!(matching(&list, "git").len(), 1);
        assert_eq!(matching(&list, "").len(), 2);
        assert_eq!(matching(&list, "octo hub").len(), 1);
        assert!(logins(&json!({"error": "x"})).is_none());
        assert_eq!(username_label(""), "(no username)");
        assert_eq!(list_title(None), "Saved Passwords");
        assert_eq!(list_title(Some(1)), "1 Saved Password");
        assert_eq!(empty_title("x"), "No passwords match");
        assert_eq!(
            never_saved(&json!({"origins": ["https://a.test"]})),
            vec!["https://a.test"]
        );
    }

    #[test]
    fn export_and_import() {
        assert_eq!(
            export_status(
                &json!({"status": "succeeded"}),
                Some("/Users/a/Desktop/Bay Passwords.csv")
            ),
            "Saved to “Desktop”. Delete the file once you're done with it."
        );
        assert_eq!(export_status(&json!({"status": "cancelled"}), None), "");
        assert!(export_status(&json!({"status": "writeFailed"}), None).starts_with("Couldn't"));
        assert_eq!(imported_text(1), "Imported 1 password.");
        assert_eq!(
            origin_of("https://a.test:8443/login?x"),
            "https://a.test:8443"
        );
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
}
