//! A page's translation (components/site/pageWorkService.test.mjs, translateState.ts, pageTranslator.ts): the
//! tokens that tie a translation to its document, the page's batches, detection and the never-translate lists.

use bay_runtime::translate::{
    Batch, Outcome, Sample, Status, Translations, fake_translation, is_never_translated,
    language_options, never_translate_sites, outcome_text, parse_blocks, progress_text,
    source_language, translator_call,
};
use serde_json::json;

#[test]
fn progress_cancellation_keeps_its_window_and_cannot_remove_a_newer_requests_toast() {
    use bay_runtime::translate::ProgressToasts;
    let mut progress = ProgressToasts::default();
    progress.start("tab", "window", 1);
    assert_eq!(progress.get("tab", 1).unwrap().window, "window");
    let cancelled = progress.cancel("tab").unwrap();
    assert_eq!(cancelled.window, "window");
    progress.start("tab", "window", 2);
    assert!(progress.get("tab", 1).is_none());
    assert!(progress.finish("tab", 1).is_none());
    let completed = progress.finish("tab", 2).unwrap();
    assert_ne!(completed.key, cancelled.key);
    assert!(progress.finish("tab", 2).is_none());
}

#[test]
fn closing_a_tab_removes_its_progress_after_the_store_has_forgotten_its_window() {
    use bay_runtime::translate::ProgressToasts;
    let mut progress = ProgressToasts::default();
    progress.start("gone", "old-window", 1);
    progress.start("open", "other-window", 2);
    let removed = progress.closed(|tab| tab == "open");
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].window, "old-window");
    assert!(progress.finish("gone", 1).is_none());
    assert_eq!(progress.finish("open", 2).unwrap().window, "other-window");
}

#[test]
fn a_document_that_was_replaced_never_gets_a_late_result() {
    let mut t = Translations::default();
    let first = t.begin("tab", "fr", "en", 1);
    assert!(t.ours("tab", &first));
    // Translated again (or reverted) while a batch was on its way: the old job's token is no longer the tab's.
    let second = t.begin("tab", "fr", "de", 2);
    assert_ne!(first, second);
    assert!(!t.ours("tab", &first));
    t.translated("tab", &first);
    assert_eq!(t.state("tab").status, Status::Translating);
    t.translated("tab", &second);
    assert_eq!(t.state("tab").status, Status::Translated);
    assert_eq!(t.state("tab").target.as_deref(), Some("de"));
}

#[test]
fn a_revert_ends_the_job_and_says_what_the_page_was_in() {
    let mut t = Translations::default();
    let token = t.begin("tab", "fr", "en", 1);
    t.translated("tab", &token);
    let reverted = t.revert("tab");
    assert_eq!(reverted.source.as_deref(), Some("fr"));
    assert!(reverted.translated);
    assert!(!t.ours("tab", &token));
    assert_eq!(t.state("tab").status, Status::Idle);
    assert!(t.state("tab").offered());
    assert!(!t.revert("tab").translated);
}

#[test]
fn a_replaced_document_ends_the_translation_and_offers_its_language() {
    let mut t = Translations::default();
    let token = t.begin("tab", "fr", "en", 1);
    t.translated("tab", &token);
    // The new document isn't being translated: the translation is over, and its language is offered.
    t.detected("tab", false, Some("es".into()));
    assert_eq!(t.state("tab").status, Status::Idle);
    assert_eq!(t.state("tab").source.as_deref(), Some("es"));
    // A running translation keeps its source.
    let token = t.begin("tab", "es", "en", 2);
    t.detected("tab", true, None);
    assert!(t.ours("tab", &token));
    assert_eq!(t.state("tab").source.as_deref(), Some("es"));
    t.retain(|_| false);
    assert_eq!(t.state("tab"), Default::default());
}

#[test]
fn a_page_in_a_language_the_person_reads_offers_nothing() {
    let mine = vec!["en-US".to_owned(), "fr-FR".to_owned()];
    let sample = Sample::parse(&json!({"lang": "de-DE", "text": "kurz", "active": false})).unwrap();
    assert_eq!(sample.detectable(), None);
    assert_eq!(sample.language(None).as_deref(), Some("de-DE"));
    assert_eq!(
        source_language(sample.language(None).as_deref(), &mine).as_deref(),
        Some("de-DE")
    );
    assert_eq!(source_language(Some("fr-CA"), &mine), None);
    assert_eq!(source_language(None, &mine), None);
    let long = Sample {
        text: "x".repeat(50),
        ..sample
    };
    assert!(long.detectable().is_some());
    assert_eq!(long.language(Some("es")).as_deref(), Some("es"));
}

#[test]
fn never_translated_sites_belong_to_a_space_and_private_windows_follow_the_default() {
    let sites = never_translate_sites(None, "work", "https://www.lemonde.fr/a", true).unwrap();
    assert_eq!(sites, json!({"work": ["lemonde.fr"]}));
    assert!(is_never_translated(
        Some(&sites),
        "default",
        "work",
        "https://lemonde.fr/b"
    ));
    assert!(!is_never_translated(
        Some(&sites),
        "default",
        "home",
        "https://lemonde.fr/b"
    ));
    let sites =
        never_translate_sites(Some(&sites), "default", "https://lemonde.fr/", true).unwrap();
    assert!(is_never_translated(
        Some(&sites),
        "default",
        "incognito:w2",
        "https://lemonde.fr/"
    ));
    let sites = never_translate_sites(Some(&sites), "work", "https://lemonde.fr/", false).unwrap();
    assert_eq!(sites["work"], json!([]));
    assert_eq!(
        never_translate_sites(None, "incognito:w2", "https://lemonde.fr/", true),
        None
    );
    assert_eq!(
        never_translate_sites(None, "work", "file:///a.html", true),
        None
    );
}

#[test]
fn a_batch_is_trusted_no_further_than_its_shape() {
    let batch = Batch::parse(&json!({
        "passages": [[1, [[2, "Bonjour "], [3, 7], [4, "le monde"]]], "junk", [5, [[6, "Salut"]]]],
        "more": true, "gone": false, "done": 2, "total": 5,
    }))
    .unwrap();
    assert_eq!(batch.passages.len(), 2);
    assert_eq!(
        batch.blocks(),
        vec![
            vec!["Bonjour ".to_owned(), "le monde".to_owned()],
            vec!["Salut".to_owned()]
        ]
    );
    assert!(batch.more);
    // The Mac kept the first passage together and lost the second: its pieces go one by one.
    let whole = parse_blocks(&json!([["Hello ", "world"], null]));
    let (out, loose) = batch.split(&whole);
    assert_eq!(out, vec![(2, "Hello ".to_owned()), (4, "world".to_owned())]);
    assert_eq!(loose, vec![(6, "Salut".to_owned())]);
    assert_eq!(Batch::parse(&json!(null)), None);
}

#[test]
fn what_the_app_says_of_a_translation() {
    let name = |l: &str| match l {
        "fr" => "French".to_owned(),
        "en" => "English".to_owned(),
        other => other.to_owned(),
    };
    let text = |o: Outcome| outcome_text(&o, name);
    assert_eq!(
        text(Outcome::Translated {
            target: "en".into()
        })
        .as_deref(),
        Some("Translated to English")
    );
    assert_eq!(
        text(Outcome::Unsupported {
            source: "fr".into(),
            target: "en".into()
        })
        .as_deref(),
        Some("Translation error (French to English isn't available)")
    );
    assert_eq!(
        text(Outcome::SameLanguage {
            target: "en".into()
        })
        .as_deref(),
        Some("Translation error (the page is already in English)")
    );
    assert_eq!(
        text(Outcome::UnknownLanguage).as_deref(),
        Some("Translation error (can't tell the page's language)")
    );
    assert_eq!(
        text(Outcome::Failed {
            reason: "no window".into()
        })
        .as_deref(),
        Some("Translation error (no window)")
    );
    assert_eq!(text(Outcome::Stopped), None);
    assert_eq!(progress_text(1, 4, 500, "English"), None);
    assert_eq!(
        progress_text(4, 4, 1500, "English"),
        Some((
            "Translating to English\u{2026}".to_owned(),
            "99%".to_owned()
        ))
    );
    assert_eq!(progress_text(1, 4, 1500, "English").unwrap().1, "25%");
}

#[test]
fn one_language_each_by_name_and_the_checks_stand_in() {
    let ids: Vec<String> = ["fr-FR", "fr", "de-DE", "es-419", "es"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let names = language_options(&ids, |id| match id {
        "fr" => "French".into(),
        "de-DE" => "German".into(),
        "es" => "Spanish".into(),
        other => other.into(),
    });
    assert_eq!(
        names,
        vec![
            ("fr".to_owned(), "French".to_owned()),
            ("de-DE".to_owned(), "German".to_owned()),
            ("es".to_owned(), "Spanish".to_owned())
        ]
    );
    assert_eq!(fake_translation("  Bonjour ", "en"), "  [en] Bonjour ");
    assert_eq!(fake_translation(" ", "en"), " ");
    let call = translator_call("next", &[json!("t1"), json!(8), json!(2000)]);
    assert!(call.contains("Symbol.for(\"bay.translator\")"));
    assert!(call.ends_with(".next(...[\"t1\",8,2000])));"));
}
