//! The offline site icons shipped by lib/siteIcons.ts.

pub fn bundled(url: &str, dark: bool) -> Option<&'static str> {
    let page = url::Url::parse(url).ok()?;
    if !matches!(page.scheme(), "http" | "https")
        || !page.username().is_empty()
        || page.password().is_some()
    {
        return None;
    }
    let host = page.host_str()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    let first = page
        .path()
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default();
    Some(match host {
        "mail.google.com" => "gmail",
        "calendar.google.com" => "calendar",
        "docs.google.com" if first.is_empty() || first == "document" => "docs",
        "drive.google.com" => "drive",
        "app.slack.com" => "slack",
        "notion.so" | "notion.com" => "notion",
        "figma.com" => "figma",
        "github.com" if dark => "github-dark",
        "github.com" => "github",
        "linear.app" => "linear",
        "outlook.office.com" | "outlook.office365.com" | "outlook.live.com" => "outlook",
        "youtube.com" => "youtube",
        "open.spotify.com" => "spotify",
        "google.com" => "google",
        "duckduckgo.com" => "duckduckgo",
        "bing.com" => "bing",
        "kagi.com" => "kagi",
        "ecosia.org" => "ecosia",
        "search.brave.com" => "brave",
        "perplexity.ai" if dark => "perplexity-dark",
        "perplexity.ai" => "perplexity",
        "startpage.com" => "startpage",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docs_only_matches_its_root_and_document_paths() {
        assert_eq!(bundled("https://docs.google.com", false), Some("docs"));
        assert_eq!(
            bundled("https://docs.google.com/document/d/1", false),
            Some("docs")
        );
        assert_eq!(
            bundled("https://docs.google.com/spreadsheets/d/1", false),
            None
        );
    }

    #[test]
    fn sites_use_the_source_host_and_appearance_rules() {
        assert_eq!(
            bundled("https://www.GITHUB.com:443/x", true),
            Some("github-dark")
        );
        assert_eq!(bundled("https://github.com", false), Some("github"));
        assert_eq!(
            bundled("https://perplexity.ai", true),
            Some("perplexity-dark")
        );
        assert_eq!(bundled("https://x.github.com", false), None);
        assert_eq!(bundled("ftp://github.com", false), None);
        assert_eq!(bundled("https://me@github.com", false), None);
    }
}
