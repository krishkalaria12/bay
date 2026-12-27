//! What the page menu holds, in order, so both phones show the same one. What is done to the page is lowest, nearest
//! the thumb; going elsewhere in Bay is highest.

/// Something the page menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PageMenuItem {
    Bookmarks,
    History,
    Downloads,
    Settings,
    NewPrivateTab,
    Reader,
    Translate,
    Zoom,
    SiteSettings,
    /// Opens `PageMenuLayout::more` inside the same sheet.
    More,
    Share,
    Save,
    Find,
    DesktopSite,
    Back,
    Forward,
    /// The address. A tap edits it, a hold copies it.
    Address,
    /// Closes the menu. It is where the bar's menu button was.
    Close,
    Reload,
    Stop,
    Outline,
    CompareSources,
    PinToStart,
    HideElements,
    ShowHidden,
    CopyMarkdown,
    ArchiveTab,
    /// Private's place for `ArchiveTab`: nothing there is archived.
    CloseTab,
    Inspect,
}

impl PageMenuItem {
    fn id(self) -> &'static str {
        match self {
            Self::Bookmarks => "page-bookmarks",
            Self::History => "page-history",
            Self::Downloads => "page-downloads",
            Self::Settings => "page-settings",
            Self::NewPrivateTab => "page-new-private",
            Self::Reader => "page-reader",
            Self::Translate => "page-translate",
            Self::Zoom => "page-zoom",
            Self::SiteSettings => "page-site-settings",
            Self::More => "page-more-tools",
            Self::Share => "page-share",
            Self::Save => "page-bookmark",
            Self::Find => "page-find",
            Self::DesktopSite => "page-desktop",
            Self::Back => "page-back",
            Self::Forward => "page-forward",
            Self::Address => "page-menu-url",
            Self::Close => "page-menu-close",
            Self::Reload => "page-reload",
            Self::Stop => "page-stop",
            Self::Outline => "page-outline",
            Self::CompareSources => "page-compare",
            Self::PinToStart => "page-pin",
            Self::HideElements => "page-hide-elements",
            Self::ShowHidden => "page-show-hidden",
            Self::CopyMarkdown => "page-markdown",
            Self::ArchiveTab | Self::CloseTab => "page-close-tab",
            Self::Inspect => "page-inspect",
        }
    }
}

/// An item in its place. One that is off keeps its place, so nothing moves under a thumb.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageMenuEntry {
    pub item: PageMenuItem,
    /// The id tests find it by.
    pub id: String,
    pub enabled: bool,
}

/// The page menu from top to bottom, then what More opens.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageMenuLayout {
    /// Four tiles: the rest of Bay.
    pub places: Vec<PageMenuEntry>,
    pub rows: Vec<PageMenuEntry>,
    /// Four tiles: what is done to this page most. None on the start page.
    pub actions: Vec<PageMenuEntry>,
    /// The bar's own row, from its start to its end.
    pub foot: Vec<PageMenuEntry>,
    pub more: Vec<PageMenuEntry>,
}

/// What the menu opened over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PageMenuContext {
    /// A page is open, not the start page.
    pub page: bool,
    pub privately: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    /// Reader can show the page, or is showing it.
    pub reader: bool,
    pub translate: bool,
    /// The page has headings to jump to.
    pub outline: bool,
    /// Elements are hidden on this page.
    pub hidden: bool,
}

fn entry(item: PageMenuItem, enabled: bool) -> PageMenuEntry {
    PageMenuEntry {
        item,
        id: item.id().into(),
        enabled,
    }
}

fn entries(items: impl IntoIterator<Item = PageMenuItem>) -> Vec<PageMenuEntry> {
    items.into_iter().map(|item| entry(item, true)).collect()
}

/// The menu for what is on screen.
#[uniffi::export]
pub fn page_menu(context: PageMenuContext) -> PageMenuLayout {
    use PageMenuItem as Item;
    let places = entries([
        Item::Bookmarks,
        Item::History,
        Item::Downloads,
        Item::Settings,
    ]);
    if !context.page {
        return PageMenuLayout {
            places,
            // Private's own start page is one already.
            rows: entries((!context.privately).then_some(Item::NewPrivateTab)),
            actions: Vec::new(),
            foot: foot(context),
            more: Vec::new(),
        };
    }
    PageMenuLayout {
        places,
        rows: vec![
            entry(Item::Reader, context.reader),
            entry(Item::Translate, context.translate),
            entry(Item::Zoom, true),
            entry(Item::SiteSettings, true),
            entry(Item::More, true),
        ],
        actions: entries([Item::Share, Item::Save, Item::Find, Item::DesktopSite]),
        foot: foot(context),
        more: more(context),
    }
}

fn foot(context: PageMenuContext) -> Vec<PageMenuEntry> {
    use PageMenuItem as Item;
    let mut foot = Vec::new();
    // Back keeps its place over a page, as in the bar.
    if context.page || context.can_go_back {
        foot.push(entry(Item::Back, context.can_go_back));
    }
    if context.can_go_forward {
        foot.push(entry(Item::Forward, true));
    }
    foot.extend(entries([Item::Address, Item::Close]));
    if context.page {
        let load = if context.loading {
            Item::Stop
        } else {
            Item::Reload
        };
        foot.push(entry(load, true));
    }
    foot
}

fn more(context: PageMenuContext) -> Vec<PageMenuEntry> {
    use PageMenuItem as Item;
    let close = if context.privately {
        Item::CloseTab
    } else {
        Item::ArchiveTab
    };
    entries(
        [
            (Item::Outline, context.outline),
            (Item::CompareSources, !context.privately && context.reader),
            (Item::PinToStart, !context.privately),
            (Item::HideElements, true),
            (Item::ShowHidden, context.hidden),
            (Item::CopyMarkdown, true),
            (close, true),
            (Item::Inspect, true),
        ]
        .into_iter()
        .filter_map(|(item, shown)| shown.then_some(item)),
    )
}

#[cfg(test)]
mod tests {
    use super::PageMenuItem as Item;
    use super::*;

    const PAGE: PageMenuContext = PageMenuContext {
        page: true,
        privately: false,
        can_go_back: true,
        can_go_forward: false,
        loading: false,
        reader: true,
        translate: true,
        outline: true,
        hidden: true,
    };

    fn items(entries: &[PageMenuEntry]) -> Vec<Item> {
        entries.iter().map(|entry| entry.item).collect()
    }

    fn off(menu: &PageMenuLayout) -> Vec<Item> {
        [
            &menu.places,
            &menu.rows,
            &menu.actions,
            &menu.foot,
            &menu.more,
        ]
        .into_iter()
        .flatten()
        .filter(|entry| !entry.enabled)
        .map(|entry| entry.item)
        .collect()
    }

    #[test]
    fn a_page_has_everything_in_the_plans_order() {
        let menu = page_menu(PAGE);
        assert_eq!(
            items(&menu.places),
            [
                Item::Bookmarks,
                Item::History,
                Item::Downloads,
                Item::Settings
            ]
        );
        assert_eq!(
            items(&menu.rows),
            [
                Item::Reader,
                Item::Translate,
                Item::Zoom,
                Item::SiteSettings,
                Item::More
            ]
        );
        assert_eq!(
            items(&menu.actions),
            [Item::Share, Item::Save, Item::Find, Item::DesktopSite]
        );
        assert_eq!(
            items(&menu.foot),
            [Item::Back, Item::Address, Item::Close, Item::Reload]
        );
        assert_eq!(
            items(&menu.more),
            [
                Item::Outline,
                Item::CompareSources,
                Item::PinToStart,
                Item::HideElements,
                Item::ShowHidden,
                Item::CopyMarkdown,
                Item::ArchiveTab,
                Item::Inspect
            ]
        );
        assert!(off(&menu).is_empty());
    }

    #[test]
    fn what_a_page_lacks_is_off_in_its_place_and_forward_comes_when_there_is_one() {
        let menu = page_menu(PageMenuContext {
            can_go_back: false,
            can_go_forward: true,
            loading: true,
            reader: false,
            translate: false,
            outline: false,
            hidden: false,
            ..PAGE
        });
        assert_eq!(off(&menu), [Item::Reader, Item::Translate, Item::Back]);
        assert_eq!(items(&menu.rows), items(&page_menu(PAGE).rows));
        assert_eq!(
            items(&menu.foot),
            [
                Item::Back,
                Item::Forward,
                Item::Address,
                Item::Close,
                Item::Stop
            ]
        );
        assert_eq!(
            items(&menu.more),
            [
                Item::PinToStart,
                Item::HideElements,
                Item::CopyMarkdown,
                Item::ArchiveTab,
                Item::Inspect
            ]
        );
    }

    #[test]
    fn a_private_page_closes_instead_of_archiving_and_is_never_pinned() {
        let menu = page_menu(PageMenuContext {
            privately: true,
            ..PAGE
        });
        let more = items(&menu.more);
        assert!(more.contains(&Item::CloseTab));
        assert!(!more.contains(&Item::CompareSources));
        assert!(!more.contains(&Item::ArchiveTab) && !more.contains(&Item::PinToStart));
        assert_eq!(more.last(), Some(&Item::Inspect));
        assert_eq!(items(&menu.rows), items(&page_menu(PAGE).rows));
    }

    #[test]
    fn the_start_page_has_the_places_and_a_private_tab() {
        let start = PageMenuContext {
            page: false,
            can_go_back: false,
            ..PAGE
        };
        let menu = page_menu(start);
        assert_eq!(items(&menu.places).len(), 4);
        assert_eq!(items(&menu.rows), [Item::NewPrivateTab]);
        assert!(menu.actions.is_empty() && menu.more.is_empty());
        assert_eq!(items(&menu.foot), [Item::Address, Item::Close]);

        let private = page_menu(PageMenuContext {
            privately: true,
            can_go_back: true,
            can_go_forward: true,
            ..start
        });
        assert!(private.rows.is_empty());
        assert_eq!(
            items(&private.foot),
            [Item::Back, Item::Forward, Item::Address, Item::Close]
        );
    }

    #[test]
    fn every_id_on_screen_is_its_own() {
        for bits in 0..512 {
            let on = |bit: u32| bits & (1 << bit) != 0;
            let menu = page_menu(PageMenuContext {
                page: on(0),
                privately: on(1),
                can_go_back: on(2),
                can_go_forward: on(3),
                loading: on(4),
                reader: on(5),
                translate: on(6),
                outline: on(7),
                hidden: on(8),
            });
            let ids: Vec<_> = [menu.places, menu.rows, menu.actions, menu.foot, menu.more]
                .concat()
                .into_iter()
                .map(|entry| entry.id)
                .collect();
            let unique: std::collections::HashSet<_> = ids.iter().collect();
            assert_eq!(unique.len(), ids.len());
        }
    }
}
