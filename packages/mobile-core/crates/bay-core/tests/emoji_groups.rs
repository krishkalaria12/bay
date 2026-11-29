//! The icon picker's emoji categories split Unicode's list in order (EMOJI_GROUPS).

use bay_core::input::emoji::emoji_groups;

#[test]
fn every_emoji_falls_in_one_category_in_order() {
    let groups = emoji_groups();
    assert!(groups.len() >= 8);
    assert_eq!(groups[0].id, "people");
    assert_eq!(groups[0].emoji[0].value, "😀");
    assert_eq!(groups[0].emoji[0].name, "grinning face");
    let total: usize = groups.iter().map(|g| g.emoji.len()).sum();
    assert_eq!(total, 1870);
    assert!(
        groups
            .iter()
            .all(|g| !g.emoji.is_empty() && !g.symbol.is_empty())
    );
}
