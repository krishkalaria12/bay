//! Repeatable micro-benchmark suite for Bay's shared theme & widgets hot paths.
//!
//! Run with:
//! `cargo run --profile app -p bay-widgets --example widgets_bench`

use std::hint::black_box;
use std::time::Instant;

use bay_theme::{theme_for, theme_for_rc};
use bay_widgets::{ListItem, ListLayout, color};

fn bench<F: FnMut()>(name: &str, iters: usize, mut f: F) {
    for _ in 0..iters.clamp(1, 5) {
        f();
    }
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    let elapsed = start.elapsed();
    let per_iter_us = elapsed.as_secs_f64() * 1_000_000.0 / iters as f64;
    println!(
        "{name:<48} {:>10.2} us/op  ({iters} iters, {:.2} ms total)",
        per_iter_us,
        elapsed.as_secs_f64() * 1000.0
    );
}

fn main() {
    println!("=== Bay Shared Desktop Theme & Widgets Perf Bench ===");

    let key = "blue:dark:glass";

    bench("1. theme_for (4x/frame)", 2000, || {
        for _ in 0..4 {
            black_box(theme_for(key));
        }
    });

    bench("1b. theme_for_rc (4x/frame)", 2000, || {
        for _ in 0..4 {
            black_box(theme_for_rc(key));
        }
    });

    let theme = theme_for(key);
    bench("2. bay_widgets::color x500 (sidebar frame)", 2000, || {
        for _ in 0..100 {
            black_box(color(&theme.text_primary));
            black_box(color(&theme.text_tab));
            black_box(color(&theme.tab_hover));
            black_box(color(&theme.tab_pressed));
            black_box(color(&theme.icon));
        }
    });

    let items: Vec<ListItem> = (0..502)
        .map(|i| ListItem::new(format!("t:tab-{i}"), 32.0))
        .collect();
    bench("3. ListLayout::new (502 rows / frame)", 2000, || {
        black_box(ListLayout::new(&items));
    });

    bench("3b. ListLayout::from_heights (502 rows)", 2000, || {
        black_box(ListLayout::from_heights((0..502).map(|_| 32.0)));
    });
}
