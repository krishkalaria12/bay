//! Drawing a list of files must not ask the disk about each of them every time. Included by path: the library links
//! the engine framework, which loads only from inside the app bundle.

#[path = "../src/file_presence/answers.rs"]
mod answers;

use std::time::{Duration, Instant};

use answers::{Answers, FRESH, KEPT};

const FRAME: Duration = Duration::from_millis(16);

fn paths(count: usize) -> Vec<String> {
    (0..count).map(|i| format!("/downloads/{i}.pdf")).collect()
}

fn draw(answers: &mut Answers, paths: &[String], now: Instant) -> Vec<bool> {
    paths.iter().map(|path| answers.ask(path, now)).collect()
}

/// Checks whatever is due, only `missing` being gone; how many were checked, and whether that changed anything.
fn check(answers: &mut Answers, missing: &[&str], now: Instant) -> (usize, bool) {
    let due = answers.take_due();
    let found: Vec<_> = due
        .into_iter()
        .map(|path| {
            let there = !missing.contains(&path.as_str());
            (path, there)
        })
        .collect();
    (found.len(), answers.answer(&found, now))
}

#[test]
fn a_list_drawn_again_and_again_is_checked_once() {
    let (mut answers, start, files) = (Answers::default(), Instant::now(), paths(100));
    assert_eq!(draw(&mut answers, &files, start), [true; 100]);
    assert_eq!(check(&mut answers, &[], start), (100, false));
    for frame in 1..=100 {
        draw(&mut answers, &files, start + FRAME * frame);
        assert!(!answers.any_due());
    }
}

#[test]
fn a_missing_file_changes_the_drawing_once() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    assert!(answers.ask("/a", start));
    assert_eq!(check(&mut answers, &["/a"], start), (1, true));
    assert!(!answers.ask("/a", start + FRAME));
    assert!(!answers.any_due());
    let later = start + FRESH;
    assert!(!answers.ask("/a", later));
    assert_eq!(check(&mut answers, &["/a"], later), (1, false));
}

#[test]
fn an_old_answer_stands_until_the_new_one() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    answers.ask("/a", start);
    check(&mut answers, &["/a"], start);
    let later = start + FRESH;
    assert!(!answers.ask("/a", later));
    assert_eq!(check(&mut answers, &[], later), (1, true));
    assert!(answers.ask("/a", later + FRAME));
}

#[test]
fn a_file_has_one_check_at_a_time() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    answers.ask("/slow", start);
    answers.ask("/slow", start);
    assert_eq!(answers.take_due(), ["/slow"]);
    for tick in 1..10 {
        assert!(answers.ask("/slow", start + FRESH * tick));
        assert!(!answers.any_due());
    }
}

#[test]
fn an_empty_path_is_missing_without_a_check() {
    let mut answers = Answers::default();
    assert!(!answers.ask("", Instant::now()));
    assert!(!answers.any_due());
}

#[test]
fn a_finished_download_does_not_inherit_its_paths_last_file() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    answers.ask("/a", start);
    check(&mut answers, &["/a"], start);
    answers.arriving("again");
    assert!(!answers.ask("/a", start + FRAME));
    answers.arrived("again", "/a");
    assert!(answers.ask("/a", start + FRAME));
    assert_eq!(check(&mut answers, &[], start + FRAME), (1, false));
    answers.arrived("again", "/a");
    answers.ask("/a", start + FRAME * 2);
    assert!(!answers.any_due());
}

#[test]
fn a_check_begun_before_the_file_changed_is_made_again() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    answers.ask("/a", start);
    let due = answers.take_due();
    answers.forget("/a");
    assert!(answers.ask("/a", start));
    assert!(!answers.any_due());
    let found: Vec<_> = due.into_iter().map(|path| (path, false)).collect();
    assert!(!answers.answer(&found, start));
    assert!(answers.ask("/a", start));
    assert_eq!(check(&mut answers, &[], start), (1, false));
}

#[test]
fn a_list_past_the_limit_settles() {
    let (mut answers, start, files) = (Answers::default(), Instant::now(), paths(KEPT + 50));
    for tick in 0..5 {
        let now = start + FRESH * tick;
        assert!(draw(&mut answers, &files, now).iter().all(|there| *there));
        assert_eq!(check(&mut answers, &[], now), (KEPT, false));
        draw(&mut answers, &files, now + FRAME);
        assert!(!answers.any_due());
    }
}

#[test]
fn files_no_longer_drawn_make_room() {
    let (mut answers, start) = (Answers::default(), Instant::now());
    draw(&mut answers, &paths(KEPT), start);
    check(&mut answers, &[], start);
    let later = start + FRESH;
    answers.ask("/new", later);
    assert_eq!(check(&mut answers, &["/new"], later), (1, true));
    assert!(!answers.ask("/new", later));
}
