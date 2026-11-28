//! components/window/historyMenu.ts's back and forward lists.

use bay_runtime::history::{Entry, HistoryStep, Offset, choose, history_items, parse_entries};

fn entries(current: usize) -> Vec<Entry> {
    ["a", "b", "c", "d"]
        .iter()
        .enumerate()
        .map(|(i, name)| Entry {
            url: format!("https://{name}.com/"),
            title: if i == 1 {
                String::new()
            } else {
                name.to_uppercase()
            },
            current: i == current,
        })
        .collect()
}

#[test]
fn back_lists_the_earlier_pages_nearest_first_then_the_new_tab() {
    let list = entries(2);
    let items = history_items(&list, true, None, true, 15);
    let shown: Vec<(&str, Offset)> = items
        .iter()
        .map(|i| (i.title.as_str(), i.offset.clone()))
        .collect();
    assert_eq!(
        shown,
        [
            ("https://b.com/", Offset::Steps(-1)),
            ("A", Offset::Steps(-2)),
            ("New Tab", Offset::NewTab)
        ]
    );
    assert_eq!(
        choose(&list, &items[2], false),
        HistoryStep::NewTab {
            offset: -2,
            first: ("https://a.com/".into(), "A".into())
        }
    );
    assert_eq!(choose(&list, &items[0], false), HistoryStep::GoTo(-1));
}

#[test]
fn forward_lists_the_later_pages_and_on_a_new_tab_page_the_kept_one_first() {
    let list = entries(1);
    let items = history_items(&list, false, None, true, 15);
    assert_eq!(
        items.iter().map(|i| i.offset.clone()).collect::<Vec<_>>(),
        [Offset::Steps(1), Offset::Steps(2)]
    );
    let kept = history_items(&list, false, Some(("https://b.com/", "B")), true, 15);
    assert_eq!(kept[0].offset, Offset::Steps(0));
    assert_eq!(choose(&list, &kept[1], true), HistoryStep::Forward(1));
    assert!(history_items(&list, true, Some(("https://b.com/", "B")), true, 15).is_empty());
}

#[test]
fn the_new_tab_from_the_first_page_is_plain_back() {
    let list = entries(0);
    let items = history_items(&list, true, None, true, 15);
    assert_eq!(items.len(), 1);
    assert_eq!(choose(&list, &items[0], false), HistoryStep::Back);
    assert!(parse_entries(Some("not json")).is_empty());
    assert_eq!(
        parse_entries(Some(r#"[{"url":"https://a.com/","current":true}]"#))[0].current,
        true
    );
}
