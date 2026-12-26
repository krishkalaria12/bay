package bay.app.browser

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.BayTheme
import bay.design.IconSize
import bay.design.Motion
import bay.design.PrivateColor
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.clearOfSides

/** The theme of the side showing: Private is dark on its own surfaces whatever the phone's theme or the wallpaper. */
@Composable
internal fun SideTheme(browser: BrowserModel, dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) =
    BayTheme(dark, browser.inPrivate, content)

/** What the tab view and the start page stand on: the wallpaper, or Private's own surface, which fades in over it. */
@Composable
internal fun SideBackground(browser: BrowserModel) {
    val private by animateFloatAsState(if (browser.inPrivate) 1f else 0f, Motion.tint(), label = "private")
    if (private < 1f) Wallpaper(browser.app)
    if (private > 0f) Box(Modifier.fillMaxSize().graphicsLayer { alpha = private }.background(PrivateColor.surface))
}

/** Private's tab view: its cards, what Private is while there are none, or the lock. It has no space to swipe to. */
@Composable
internal fun PrivateTabs(browser: BrowserModel, strings: Strings, onSettings: () -> Unit) {
    val activity = LocalActivity.current
    val direction = LocalLayoutDirection.current
    val drop = remember(direction) { TabDrop(browser, direction) }
    val feeds = remember { FeedList(browser.app, browser.app.activeSpaceId) }
    Box(Modifier.fillMaxSize().testTag("private-tabs").onGloballyPositioned { browser.cardPlaces.screen = it }) {
        Column(Modifier.fillMaxSize().statusBarsPadding().clearOfSides()) {
            TabHeader(browser, strings, drop, feeds, onSettings)
            if (browser.locked) PrivateLock(strings) { activity?.let(browser::unlock) }
            else TabGrid(browser, strings, drop, feeds, onPreview = {}, Modifier.weight(1f).fillMaxWidth())
        }
    }
}

/** The start page of a private tab says what Private keeps from the phone, and what it doesn't, over the bar. */
@Composable
internal fun PrivateStart(strings: Strings) {
    Column(
        Modifier.fillMaxSize().testTag("private-start").verticalScroll(rememberScrollState(), reverseScrolling = true)
            .statusBarsPadding().clearOfSides().navigationBarsPadding().padding(horizontal = Space.xxl).padding(top = Space.lg, bottom = BarSize.height + Space.xxl),
        verticalArrangement = Arrangement.spacedBy(Space.md, Alignment.Bottom), horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayIconView(BayIcon.PRIVATE, size = 40.dp)
        BayText(strings.t("tabs.private"), Modifier.semantics { heading() }, variant = TextVariant.DISPLAY)
        PrivateWords(strings.t("private.notice"))
        PrivateWords(strings.t("private.kept"))
    }
}

/** What stands in Private's tab view while no private tab is open. */
@Composable
internal fun NoPrivateTabs(strings: Strings) {
    Column(
        Modifier.fillMaxWidth().padding(vertical = Space.xxl).testTag("private-empty"),
        verticalArrangement = Arrangement.spacedBy(Space.md), horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayIconView(BayIcon.PRIVATE, size = 40.dp)
        BayText(strings.t("private.empty"), variant = TextVariant.HEADLINE, textAlign = TextAlign.Center)
        PrivateWords(strings.t("private.notice"))
    }
}

@Composable
private fun PrivateWords(words: String) =
    BayText(words, Modifier.widthIn(max = 360.dp), variant = TextVariant.SUBHEAD, textAlign = TextAlign.Center, color = Theme.colors.muted)

/** The glasses on the button that opens Private and closes it, with how many private tabs are open. */
@Composable
internal fun Glasses(browser: BrowserModel) {
    val colors = Theme.colors
    val open = browser.inPrivate
    Box {
        BayIconView(BayIcon.PRIVATE, size = IconSize.control, color = if (open) colors.background else colors.foreground)
        val count = browser.privateCount
        if (count > 0) {
            Box(
                Modifier.align(Alignment.TopEnd).offset(x = 12.dp, y = (-10).dp).sizeIn(minWidth = 16.dp, minHeight = 16.dp)
                    .background(if (open) colors.background else colors.foreground, CircleShape).padding(horizontal = 4.dp).clearAndSetSemantics {},
                contentAlignment = Alignment.Center,
            ) {
                BayText(
                    if (count > 99) "99+" else "$count", variant = TextVariant.MICRO, weight = FontWeight.Bold,
                    color = if (open) colors.foreground else colors.background, maxLines = 1,
                )
            }
        }
    }
}
