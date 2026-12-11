//! The symbols a space can wear (components/spaces/icons.tsx SPACE_SET): each symbol's name, title and the words the
//! icon picker's search finds it by. A space's icon is an emoji, or SYMBOL_PREFIX and one of these.

pub const SYMBOL_PREFIX: &str = "symbol:";

/// (symbol, title, words).
pub const SPACE_SYMBOLS: [(&str, &str, &str); 90] = [
    ("house.fill", "Home", "home house"),
    ("briefcase.fill", "Work", "work job office"),
    ("building.2.fill", "Company", "company office business"),
    ("graduationcap.fill", "School", "school study university"),
    (
        "chevron.left.forwardslash.chevron.right",
        "Code",
        "code dev programming",
    ),
    ("terminal.fill", "Terminal", "terminal code shell dev"),
    ("cpu.fill", "Tech", "tech chip computer"),
    ("laptopcomputer", "Laptop", "laptop computer mac"),
    ("server.rack", "Servers", "servers backend infra"),
    ("hammer.fill", "Projects", "projects build make"),
    ("wrench.and.screwdriver.fill", "Tools", "tools fix build"),
    ("paintpalette.fill", "Art", "art design colour color"),
    ("paintbrush.pointed.fill", "Design", "design art brush"),
    ("pencil", "Writing", "writing write edit"),
    ("book.closed.fill", "Reading", "reading book"),
    ("books.vertical.fill", "Library", "library books study"),
    ("newspaper.fill", "News", "news paper articles"),
    ("doc.text.fill", "Docs", "docs documents notes"),
    ("checklist", "To Do", "to do tasks list todo"),
    ("calendar", "Calendar", "calendar plan schedule"),
    ("tray.fill", "Inbox", "inbox mail"),
    ("envelope.fill", "Mail", "mail email inbox"),
    (
        "bubble.left.and.bubble.right.fill",
        "Chat",
        "chat messages talk",
    ),
    ("person.fill", "Me", "me personal profile"),
    ("person.2.fill", "Team", "team friends people"),
    (
        "figure.2.and.child.holdinghands",
        "Family",
        "family kids home",
    ),
    ("music.note", "Music", "music song"),
    ("headphones", "Audio", "audio music podcast"),
    ("guitars.fill", "Guitar", "guitar music band"),
    ("mic.fill", "Podcast", "podcast audio record"),
    ("film.fill", "Movies", "movies film cinema"),
    ("tv.fill", "TV", "tv watch shows streaming"),
    ("camera.fill", "Photos", "photos camera photography"),
    ("photo.fill", "Pictures", "pictures images gallery"),
    ("gamecontroller.fill", "Games", "games gaming play"),
    ("puzzlepiece.fill", "Puzzle", "puzzle extensions games"),
    ("cart.fill", "Shopping", "shopping buy store"),
    ("bag.fill", "Bag", "bag shopping store"),
    ("gift.fill", "Gifts", "gifts present"),
    ("banknote.fill", "Finance", "finance money bank"),
    ("creditcard.fill", "Payments", "payments card money"),
    (
        "chart.line.uptrend.xyaxis",
        "Stocks",
        "stocks invest chart growth",
    ),
    ("chart.pie.fill", "Analytics", "analytics data chart"),
    ("airplane", "Travel", "travel flight trip"),
    ("car.fill", "Car", "car drive"),
    ("globe.americas.fill", "World", "world earth globe"),
    ("map.fill", "Maps", "maps places"),
    ("mountain.2.fill", "Outdoors", "outdoors hike mountains"),
    ("beach.umbrella.fill", "Holiday", "holiday vacation beach"),
    ("figure.run", "Fitness", "fitness run exercise"),
    ("dumbbell.fill", "Gym", "gym fitness workout"),
    ("sportscourt.fill", "Sports", "sports game court"),
    ("soccerball", "Football", "football soccer sport"),
    ("bicycle", "Cycling", "cycling bike"),
    ("fork.knife", "Food", "food eat recipes"),
    ("cup.and.saucer.fill", "Café", "café coffee tea"),
    ("wineglass.fill", "Drinks", "drinks wine bar"),
    ("leaf.fill", "Nature", "nature plant green"),
    ("tree.fill", "Forest", "forest tree nature"),
    ("flame.fill", "Fire", "fire hot"),
    ("drop.fill", "Water", "water drop"),
    ("snowflake", "Winter", "winter snow cold"),
    ("sun.max.fill", "Sun", "sun day summer"),
    ("moon.stars.fill", "Evenings", "evenings night moon"),
    ("cloud.fill", "Cloud", "cloud weather"),
    ("bolt.fill", "Energy", "energy lightning fast"),
    ("sparkles", "Magic", "magic sparkle ai"),
    ("pawprint.fill", "Pets", "pets animal"),
    ("cat.fill", "Cat", "cat pet animal"),
    ("dog.fill", "Dog", "dog pet animal"),
    ("bird.fill", "Bird", "bird animal"),
    ("fish.fill", "Fish", "fish animal sea"),
    ("ladybug.fill", "Bugs", "bugs bug insect"),
    ("heart.fill", "Personal", "personal love heart"),
    ("star.fill", "Favorites", "favorites star"),
    ("flag.fill", "Flag", "flag goal"),
    ("bookmark.fill", "Saved", "saved bookmark"),
    ("crown.fill", "Crown", "crown king best"),
    ("trophy.fill", "Trophy", "trophy win award"),
    ("target", "Goals", "goals target aim"),
    ("lightbulb.fill", "Ideas", "ideas idea think"),
    ("brain.head.profile", "Mind", "mind brain think learn"),
    ("atom", "Science", "science physics"),
    ("flask.fill", "Lab", "lab science test chemistry"),
    ("stethoscope", "Health", "health doctor medical"),
    ("cross.case.fill", "Medical", "medical health first aid"),
    ("lock.fill", "Private", "private secure lock"),
    ("shield.fill", "Security", "security safe"),
    ("key.fill", "Keys", "keys passwords"),
    ("globe", "Web", "web internet browse"),
];

/// What the icon is called (spaceIconTitle): its symbol's title, the emoji itself, or "Initial".
pub fn space_icon_title(icon: Option<&str>) -> String {
    match icon {
        Some(icon) => match icon.strip_prefix(SYMBOL_PREFIX) {
            Some(symbol) => SPACE_SYMBOLS
                .iter()
                .find(|(name, _, _)| *name == symbol)
                .map_or("Symbol", |(_, title, _)| title)
                .to_owned(),
            None => icon.to_owned(),
        },
        None => "Initial".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::symbol_colors::icon_color;

    #[test]
    fn titles_name_symbols_emoji_and_initials() {
        assert_eq!(space_icon_title(Some("symbol:globe")), "Web");
        assert_eq!(space_icon_title(Some("symbol:not-a-symbol")), "Symbol");
        assert_eq!(space_icon_title(Some("🌊")), "🌊");
        assert_eq!(space_icon_title(None), "Initial");
    }

    #[test]
    fn every_space_symbol_has_a_colour_in_both_appearances() {
        for (name, _, _) in SPACE_SYMBOLS {
            let icon = format!("{SYMBOL_PREFIX}{name}");
            assert!(icon_color(Some(&icon), false).is_some(), "{name} (light)");
            assert!(icon_color(Some(&icon), true).is_some(), "{name} (dark)");
        }
        assert_eq!(icon_color(Some("🌊"), false), None);
    }
}
