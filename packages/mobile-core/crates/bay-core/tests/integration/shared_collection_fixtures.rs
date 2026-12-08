//! Share links made by @bay/core sharedCollection.ts (lz-string), decoded and made again here byte for byte.

use bay_core::shared_collection::{
    CollectionKind, SharedCollection, SharedItem, app_url, decode, encode, link_count, token_of,
    web_url,
};
use serde_json::Value;

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/shared_collections.json")).unwrap()
}

fn item(value: &Value) -> SharedItem {
    match value["kind"].as_str() {
        Some("link") => SharedItem::Link {
            title: value["title"].as_str().unwrap().to_owned(),
            url: value["url"].as_str().unwrap().to_owned(),
        },
        _ => SharedItem::Folder {
            title: value["title"].as_str().unwrap().to_owned(),
            children: value["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(item)
                .collect(),
        },
    }
}

fn collection(json: &str) -> SharedCollection {
    let value: Value = serde_json::from_str(json).unwrap();
    SharedCollection {
        version: 1,
        kind: match value["kind"].as_str() {
            Some("split") => CollectionKind::Split,
            Some("selection") => CollectionKind::Selection,
            _ => CollectionKind::Folder,
        },
        title: value["title"].as_str().unwrap().to_owned(),
        children: value["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(item)
            .collect(),
    }
}

#[test]
fn tokens_from_the_js_codec_decode_and_encode_the_same() {
    for case in fixture()["out"].as_array().unwrap() {
        let token = case["token"].as_str().unwrap();
        let expected = collection(case["json"].as_str().unwrap());
        assert_eq!(decode(token).unwrap(), expected);
        assert_eq!(encode(&expected).unwrap(), token);
    }
}

#[test]
fn local_addresses_are_refused_as_the_js_codec_words_it() {
    for refusal in fixture()["refusals"].as_array().unwrap() {
        let url = refusal[0].as_str().unwrap();
        let message = refusal[1].as_str().unwrap();
        let shared = SharedCollection {
            version: 1,
            kind: CollectionKind::Folder,
            title: "x".into(),
            children: vec![SharedItem::Link {
                title: String::new(),
                url: url.into(),
            }],
        };
        assert_eq!(encode(&shared).unwrap_err().to_string(), message, "{url}");
    }
}

#[test]
fn a_tampered_token_is_refused_and_links_find_their_token() {
    let token = fixture()["out"][0]["token"].as_str().unwrap().to_owned();
    let mut bent = token.clone();
    bent.push('A');
    assert!(decode(&bent).is_err());
    assert!(decode("!!").is_err());
    assert_eq!(
        token_of(&format!("HTTPS://BayBrowser.in/share#{token}")),
        Some(token.as_str())
    );
    assert_eq!(
        token_of(&format!("https://bay.krishkalaria.in/share/#{token}")),
        Some(token.as_str())
    );
    assert_eq!(
        token_of(&format!("bay://share/#{token}")),
        Some(token.as_str())
    );
    assert_eq!(
        token_of(&format!("https://evil.example/share/#{token}")),
        None
    );
    let shared = decode(&token).unwrap();
    assert_eq!(
        web_url(&shared).unwrap(),
        format!("https://baybrowser.in/share/#{token}")
    );
    assert_eq!(app_url(&token).unwrap(), format!("bay://share/#{token}"));
    assert_eq!(link_count(&shared).unwrap(), 1);
}
