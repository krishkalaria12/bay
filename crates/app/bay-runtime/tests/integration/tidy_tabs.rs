//! Tidy Tabs: what the model is asked and what of its answer is used (@bay/core's tidyTabs.test.ts), and a run against
//! the store (lib/tidyWorkService.test.mjs, lib/tidyTabs.test.mjs).

use std::cell::Cell;

use bay_runtime::tidy_tabs::*;
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab};
use serde_json::{Value, json};

fn proposal(name: &str, tabs: &[f64]) -> Proposal {
    Proposal {
        name: name.to_owned(),
        tabs: tabs.to_vec(),
    }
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
fn preview_is_inert_and_accept_only_moves_reviewed_loose_tabs_in_one_edit() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    let preview = f.tidy.preview(&f.b, &run, None).unwrap();
    assert_eq!(preview.plan.new_groups.len(), 1);
    assert!(f.b.groups.is_empty());
    assert!(!f.tidy.is_running(&run.space_id));
    let run = f.begin();
    let preview = f
        .tidy
        .preview(
            &f.b,
            &run,
            Some(&group(
                "Reading",
                &matching(run.prompt.as_ref().unwrap(), &["nasa", "wikipedia"]),
            )),
        )
        .unwrap();
    f.b.toggle_pin(&f.ids[1]);
    let order = f.b.view_tab_ids(&f.w, None);
    assert!(matches!(
        f.tidy.accept(&mut f.b, &run, preview, |_| false),
        Outcome::Tidied { moved: 2, .. }
    ));
    assert!(f.group_of(&f.ids[1]).is_none());
    assert!(f.b.tabs[&f.ids[1]].pinned);
    f.b.undo_sidebar_edit(&f.w);
    assert!(f.b.groups.is_empty());
    assert_eq!(f.b.view_tab_ids(&f.w, None), order);
}

#[test]
fn preview_does_not_regroup_pages_that_navigated() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    let preview = f.tidy.preview(&f.b, &run, None).unwrap();
    f.b.tabs.get_mut(&f.ids[0]).unwrap().url = "https://example.org/changed".into();
    assert_eq!(
        f.tidy.accept(&mut f.b, &run, preview, |_| false),
        Outcome::Nothing
    );
    assert!(f.b.groups.is_empty());
}

#[test]
fn tidy_undo_never_pops_a_later_edit() {
    let mut f = fixture(&SITES, false);
    let run = f.begin();
    assert!(matches!(f.finish(&run, None), Outcome::Tidied { .. }));
    let id = bay_runtime::tidy_tabs::latest_edit(&f.b, &f.w)
        .unwrap()
        .to_owned();
    f.b.push_sidebar_undo(&f.w, "later", Value::Null);
    assert!(!bay_runtime::tidy_tabs::undo(&mut f.b, &f.w, &id));
    assert!(matches!(f.b.undo_sidebar_edit(&f.w), Some(Some((kind, _))) if kind == "later"));
    assert!(bay_runtime::tidy_tabs::undo(&mut f.b, &f.w, &id));
}
