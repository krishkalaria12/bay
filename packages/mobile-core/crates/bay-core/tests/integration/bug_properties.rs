//! Bounded generated inputs for sync ordering and shared-link regressions.

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use bay_core::shared_collection::{self, CollectionKind, SharedCollection, SharedItem};
use bay_core::sync::{
    canon::canonical,
    hlc::{Clock, format_hlc, hlc_wall, parse_hlc},
    order::{assign_positions, position_between},
    scope::{LogFile, LogKind, Op, ScopeState, ingest_log},
};
use indexmap::IndexSet;
use serde_json::{Map, Value, json};

const SEED: u64 = 0x4d6f_6269_6c65_2026;

struct Inputs(u64);

impl Inputs {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        n ^ (n >> 31)
    }

    fn at(&mut self, length: usize) -> usize {
        (self.next() % length as u64) as usize
    }

    fn shuffle<T>(&mut self, values: &mut [T]) {
        for end in (1..values.len()).rev() {
            let at = self.at(end + 1);
            values.swap(end, at);
        }
    }
}

#[test]
fn seeded_hlc_ticks_pass_wall_jumps_and_observed_stamps() {
    let mut inputs = Inputs(SEED);
    let wall = Arc::new(AtomicI64::new(1_700_000_000_000));
    let source = Arc::clone(&wall);
    let mut clock = Clock::new(
        "local.device",
        None,
        Box::new(move || source.load(Ordering::Relaxed)),
    );
    let mut last = clock.last();
    for case in 0..128 {
        wall.fetch_add(inputs.at(2001) as i64 - 1000, Ordering::Relaxed);
        let remote = format_hlc(
            wall.load(Ordering::Relaxed) + inputs.at(2001) as i64,
            inputs.next() % 128,
            "remote.device",
        );
        clock.observe(&remote);
        let tick = clock.tick();
        assert!(
            tick > last && tick > remote,
            "seed={SEED:#x} case={case} last={last} remote={remote} tick={tick}"
        );
        let parts = parse_hlc(&tick);
        assert_eq!(
            format_hlc(parts.wall, parts.counter, &parts.device),
            tick,
            "seed={SEED:#x} case={case}"
        );
        assert_eq!(hlc_wall(&tick), parts.wall, "seed={SEED:#x} case={case}");
        last = tick;
    }
}

#[test]
fn seeded_fractional_insertions_remain_between_neighbours() {
    let mut inputs = Inputs(SEED);
    let mut positions = Vec::<String>::new();
    for case in 0..128 {
        let at = inputs.at(positions.len() + 1);
        let before = at.checked_sub(1).map_or("", |i| positions[i].as_str());
        let after = positions.get(at).map(String::as_str);
        let next = position_between(before, after);
        assert!(
            next.as_str() > before && after.is_none_or(|a| next.as_str() < a),
            "seed={SEED:#x} case={case} before={before:?} after={after:?} next={next:?}"
        );
        assert!(
            !next.ends_with('0'),
            "seed={SEED:#x} case={case} next={next:?}"
        );
        positions.insert(at, next);
    }
    for case in 0..64 {
        let existing = (0..16)
            .map(|_| match inputs.at(4) {
                0 => None,
                1 => Some("0".to_owned()),
                _ => Some(positions[inputs.at(positions.len())].clone()),
            })
            .collect::<Vec<_>>();
        let assigned = assign_positions(&existing);
        assert!(
            assigned.windows(2).all(|pair| pair[0] < pair[1])
                && assigned.iter().all(|p| !p.is_empty() && !p.ends_with('0')),
            "seed={SEED:#x} case={case} existing={existing:?} assigned={assigned:?}"
        );
    }
}

#[test]
fn seeded_canonical_json_ignores_nested_object_key_order() {
    let mut inputs = Inputs(SEED);
    let pairs = [
        ("10", json!(1.0)),
        ("2", json!("two")),
        ("café", json!([null, true])),
        ("😀", json!("emoji")),
        ("a", json!(-0.0)),
    ];
    let expected = canonical(&Value::Object(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
    ));
    for case in 0..64 {
        let mut order = [0, 1, 2, 3, 4];
        inputs.shuffle(&mut order);
        let map: Map<String, Value> = order
            .into_iter()
            .map(|at| (pairs[at].0.to_owned(), pairs[at].1.clone()))
            .collect();
        let value = json!({"nested": [Value::Object(map)]});
        assert_eq!(
            canonical(&value),
            format!("{{\"nested\":[{expected}]}}"),
            "seed={SEED:#x} case={case}"
        );
    }
}

#[test]
fn seeded_sync_log_permutations_and_replays_preserve_tombstones() {
    let mut inputs = Inputs(SEED);
    for case in 0..64 {
        let mut logs = Vec::new();
        for seq in 1..=12 {
            let key = format!("tab/{}", (seq - 1) % 4);
            logs.push(LogFile {
                v: 1,
                kind: LogKind::Log,
                device: "writer".into(),
                seq,
                at: 1_700_000_000_000 + seq,
                ops: vec![Op {
                    k: key,
                    h: format_hlc(1_700_000_000_000 + seq, 0, "writer"),
                    v: (seq <= 8).then(|| json!({"revision": seq})),
                }],
            });
        }
        let mut expected = ScopeState::default();
        let mut clock = Clock::new("reader", None, Box::new(|| 0));
        let mut changed = IndexSet::new();
        for log in &logs {
            ingest_log(&mut expected, log, &mut clock, &mut changed);
        }
        inputs.shuffle(&mut logs);
        let mut actual = ScopeState::default();
        for log in &logs {
            ingest_log(&mut actual, log, &mut clock, &mut changed);
        }
        assert_eq!(
            actual.records,
            expected.records,
            "seed={SEED:#x} case={case} order={:?}",
            logs.iter().map(|l| l.seq).collect::<Vec<_>>()
        );
        assert_eq!(actual.records.len(), 4, "seed={SEED:#x} case={case}");
        assert!(
            actual.records.values().all(|record| record.v.is_none()),
            "seed={SEED:#x} case={case}"
        );
        changed.clear();
        for log in &logs {
            ingest_log(&mut actual, log, &mut clock, &mut changed);
        }
        assert!(changed.is_empty(), "seed={SEED:#x} case={case}");
        assert_eq!(
            actual.records, expected.records,
            "seed={SEED:#x} case={case}"
        );
    }
}

fn collection(url: String, title: String) -> SharedCollection {
    SharedCollection {
        version: 1,
        kind: CollectionKind::Folder,
        title: title.clone(),
        children: vec![SharedItem::Link { title, url }],
    }
}

#[test]
fn seeded_shared_collection_roundtrips_unicode_and_both_web_hosts() {
    let mut inputs = Inputs(SEED);
    for case in 0..32 {
        let title = format!("café 😀 東京 {}", inputs.next());
        let original = collection(
            format!("https://example{}.com/page", inputs.at(1000)),
            title,
        );
        let token = shared_collection::encode(&original).unwrap();
        assert_eq!(
            shared_collection::decode(&token).unwrap(),
            original,
            "seed={SEED:#x} case={case}"
        );
        for base in [
            "https://baybrowser.in/share/",
            "https://bay.krishkalaria.in/share/",
            "bay://share/",
        ] {
            let url = format!("{base}#{token}");
            assert_eq!(
                shared_collection::token_of(&url),
                Some(token.as_str()),
                "seed={SEED:#x} case={case} base={base}"
            );
        }
    }
}

#[test]
fn seeded_shared_collection_rejects_private_network_addresses() {
    let mut inputs = Inputs(SEED);
    for case in 0..32 {
        let octet = inputs.at(256);
        for host in [
            format!("10.{octet}.0.1"),
            format!("127.0.0.{octet}"),
            format!("172.{}.0.1", 16 + inputs.at(16)),
            format!("192.168.{octet}.1"),
            format!("[fc00::{octet:x}]"),
            format!("[fe80::{octet:x}]"),
            format!("[::ffff:127.0.0.{octet}]"),
        ] {
            let value = collection(format!("https://{host}/"), "private".into());
            assert!(
                shared_collection::encode(&value).is_err(),
                "seed={SEED:#x} case={case} host={host}"
            );
        }
    }
}

#[test]
fn seeded_filename_parts_are_independent_of_directory_separator() {
    let mut inputs = Inputs(SEED);
    for case in 0..128 {
        let name = format!(
            "café😀{}{}",
            inputs.next(),
            [".pdf", ".tar.gz", ".JPG", ""][inputs.at(4)]
        );
        let unix = format!("/downloads/nested/{name}");
        let windows = format!("C:\\downloads\\nested\\{name}");
        assert_eq!(
            bay_core::tidy_downloads::split_filename(&unix),
            bay_core::tidy_downloads::split_filename(&windows),
            "seed={SEED:#x} case={case} name={name}"
        );
    }
}
