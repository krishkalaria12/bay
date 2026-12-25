package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserTab
import bay.design.BayIcon
import bay.design.BayText
import bay.design.TextVariant
import bay.design.Theme

/**
 * Tabs, with how many are open on this side. Holding it brings the spaces with their names, the nearest first, then a
 * new space and Private, under the tabs used last.
 */
@Composable
internal fun TabsButton(browser: BrowserModel, strings: Strings, bar: () -> Rect) {
    // As the tab view counts them: a pinned site's open tab shows in Pinned, not among the tabs.
    val count = if (browser.tabChoicesLocked) 0 else browser.switcherTabs.size
    val tabs = if (count > 1) strings.t("bar.tabsOpen", mapOf("count" to "$count")) else strings.t("bar.tabs")
    val space = browser.activeSpace
    val label = when {
        browser.inPrivate -> tabs + ", " + strings.t("tabs.private")
        browser.app.spaces.size > 1 && space != null -> strings.t("bar.inSpace", mapOf("label" to tabs, "space" to spaceName(space, strings)))
        else -> tabs
    }
    val spaces = { spaceItems(browser, strings) }
    val used = { usedTabs(browser, strings) }
    BarButton(
        "bar-tabs", label, browser::tapTabs, bare = true,
        actions = { (spaces().filterNot { it.current } + used().filter { it.tab == null }).asActions() },
        hold = Modifier.holdMenu(browser.holdMenu, HoldSide.START, bar, spaces, used),
    ) { TabStack(browser, count) }
}

/** The spaces from the bottom up, then a new one, then Private. In Private no space is the one showing. */
private fun spaceItems(browser: BrowserModel, strings: Strings): List<HoldItem> {
    val app = browser.app
    val places = app.spaces.map { space ->
        val name = spaceName(space, strings)
        HoldItem(
            "hold-space-${space.id}", name, BayIcon.TABS, spoken = strings.t("tabs.switchSpace", mapOf("name" to name)),
            space = space, current = !browser.inPrivate && space.id == app.activeSpaceId,
        ) { browser.switchSpace(space.id) }
    }
    return listOf(
        HoldItem("hold-private", strings.t("tabs.private"), BayIcon.PRIVATE, spoken = strings.t("private.tabs"), current = browser.inPrivate) {
            if (!browser.inPrivate) browser.enterPrivate()
        },
        HoldItem("hold-new-space", strings.t("tabsMenu.newSpace"), BayIcon.ADD, pick = browser::newSpace),
    ) + places.reversed()
}

/** The tabs used last on this side, and the steps back and forward through them. */
private fun usedTabs(browser: BrowserModel, strings: Strings): List<HoldItem> {
    if (browser.tabChoicesLocked) return emptyList()
    val recent = browser.recentChoices.take(RECENT).mapIndexed { index, tab ->
        HoldItem("hold-recent-$index", tab.title.ifEmpty { hostOf(tab.url) }, BayIcon.TABS, tab = tab) { browser.pickRecent(tab.id) }
    }
    val trail = listOf(false, true).filter { browser.app.store.canJumpTab(it) }.map { forward ->
        HoldItem(
            if (forward) "hold-trail-forward" else "hold-trail-back", strings.t(if (forward) "tabs.trailForward" else "tabs.trailBack"),
            if (forward) BayIcon.FORWARD else BayIcon.BACK,
        ) { browser.jumpTab(forward) }
    }
    return recent + trail
}

/** How many of the tabs used last a held Tabs shows. */
private const val RECENT = 3

/**
 * The Tabs button's face: the tabs used last before the one showing, as two small fanned cards
 * of their pictures, with the open tabs' count on a badge at their corner from two tabs on. The button's label says the
 * count, so TalkBack skips it.
 */
@Composable
private fun TabStack(browser: BrowserModel, count: Int) {
    val colors = Theme.colors
    val cards = browser.recentTabs
    Box(Modifier.size(26.dp, 30.dp).testTag("tab-count").clearAndSetSemantics {}) {
        cards.reversed().forEachIndexed { index, tab ->
            val front = index == cards.size - 1
            TabStackCard(
                browser.app, tab, 19.dp, 26.dp,
                Modifier.offset(x = if (front && cards.size > 1) 7.dp else 3.5.dp, y = if (front) 1.dp else 3.dp)
                    .graphicsLayer { rotationZ = if (cards.size == 1) 0f else if (front) 6f else -9f },
            )
        }
        if (count > 1) {
            Box(
                // On one line however many there are: the badge grows past the cards rather than wrapping inside them.
                Modifier.align(Alignment.TopEnd).offset(x = 12.dp, y = (-8).dp)
                    .wrapContentSize(Alignment.TopEnd, unbounded = true)
                    .sizeIn(minWidth = 16.dp, minHeight = 16.dp)
                    .border(1.5.dp, colors.surface, CircleShape)
                    .background(colors.foreground, CircleShape).padding(horizontal = 4.dp),
                contentAlignment = Alignment.Center,
            ) {
                BayText(if (count > 99) "99+" else "$count", variant = TextVariant.MICRO, weight = FontWeight.Bold, color = colors.background, maxLines = 1)
            }
        }
    }
}

/** One of the Tabs button's small cards: the tab's picture from its top, else its site's icon on the card. */
@Composable
private fun TabStackCard(app: bay.app.AppModel, tab: bay.core.BrowserTab, width: Dp, height: Dp, modifier: Modifier) {
    val colors = Theme.colors
    val shape = RoundedCornerShape(4.dp)
    val picture = rememberFileImage(tab.snapshot, with(LocalDensity.current) { (width * 3).roundToPx() })
    Box(
        modifier.size(width, height).shadow(2.dp, shape).background(colors.surface, shape)
            .border(1.dp, colors.foreground.copy(alpha = 0.18f), shape).clip(shape),
        contentAlignment = Alignment.Center,
    ) {
        when {
            picture != null -> Image(picture, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = androidx.compose.ui.layout.ContentScale.Crop)
            tab.url.isNotEmpty() -> SiteIcon(app, tab.url, width * 0.55f)
        }
    }
}
