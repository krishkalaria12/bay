//! Anonymous raster requests for live item authors.

use serde_json::{Value, json};

/// The encoded image limit, enforced while the native transport receives it.
pub const MAX_BYTES: usize = 1024 * 1024;

/// An avatar never carries URL credentials, follows redirects or uses saved browser credentials.
pub fn request(uri: &str) -> Option<Value> {
    if uri.len() > 8192 {
        return None;
    }
    let url = url::Url::parse(uri).ok()?;
    if !matches!(url.scheme(), "https" | "http")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(json!({
        "url": url.as_str(), "method": "GET", "binary": true,
        "anonymous": true, "redirects": false, "maxResponseBytes": MAX_BYTES,
        "headers": [["Accept", "image/png,image/jpeg,image/webp,image/gif"]],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatar_requests_are_bounded_and_anonymous() {
        let spec = request("https://avatars.example/avatar.png").unwrap();
        assert_eq!(spec["maxResponseBytes"], MAX_BYTES);
        assert_eq!(spec["anonymous"], true);
        assert_eq!(spec["redirects"], false);
        assert_eq!(spec["binary"], true);
    }

    #[test]
    fn rejects_credentials_and_non_network_urls() {
        for uri in [
            "https://name:secret@example.com/a.png",
            "https://name@example.com/a.png",
            "file:///tmp/a.png",
            "data:image/png;base64,aA==",
            "javascript:alert(1)",
            "not an address",
        ] {
            assert!(request(uri).is_none(), "{uri}");
        }
        assert!(request("http://127.0.0.1:39817/a.png").is_some());
    }
}
