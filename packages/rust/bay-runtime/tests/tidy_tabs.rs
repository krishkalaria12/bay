//! Tidy Tabs: what the model is asked and what of its answer is used (@bay/core's tidyTabs.test.ts), and a run against
//! the store (lib/tidyWorkService.test.mjs, lib/tidyTabs.test.mjs).

use std::cell::Cell;
use std::collections::HashSet;

use bay_runtime::tidy_tabs::*;
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, GroupPatch, NewTab};
use serde_json::{Value, json};

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn proposal(name: &str, tabs: &[f64]) -> Proposal {
    Proposal {
        name: name.to_owned(),
        tabs: tabs.to_vec(),
    }
}

#[test]
fn offered_from_six_tabs_with_one_loose_and_again_only_after_a_new_tab() {
    let seen = HashSet::from(["a".to_owned()]);
    assert!(!offers_tidy(MIN_TIDY_TABS - 1, &strings(&["a"]), None));
    assert!(offers_tidy(MIN_TIDY_TABS, &strings(&["a"]), None));
    assert!(!offers_tidy(MIN_TIDY_TABS, &[], None));
    assert!(!offers_tidy(MIN_TIDY_TABS, &strings(&["a"]), Some(&seen)));
    assert!(offers_tidy(
        MIN_TIDY_TABS,
        &strings(&["a", "b"]),
        Some(&seen)
    ));
}

#[test]
fn the_prompt_lists_each_tab_with_its_site_and_the_groups_it_can_join() {
    let tab = |title: &str, host: &str| (title.to_owned(), host.to_owned());
    let text = prompt(
        &[
            tab("Mars\n facts", "nasa.gov"),
            tab("", "example.com"),
            tab("Local", ""),
        ],
        &strings(&["Planets"]),
    );
    assert_eq!(
        text,
        "Here are my tabs, as 'id: title (site)':\n0: Mars facts (nasa.gov)\n1: example.com (example.com)\n2: Local\n\nI already have these groups. Reuse a name exactly only for a tab about that group's subject; a tab that isn't stays out of it: \"Planets\"."
    );
}

#[test]
fn the_prompt_stops_at_the_models_limit_and_clips_long_titles() {
    let tabs: Vec<(String, String)> = (0..MAX_TIDY_TABS + 5)
        .map(|i| ("x".repeat(200), format!("{i}.com")))
        .collect();
    let text = prompt(&tabs, &[]);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), MAX_TIDY_TABS + 1);
    assert!(lines[1].chars().count() < 100);
}

#[test]
fn a_plan_drops_lone_tabs_unknown_ids_and_tabs_another_group_took() {
    let made = plan(
        &[
            proposal("Planets", &[5., 0., 99., -1., 1.5]),
            proposal("Trip", &[0., 2., 2.]),
            proposal("Lone", &[3.]),
        ],
        6,
        &[],
    );
    assert_eq!(made.new_groups, [("Planets".to_owned(), vec![0, 5])]);
    assert!(made.joins.is_empty());
}

#[test]
fn a_plan_orders_groups_by_their_first_tab_and_merges_one_name_given_twice() {
    let made = plan(
        &[
            proposal("Work", &[4., 5.]),
            proposal("Trip", &[0.]),
            proposal("trip.", &[3.]),
        ],
        6,
        &[],
    );
    assert_eq!(
        made.new_groups,
        [
            ("Trip".to_owned(), vec![0, 3]),
            ("Work".to_owned(), vec![4, 5])
        ]
    );
}

#[test]
fn a_name_matching_an_existing_group_adds_to_it_even_for_one_tab() {
    let made = plan(
        &[proposal("PLANÉTS", &[2.])],
        3,
        &strings(&["Other group", "Planets"]),
    );
    assert_eq!(
        made,
        Plan {
            new_groups: Vec::new(),
            joins: vec![(1, vec![2])]
        }
    );
}

#[test]
fn catch_all_and_empty_names_leave_their_tabs_loose() {
    let made = plan(
        &[
            proposal("Miscellaneous", &[0., 1.]),
            proposal(" … ", &[2., 3.]),
        ],
        4,
        &[],
    );
    assert_eq!(made, Plan::default());
}

#[test]
fn a_name_is_capped_to_fit_a_row() {
    let long = proposal(
        "A very long group name that keeps going on and on",
        &[0., 1.],
    );
    let made = plan(&[long], 2, &[]);
    assert!(made.new_groups[0].0.chars().count() <= 32);
}

#[test]
fn the_settings_say_what_the_model_needs() {
    let note = |answer: &str| model_note(ModelStatus::parse(&json!(answer)), "Model.", "By site.");
    assert_eq!(note("available"), ("Model.".to_owned(), false));
    assert_eq!(
        note("off"),
        (
            "By site. Turn on Apple Intelligence for better results.".to_owned(),
            true
        )
    );
    assert!(note("preparing").1);
    assert!(!note("ineligible").1);
    assert!(note("needsNewerMacOS").0.ends_with("macOS 26 or later."));
    assert!(note("?").0.ends_with("isn't available right now."));
}

const SITES: [&str; 5] = [
    "https://nasa.gov/nasa",
    "https://wikipedia.org/saturn",
    "https://nasa.gov/jupiter",
    "https://booking.com/lisbon",
    "https://example.com/x",
];

struct Fixture {
    b: Browser,
    w: String,
    ids: Vec<String>,
    tidy: TidyTabs,
}

fn fixture(urls: &[&str], incognito: bool) -> Fixture {
    let mut b = Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    );
    let w = b.create_window(CreateWindow {
        url: Some(urls[0].to_owned()),
        incognito,
        ..Default::default()
    });
    let mut ids = vec![b.active_tab_id(&w, None).expect("a tab")];
    ids.extend(urls[1..].iter().map(|url| {
        b.new_tab(
            &w,
            NewTab {
                url: Some((*url).to_owned()),
                background: true,
                ..Default::default()
            },
        )
        .expect("a tab")
    }));
    Fixture {
        b,
        w,
        ids,
        tidy: TidyTabs::default(),
    }
}

impl Fixture {
    fn begin(&mut self) -> Run {
        self.tidy
            .begin(&self.b, &self.w, |_| false)
            .expect("a run starts")
    }

    fn finish(&mut self, run: &Run, answer: Option<Value>) -> Outcome {
        self.tidy.finish(&mut self.b, run, answer.as_ref())
    }

    /// A run whose model puts the tabs the prompt lists with `words` in one group.
    fn sort(&mut self, name: &str, words: &[&str]) -> Outcome {
        let run = self.begin();
        let answer = run
            .prompt
            .as_deref()
            .map(|p| group(name, &matching(p, words)));
        self.finish(&run, answer)
    }

    fn group_of(&self, tab: &str) -> Option<(String, Vec<String>)> {
        self.b
            .groups
            .values()
            .find(|g| g.tab_ids.iter().any(|t| t == tab))
            .map(|g| {
                let mut tabs = g.tab_ids.clone();
                tabs.sort();
                (g.name.clone(), tabs)
            })
    }

    fn tabs(&self, at: &[usize]) -> Vec<String> {
        let mut out: Vec<String> = at.iter().map(|i| self.ids[*i].clone()).collect();
        out.sort();
        out
    }

    fn offered(&self) -> bool {
        let space = &self.b.windows[&self.w].space_id;
        self.tidy.offered(&self.b, &self.w, space)
    }
}

fn group(name: &str, tabs: &[usize]) -> Value {
    json!([{ "name": name, "tabs": tabs }])
}

/// The prompt's ids for the tabs whose line has one of `words`: the list's order isn't the order they were opened in.
fn matching(prompt: &str, words: &[&str]) -> Vec<usize> {
    prompt
        .lines()
        .filter(|l| words.iter().any(|w| l.contains(w)))
        .filter_map(|l| l.split(':').next()?.parse().ok())
        .collect()
}

#[test]
fn the_models_groups_sort_tabs_by_topic_across_sites() {
    let mut f = fixture(&SITES, false);
    let space = f.b.windows[&f.w].space_id.clone();
    let run = f.begin();
    assert!(f.tidy.is_running(&space));
    let asked = run.prompt.clone().expect("the model is asked");
    assert!(asked.contains("(nasa.gov)"));
    let answer = group("Planets", &matching(&asked, &["nasa", "wikipedia"]));
    let outcome = f.finish(&run, Some(answer));
    assert_eq!(
        outcome,
        Outcome::Tidied {
            groups: 1,
            moved: 3,
            by_model: true
        }
    );
    assert_eq!(
        outcome_text(&outcome).expect("a toast").1,
        "3 tabs sorted into 1 group."
    );
    assert!(!f.tidy.is_running(&space));
    assert_eq!(
        f.group_of(&f.ids[0]),
        Some(("Planets".to_owned(), f.tabs(&[0, 1, 2])))
    );
    assert_eq!(f.group_of(&f.ids[3]), None);
}

#[test]
fn without_the_model_or_when_it_cant_answer_tabs_group_by_site() {
    for answer in [None, Some(Value::Null), Some(group("Alone", &[0]))] {
        let mut f = fixture(&SITES, false);
        let run = f.begin();
        let Outcome::Tidied { by_model, .. } = f.finish(&run, answer) else {
            panic!("nothing was tidied");
        };
        assert!(!by_model);
        assert_eq!(
            f.group_of(&f.ids[0]).map(|g| g.1),
            Some(f.tabs(&[0, 2])),
            "the tabs of one site are together"
        );
    }
}

#[test]
fn a_window_that_closes_or_shows_another_space_is_left_alone() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    let space = f.b.create_space("Work", None, None, None, None);
    f.b.switch_space(&f.w, &space);
    assert_eq!(
        f.finish(&run, Some(group("Planets", &[0, 1]))),
        Outcome::Gone
    );
    assert_eq!(f.group_of(&f.ids[0]), None);

    let mut f = fixture(&SITES, false);
    let run = f.begin();
    f.b.close_window(&f.w);
    assert_eq!(
        f.finish(&run, Some(group("Planets", &[0, 1]))),
        Outcome::Gone
    );
    assert!(f.b.groups.is_empty());
}

#[test]
fn a_plan_whose_tabs_changed_isnt_applied() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    f.b.new_tab(
        &f.w,
        NewTab {
            url: Some("https://example.org/new".to_owned()),
            background: true,
            ..Default::default()
        },
    );
    let outcome = f.finish(&run, Some(group("Planets", &[0, 1])));
    assert!(matches!(
        outcome,
        Outcome::Tidied {
            by_model: false,
            ..
        }
    ));
    assert!(f.b.groups.values().all(|g| g.name != "Planets"));
    assert!(f.group_of(&f.ids[0]).is_some());
}

#[test]
fn a_private_windows_tabs_never_reach_the_model() {
    let mut f = fixture(&[SITES[0], SITES[2]], true);
    let run = f.begin();
    assert_eq!(run.prompt, None);
    assert!(matches!(f.finish(&run, None), Outcome::Tidied { .. }));
}

#[test]
fn a_space_being_tidied_isnt_asked_twice_and_is_let_go_when_the_run_ends() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    assert_eq!(f.tidy.begin(&f.b, &f.w, |_| false), None);
    f.finish(&run, None);
    assert!(f.tidy.begin(&f.b, &f.w, |_| false).is_some());
}

#[test]
fn tabs_join_a_named_group_but_not_a_meetings() {
    let mut f = fixture(&SITES, false);
    let members = [f.ids[1].clone(), f.ids[2].clone()];
    let id =
        f.b.create_group(&members, None, None, None)
            .expect("a group");
    f.b.update_group(
        &id,
        GroupPatch {
            name: Some("Planets".to_owned()),
            ..Default::default()
        },
    );
    let run = f.tidy.begin(&f.b, &f.w, |g| g == id).expect("a run");
    assert!(!run.prompt.as_deref().unwrap().contains("\"Planets\""));
    f.finish(&run, Some(json!([])));
    f.b.undo_sidebar_edit(&f.w);

    let run = f.begin();
    assert!(run.prompt.as_deref().unwrap().contains("\"Planets\""));
    let mine = matching(run.prompt.as_deref().unwrap(), &["nasa"]);
    f.finish(&run, Some(group("planets", &mine)));
    assert_eq!(
        f.group_of(&f.ids[0]),
        Some(("Planets".to_owned(), f.tabs(&[0, 1, 2])))
    );
}

#[test]
fn after_a_run_tidy_waits_for_a_new_tab_and_undoing_it_offers_tidy_again() {
    let mut urls = SITES.to_vec();
    urls.push("https://example.org/y");
    let mut f = fixture(&urls, false);
    assert!(f.offered());
    f.sort("Planets", &["nasa", "wikipedia"]);
    assert!(!f.offered());
    f.b.undo_sidebar_edit(&f.w);
    assert_eq!(f.group_of(&f.ids[0]), None);
    assert!(f.offered());
    f.sort("Planets", &["nasa", "wikipedia"]);
    f.b.new_tab(
        &f.w,
        NewTab {
            url: Some("https://example.org/new".to_owned()),
            background: true,
            ..Default::default()
        },
    );
    assert!(f.offered());
    f.b.update_settings([("tidyTabs".to_owned(), json!(false))]);
    assert!(!f.offered());
}

#[test]
fn nothing_to_group_says_so() {
    let mut f = fixture(&["https://a.com"], false);
    let run = f.begin();
    assert_eq!(run.prompt, None, "a lone tab has nothing to be sorted with");
    let outcome = f.finish(&run, None);
    assert_eq!(outcome, Outcome::Nothing);
    assert_eq!(outcome_text(&outcome).unwrap().0, "Nothing to Tidy");
    assert_eq!(outcome_text(&Outcome::Gone), None);
}

#[test]
fn the_wave_rises_travels_and_flattens() {
    let mut wave = Wave::default();
    assert!(!wave.shown(0.));
    wave.set_running(true, 10.);
    assert_eq!(wave.height(10.), 0.);
    assert_eq!(wave.height(10. + WAVE_RAMP_SECONDS), 1.);
    let top = wave.points(WAVE_PERIOD, 11.);
    assert!(top.iter().all(|(_, y)| y.abs() <= WAVE_AMPLITUDE));
    // A period later it looks the same; a quarter of one on, it has travelled.
    let later = wave.points(WAVE_PERIOD, 11. + 1. / WAVE_CYCLES_PER_SECOND);
    assert!((top[3].1 - later[3].1).abs() < 1e-6);
    let moved = wave.points(WAVE_PERIOD, 11.05);
    assert!((top[0].1 - moved[0].1).abs() > 0.5);
    wave.set_running(false, 12.);
    assert!(wave.shown(12.1));
    assert!((wave.height(12.2) - 0.5).abs() < 1e-6);
    assert!(!wave.shown(12. + WAVE_RAMP_SECONDS));
}

#[test]
fn reducing_motion_during_a_run_retains_its_full_wave_for_400_milliseconds() {
    let mut divider = DividerWave::default();
    divider.update(true, false, 0.);
    assert_eq!(divider.update(true, true, 1.).unwrap().height(1.2), 1.);
    assert!(divider.shown(1.399));
    assert!(!divider.shown(1.401));
    assert!(divider.update(true, true, 1.401).is_none());
}

#[test]
fn a_run_started_with_reduced_motion_never_shows_a_wave() {
    let mut divider = DividerWave::default();
    assert!(divider.update(true, true, 1.).is_none());
    assert!(!divider.shown(2.));
}

#[test]
fn cancelling_the_reduced_motion_tail_keeps_the_wave_phase() {
    let mut divider = DividerWave::default();
    divider.update(true, false, 0.);
    let before = divider.update(true, true, 1.).unwrap();
    let resumed = divider.update(true, false, 1.2).unwrap();
    assert_eq!(before.points(30., 1.25), resumed.points(30., 1.25));
    assert!(divider.shown(2.));
}
