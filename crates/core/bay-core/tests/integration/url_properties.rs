use bay_core::input::{
    clean::clean_url,
    engines::built_in_engines,
    search_history::SearchTemplates,
    suggest::{
        SuggestEngine, SuggestHistory, SuggestOptions, SuggestTab, Suggestion, SuggestionIndex,
        SuggestionSource, build_suggestions,
    },
};

fn options() -> SuggestOptions {
    SuggestOptions {
        limit: 8,
        remote_limit: 0,
        pages_ahead: 4,
        now: 1000.,
        engine: SuggestEngine {
            name: "Google".into(),
            url: "https://www.google.com/search?q=%s".into(),
        },
        website_first: true,
        remote: vec![],
        current_tab_id: None,
        current_url: None,
        calculator_enabled: false,
    }
}

// RN 2dcab6993 introduced site switching. GPUI b47322f35 restricted it to a fully typed host.
#[test]
fn bare_host_switching_is_independent_of_tab_order_and_excludes_the_current_tab() {
    let tab = |id: &str, url: &str, time| SuggestTab {
        id: id.into(),
        url: url.into(),
        title: id.into(),
        favicon: None,
        custom_title: None,
        pinned_url: None,
        last_active_at: Some(time),
    };
    let mut pin = tab("pin", "https://login.other.org/session", 1.);
    pin.pinned_url = Some("https://www.example.com/home".into());
    let mut source = SuggestionSource {
        tabs: vec![
            pin,
            tab("older", "https://example.com/docs", 2.),
            tab("recent", "https://www.example.com/news", 3.),
        ],
        ..Default::default()
    };
    for _ in 0..2 {
        for _ in 0..3 {
            source.tabs.rotate_left(1);
            for prefix in ["exam", "example", "example.co"] {
                let result = build_suggestions(prefix, &source, &options());
                assert_eq!(format!("{prefix}{}", result.completion), "example.com");
                assert!(
                    matches!(
                        result.items.first(),
                        Some(Suggestion::Page { tab_id: None, .. })
                    ),
                    "{prefix}: {result:?}"
                );
            }
            for (current, winner) in [
                (None, "pin"),
                (Some("pin"), "recent"),
                (Some("recent"), "pin"),
            ] {
                let opts = SuggestOptions {
                    current_tab_id: current.map(str::to_owned),
                    ..options()
                };
                let result = build_suggestions("example.com", &source, &opts);
                assert!(
                    matches!(result.items.first(), Some(Suggestion::Page { tab_id: Some(id), .. }) if id == winner),
                    "current={current:?}, tabs={:?}, result={result:?}",
                    source.tabs
                );
            }
        }
        source.tabs.reverse();
    }
}

// GPUI a9fdcad11: grouping past searches must never substitute a previous destination on Enter.
#[test]
fn equivalent_search_history_keeps_the_exact_typed_destination() {
    let templates = SearchTemplates::new(built_in_engines());
    let base = "https://www.google.com/search";
    for words in ["red+pandas", "C%2B%2B", "%E6%9D%B1%E4%BA%AC"] {
        let previous = format!("{base}?q={words}&page=2&utm_source=old");
        let past = templates.recognize(&previous).unwrap();
        let source = SuggestionSource {
            history: vec![SuggestHistory {
                url: previous,
                title: "Earlier search".into(),
                favicon: None,
                visits: 8.,
                last_visit: 999.,
            }],
            ..Default::default()
        };
        let key = |url: &str| {
            templates
                .recognize(url)
                .filter(|s| s.key == past.key)
                .map(|_| "same-search")
        };
        let index = SuggestionIndex::new(&source, None, key);
        for value in ["new", "%2f%26", "a+b"] {
            let typed = format!("{base}?utm_source={value}&page=2&q={words}");
            assert_eq!(templates.recognize(&typed).unwrap().key, past.key);
            let result = index.suggest(&typed, &options(), key, |_| false);
            assert!(
                matches!(result.items.first(), Some(Suggestion::Page { url, .. }) if url == &typed),
                "{typed}: {result:?}"
            );
        }
    }
}

// 66c46d38e wired GPUI sharing to clean_url and made signatures veto the entire edit.
#[test]
fn moving_a_signature_from_fragment_to_any_query_position_protects_every_byte() {
    for key in ["sig", "Signature", "X-Amz-Signature", "X-Goog-Signature"] {
        for (i, byte) in key.bytes().enumerate() {
            let pair = format!("{}%{byte:02X}{}=a%2Bb==", &key[..i], &key[i + 1..]);
            let base = "https://example.com/a%2fb";
            let mut fields = vec!["utm_source=x", "k=%2f", "k=+", "fbclid=y"];
            let unsigned = format!("{base}?{}#?{pair}", fields.join("&"));
            assert_eq!(clean_url(&unsigned), format!("{base}?k=%2f&k=+#?{pair}"));
            for position in 0..=fields.len() {
                fields.insert(position, &pair);
                let signed = format!("{base}?{}#end", fields.join("&"));
                assert_eq!(clean_url(&signed), signed);
                fields.remove(position);
            }
        }
    }
}
