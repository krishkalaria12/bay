//! A page's translation (components/site/pageWorkService.test.mjs, translateState.ts, pageTranslator.ts): the
//! tokens that tie a translation to its document, the page's batches, detection and the never-translate lists.

use bay_runtime::translate::{
    ApplyReply, BATCH, BATCH_CHARS, Batch, FOLLOW_MAX_MS, FOLLOW_MS, FollowSchedule, FollowWait,
    NextReply, Sample, Status, Translations, fake_translation, is_missing, is_never_translated,
    language_options, never_translate_sites, parse_blocks, source_language, translator_call,
    translator_invoke,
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

#[test]
fn translator_invoke_avoids_resending_install_and_reports_missing() {
    let full = translator_call("next", &[json!("t1"), json!(BATCH), json!(BATCH_CHARS)]);
    let fast = translator_invoke("next", &[json!("t1"), json!(BATCH), json!(BATCH_CHARS)]);
    assert!(fast.contains("Symbol.for(\"bay.translator\")"));
    assert!(fast.contains("t.next(...[\"t1\",8,2000])"));
    assert!(fast.contains(r#"{"missing":true}"#));
    assert!(
        fast.len() * 50 < full.len(),
        "expected translator_invoke ({} B) to be >50x smaller than translator_call ({} B)",
        fast.len(),
        full.len()
    );
    assert!(is_missing(&json!({"missing": true})));
    assert!(!is_missing(&json!({"missing": false})));
    assert!(!is_missing(&json!(true)));
}

#[test]
fn next_and_apply_replies_distinguish_ok_unchanged_stale_and_missing() {
    let ok = json!({
        "passages": [[1, [[2, "Bonjour"]]]],
        "more": true,
        "gone": false,
        "done": 1,
        "total": 4
    });
    match NextReply::parse(&ok) {
        Some(NextReply::Batch(batch)) => {
            assert_eq!(batch.passages.len(), 1);
            assert!(batch.more);
            assert_eq!(batch.done, 1);
            assert_eq!(batch.total, 4);
        }
        other => panic!("expected Batch, got {other:?}"),
    }
    let stale = json!({
        "passages": [],
        "more": false,
        "gone": true,
        "done": 0,
        "total": 0
    });
    assert_eq!(NextReply::parse(&stale), Some(NextReply::Stale));
    assert_eq!(
        NextReply::parse(&json!({"missing": true})),
        Some(NextReply::Missing)
    );
    assert_eq!(NextReply::parse(&json!(null)), None);

    assert_eq!(ApplyReply::parse(&json!(true)), Some(ApplyReply::Applied));
    assert_eq!(ApplyReply::parse(&json!(null)), Some(ApplyReply::Unchanged));
    assert_eq!(ApplyReply::parse(&json!(false)), Some(ApplyReply::Stale));
    assert_eq!(
        ApplyReply::parse(&json!({"missing": true})),
        Some(ApplyReply::Missing)
    );
    assert_eq!(ApplyReply::parse(&json!("unexpected")), None);
}

#[test]
fn follow_schedule_backs_off_when_idle_pauses_when_hidden_and_resets_on_work_or_wake() {
    let mut schedule = FollowSchedule::new();
    let expected = [600, 1_200, 2_400, 4_800, 9_600, 19_200, 30_000, 30_000];
    for ms in expected {
        assert_eq!(schedule.delay_ms(), ms);
        assert_eq!(schedule.next_wait(true), FollowWait::AfterMs(ms));
        assert_eq!(schedule.next_wait(false), FollowWait::Paused);
        schedule.note_idle();
    }
    assert_eq!(schedule.delay_ms(), FOLLOW_MAX_MS);

    schedule.wake();
    assert_eq!(schedule.delay_ms(), FOLLOW_MS);

    schedule.note_idle();
    schedule.note_idle();
    assert_eq!(schedule.delay_ms(), FOLLOW_MS * 4);
    schedule.note_work();
    assert_eq!(schedule.delay_ms(), FOLLOW_MS);
}

#[test]
fn translations_is_active_tracks_lifecycle() {
    let mut t = Translations::default();
    assert!(!t.is_active("tab"));
    let token = t.begin("tab", "fr", "en", 1);
    assert!(t.is_active("tab"));
    t.translated("tab", &token);
    assert!(t.is_active("tab"));
    t.ended("tab", &token);
    assert!(!t.is_active("tab"));
}

#[test]
fn idle_and_active_protocol_reduction_exceeds_ten_x() {
    // 10 translated tabs idling for 60s (1 active visible tab + 9 background tabs).
    let idle_tabs = 10usize;
    let window_ms = 60_000u64;
    let baseline_ticks = (window_ms / FOLLOW_MS) as usize;
    let baseline_idle_calls = idle_tabs * baseline_ticks * 3; // ours + next + ours
    let baseline_idle_bytes = idle_tabs
        * baseline_ticks
        * (translator_call("identity", &[]).len() * 2
            + translator_call("next", &[json!("t1"), json!(BATCH), json!(BATCH_CHARS)]).len());

    // Optimized: 9 hidden tabs are paused (0 calls); 1 visible tab uses FollowSchedule + 1 invoke/tick.
    let mut schedule = FollowSchedule::new();
    let mut elapsed = 0u64;
    let mut opt_idle_ticks = 0usize;
    loop {
        let FollowWait::AfterMs(wait) = schedule.next_wait(true) else {
            unreachable!()
        };
        elapsed += wait;
        if elapsed > window_ms {
            break;
        }
        opt_idle_ticks += 1;
        schedule.note_idle();
    }
    let invoke_next = translator_invoke("next", &[json!("t1"), json!(BATCH), json!(BATCH_CHARS)]);
    let opt_idle_calls = opt_idle_ticks; // 1 invoke per tick, 0 ours() IPCs
    let opt_idle_bytes = opt_idle_calls * invoke_next.len();

    assert_eq!(opt_idle_calls, 6);
    assert!(baseline_idle_calls / opt_idle_calls >= 500);
    assert!(baseline_idle_bytes / opt_idle_bytes >= 30_000);

    // Active 400-passage page (50 batches of 8 passages).
    let batches = 400 / BATCH;
    let results: Vec<(u64, String)> = (0..BATCH as u64)
        .map(|i| (i + 1, format!("Translated passage text {i}")))
        .collect();
    let baseline_active_calls = batches * 5; // 3x ours + next + apply
    let baseline_active_bytes = batches
        * (translator_call("identity", &[]).len() * 3
            + translator_call("next", &[json!("t1"), json!(BATCH), json!(BATCH_CHARS)]).len()
            + translator_call("apply", &[json!(results), json!("t1")]).len());

    let opt_active_calls = batches * 2; // next + apply only
    let opt_active_bytes = batches
        * (invoke_next.len() + translator_invoke("apply", &[json!(results), json!("t1")]).len());

    assert_eq!(baseline_active_calls, 250);
    assert_eq!(opt_active_calls, 100);
    assert!(baseline_active_bytes / opt_active_bytes >= 80);
}
