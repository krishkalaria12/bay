//! Reproducible generated inputs for desktop regressions. No wall-clock timing assertions.

use std::cell::Cell;
use std::path::Path;

use bay_runtime::history_page::{CompiledQuery, matches_query};
use bay_runtime::lifecycle::{Lifecycle, Pressure, policy_for};
use bay_runtime::shortcuts::{Combo, combo_id};
use bay_runtime::tidy::rename_target;
use bay_runtime::windows::{WindowOp, Windows};
use bay_state::Browser;
use bay_state::store::{Clock, CreateWindow, NewTab, TabLive};

const SEED: u64 = 0x72a1_2026;

struct Rng(u64);
impl Rng {
    fn next(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 32) as usize % bound
    }
}

fn browser() -> Browser {
    Browser::with_clock(
        bay_state::store::resolve_typed,
        Clock::Manual(Cell::new(1_764_000_000_000.0)),
    )
}

#[test]
fn seeded_compiled_history_queries_match_a_reference_search() {
    let mut rng = Rng(SEED);
    let words = [
        "Hello", "WORLD", "café", "東京", "bücher", "🙂", "missing", "",
    ];
    for case in 0..128 {
        let query = format!(
            "{}\t{}",
            words[rng.next(words.len())],
            words[rng.next(words.len())]
        );
        let fields = [
            format!(
                "{} {}",
                words[rng.next(words.len())],
                words[rng.next(words.len())]
            ),
            "https://xn--bcher-kva.example/World".to_owned(),
        ];
        let refs: Vec<&str> = fields.iter().map(String::as_str).collect();
        let haystack = fields
            .iter()
            .flat_map(|f| {
                [
                    f.to_lowercase(),
                    bay_core::input::url::url_for_display(f).to_lowercase(),
                ]
            })
            .collect::<Vec<_>>()
            .join(" ");
        let expected = query
            .split_whitespace()
            .all(|word| haystack.contains(&word.to_lowercase()));
        assert_eq!(
            CompiledQuery::new(&query).matches(&refs),
            expected,
            "seed={SEED:x} case={case} query={query:?} fields={fields:?}"
        );
        assert_eq!(
            matches_query(&query, &refs),
            expected,
            "seed={SEED:x} case={case} query={query:?}"
        );
    }
}

#[test]
fn seeded_shortcut_modifier_order_and_key_case_preserve_identity() {
    let mut rng = Rng(SEED);
    for case in 0..128 {
        let key = char::from(b'a' + rng.next(26) as u8).to_string();
        let mut modifiers: Vec<String> = ["command", "control", "shift", "option", "function"]
            .into_iter()
            .filter(|_| rng.next(2) == 0)
            .map(str::to_owned)
            .collect();
        let original = Combo {
            key: key.clone(),
            modifiers: modifiers.clone(),
        };
        for i in (1..modifiers.len()).rev() {
            modifiers.swap(i, rng.next(i + 1));
        }
        let permuted = Combo {
            key: key.to_ascii_uppercase(),
            modifiers,
        };
        assert_eq!(
            combo_id(&original),
            combo_id(&permuted),
            "seed={SEED:x} case={case} combo={original:?}"
        );
        let both = bay_runtime::desktop_shortcuts::native_combo(&[
            key.clone(),
            "command".into(),
            "control".into(),
        ]);
        let control = bay_runtime::desktop_shortcuts::native_combo(&[key, "control".into()]);
        assert_ne!(
            combo_id(&both),
            combo_id(&control),
            "seed={SEED:x} case={case}"
        );
    }
}

#[test]
fn seeded_rename_disambiguation_keeps_the_parent_and_avoids_collisions() {
    let mut rng = Rng(SEED);
    let parent = Path::new("downloads");
    for case in 0..128 {
        let taken = rng.next(12);
        let stem = format!("report-{case}");
        let occupied: Vec<_> = (0..taken)
            .map(|i| {
                parent.join(if i == 0 {
                    format!("{stem}.pdf")
                } else {
                    format!("{stem} ({i}).pdf")
                })
            })
            .collect();
        let target = rename_target(&parent.join("original.pdf"), &format!("{stem}.pdf"), |p| {
            occupied.iter().any(|v| v == p)
        })
        .unwrap();
        let expected = if taken == 0 {
            format!("{stem}.pdf")
        } else {
            format!("{stem} ({taken}).pdf")
        };
        assert_eq!(target, parent.join(expected), "seed={SEED:x} case={case}");
        for invalid in [
            "../escape",
            "a/b",
            "a\\b",
            "drive:name",
            ".hidden",
            "",
            "name.",
        ] {
            assert!(
                rename_target(&target, invalid, |_| false).is_none(),
                "seed={SEED:x} case={case} invalid={invalid:?}"
            );
        }
    }
}

#[test]
fn seeded_warning_pressure_preserves_recent_busy_and_visible_tabs() {
    let mut rng = Rng(SEED);
    for case in 0..64 {
        let mut b = browser();
        let window = b.create_window(CreateWindow {
            url: Some("https://visible.test".into()),
            ..Default::default()
        });
        let mut loaded = Vec::new();
        for i in 0..20 {
            let id = b
                .new_tab(
                    &window,
                    NewTab {
                        url: Some(format!("https://hidden.test/{i}")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap();
            b.tabs.get_mut(&id).unwrap().last_active_at.0 = i as f64;
            loaded.push(id);
        }
        b.tabs.get_mut(&loaded[0]).unwrap().pinned = true;
        b.tabs.get_mut(&loaded[1]).unwrap().kept = Some(true);
        b.live.insert(
            loaded[2].clone(),
            TabLive {
                playing_audio: true,
                ..Default::default()
            },
        );
        b.live.insert(
            loaded[3].clone(),
            TabLive {
                is_loading: true,
                ..Default::default()
            },
        );
        let shown = b.active_tab_id(&window, None).unwrap();
        loaded.push(shown.clone());
        let mut life = Lifecycle::new(0.0);
        life.system.pressure = Pressure::Warning;
        life.system.physical_memory = ((1 + rng.next(64)) as u64) << 30;
        life.discarded.insert(loaded[4].clone());
        life.track_shown(&b, &loaded, 0.0);
        let threshold = policy_for(life.system.physical_memory).0 / 4.0;
        assert!(
            life.candidates(&b, &loaded, threshold - 1.0).is_empty(),
            "seed={SEED:x} case={case}"
        );
        let candidates = life.candidates(&b, &loaded, threshold + 1.0);
        assert_eq!(candidates.len(), 6, "seed={SEED:x} case={case}");
        assert!(
            candidates.iter().all(|id| !loaded[..5].contains(id)
                && id != &shown
                && !loaded[18..20].contains(id)),
            "seed={SEED:x} case={case} candidates={candidates:?}"
        );
        life.set_active(false, threshold + 1.0);
        assert_eq!(
            life.active_clock(threshold * 10.0),
            threshold + 1.0,
            "seed={SEED:x} case={case}"
        );
    }
}

#[test]
fn seeded_detached_windows_are_reopened_and_the_focused_window_opens_last() {
    let mut rng = Rng(SEED);
    for case in 0..64 {
        let mut b = browser();
        let ids: Vec<_> = (0..2 + rng.next(6))
            .map(|_| b.create_window(CreateWindow::default()))
            .collect();
        let focused = ids[rng.next(ids.len())].clone();
        b.ui.focused_window_id = Some(focused.clone());
        let mut host = Windows::default();
        let ops = host.plan(&b);
        let opened: Vec<_> = ops
            .iter()
            .filter_map(|op| match op {
                WindowOp::Open(spec) => Some(&spec.id),
                _ => None,
            })
            .collect();
        assert_eq!(opened.len(), ids.len(), "seed={SEED:x} case={case}");
        assert_eq!(
            opened.last().copied(),
            Some(&focused),
            "seed={SEED:x} case={case}"
        );
        assert!(host.plan(&b).is_empty(), "seed={SEED:x} case={case}");
        let detached = &ids[rng.next(ids.len())];
        host.detached(detached);
        let reopened: Vec<_> = host
            .plan(&b)
            .into_iter()
            .filter_map(|op| match op {
                WindowOp::Open(spec) => Some(spec.id),
                _ => None,
            })
            .collect();
        assert_eq!(
            reopened.as_slice(),
            std::slice::from_ref(detached),
            "seed={SEED:x} case={case}"
        );
    }
}
