//! Settings › Live Folders' words (LiveFoldersPane): what each service shows, whom it's connected as, and the fields
//! its Connect sheet asks for.

use bay_live::gitlab::GITLAB_SITE;
use bay_live::{LiveAccount, LiveConfig};

/// What a service's folder shows.
pub fn description(source: &str) -> &'static str {
    match source {
        "github" => {
            "Your open pull requests and the ones waiting for your review, with checks and conflicts."
        }
        "gitlab" => {
            "Your open merge requests and the ones waiting for your review, on GitLab.com or your own site, with pipelines."
        }
        "bitbucket" => "Your open pull requests on Bitbucket Cloud, with build status.",
        "notion" => "Pages recently edited in your workspace.",
        "confluence" => "Pages you created, edited or watch.",
        _ => "Documents recently changed in your Drive.",
    }
}

/// The account a service is connected as: its name, with the login beside it where the name alone is ambiguous.
pub fn connected_as(source: &str, account: &LiveAccount) -> String {
    match account.name.as_deref() {
        Some(name) if !name.is_empty() && name != account.login => {
            if source == "github" || source == "gdrive" {
                format!("{name} ({})", account.login)
            } else {
                name.to_owned()
            }
        }
        _ => account.login.clone(),
    }
}

/// The Connect sheet's fields: (label, placeholder, value kept from before). Secrets always start empty.
pub fn field_specs(source: &str, config: LiveConfig) -> Vec<(&'static str, &'static str, String)> {
    match source {
        "github" => vec![
            ("Personal access token", "ghp_…", String::new()),
            ("OAuth app client ID", "Iv1.…", config.github_client_id),
        ],
        "gitlab" => vec![
            (
                "Site",
                GITLAB_SITE,
                if config.gitlab_site.is_empty() {
                    GITLAB_SITE.to_owned()
                } else {
                    config.gitlab_site
                },
            ),
            ("Personal access token", "glpat-…", String::new()),
        ],
        "bitbucket" => vec![
            (
                "Email or username",
                "you@example.com",
                config.bitbucket_user,
            ),
            ("API token", "", String::new()),
        ],
        "notion" => vec![("Internal integration secret", "ntn_…", String::new())],
        "confluence" => vec![
            (
                "Site",
                "https://your-team.atlassian.net",
                config.confluence_site,
            ),
            ("Email", "you@example.com", config.confluence_email),
            ("API token", "", String::new()),
        ],
        _ => vec![
            (
                "Client ID",
                "…apps.googleusercontent.com",
                config.google_client_id,
            ),
            ("Client secret", "", String::new()),
        ],
    }
}

/// What the Connect sheet says to do to get the service's token or client.
pub fn connect_help(source: &str) -> &'static str {
    match source {
        "github" => {
            "Paste a personal access token (classic: \"repo\" and \"read:org\" scopes; fine-grained: read access to pull requests, checks and metadata)."
        }
        "gitlab" => {
            "Create a personal access token with the read_api scope (your avatar › Edit profile › Access tokens). For a self-managed GitLab, enter its address instead of GitLab.com."
        }
        "bitbucket" => {
            "Create an API token (bitbucket.org › Personal settings › API tokens, with read access to pull requests and repositories), then enter your Atlassian account email with it. Bitbucket can't search review requests across repositories, so the folder lists your own pull requests."
        }
        "notion" => {
            "Create an internal integration at notion.so/my-integrations (read content; read user information for editor names), copy its secret, and share the pages or teamspaces you want with it (••• › Connections)."
        }
        "confluence" => {
            "Create an API token at id.atlassian.com › Security › API tokens, then enter your Confluence Cloud site and account email."
        }
        _ => {
            "In Google Cloud Console, enable the Drive API and create an OAuth client of type \"Desktop app\" (add yourself as a test user). Bay opens Google's consent page in a tab and reads the result from its redirect; it asks only to see your files' names and dates."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(login: &str, name: Option<&str>) -> LiveAccount {
        LiveAccount {
            login: login.into(),
            name: name.map(str::to_owned),
            avatar: None,
            connected_at: 0,
        }
    }

    #[test]
    fn names_the_account_with_its_login_where_ambiguous() {
        assert_eq!(
            connected_as("github", &account("ada", Some("Ada L"))),
            "Ada L (ada)"
        );
        assert_eq!(
            connected_as("notion", &account("ada", Some("Ada L"))),
            "Ada L"
        );
        assert_eq!(connected_as("notion", &account("ada", Some("ada"))), "ada");
        assert_eq!(connected_as("gdrive", &account("ada", None)), "ada");
    }

    #[test]
    fn keeps_what_was_typed_before_but_never_a_secret() {
        let config = LiveConfig {
            github_client_id: "Iv1.abc".into(),
            ..LiveConfig::default()
        };
        let github = field_specs("github", config);
        assert_eq!(github[0].2, "");
        assert_eq!(github[1].2, "Iv1.abc");
        assert_eq!(
            field_specs("gitlab", LiveConfig::default())[0].2,
            GITLAB_SITE
        );
    }
}
