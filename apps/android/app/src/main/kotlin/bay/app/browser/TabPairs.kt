package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.absolutePadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.Action
import bay.core.BrowserAction
import bay.core.BrowserTab
import bay.core.TabPair
import bay.core.pageTitle
import bay.core.tabPairRatio
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper

internal fun TabPair.containsTab(id: String) = id == leftId || id == rightId

/** Read the organizer once for the whole sheet. The held menu only needs the first choice. */
internal fun pairChoices(first: String, eligible: List<BrowserTab>, pairs: List<TabPair>): Sequence<BrowserTab> {
    if (eligible.none { it.id == first }) return emptySequence()
    val paired = buildSet {
        for (pair in pairs) {
            add(pair.leftId)
            add(pair.rightId)
        }
    }
    if (first in paired) return emptySequence()
    return eligible.asSequence().filter { it.id != first && it.id !in paired }
}

internal fun BrowserModel.canPair(first: String, second: String): Boolean {
    if (first == second || app.tabPairs.any { it.containsTab(first) || it.containsTab(second) }) return false
    val eligible = organizer.eligible
    return eligible.any { it.id == first } && eligible.any { it.id == second }
}

internal fun BrowserModel.pairTabs(left: String, right: String): Boolean {
    if (!canPair(left, right) || !app.dispatch(Action.PairTabs(left, right))) return false
    organizer.cancel()
    activate(if (app.activeTabId == right) right else left)
    app.telemetry.browserAction(BrowserAction.TAB_PAIRED, AppModel.now())
    return true
}

@Composable
internal fun widePairs(): Boolean {
    val width = LocalWindowInfo.current.containerDpSize.width.value.toDouble()
    return tabPairRatio(width, LocalConfiguration.current.smallestScreenWidthDp >= 600, 0.5) > 0
}

private fun BrowserModel.focusPane(id: String) {
    if (app.activeTabId == id) return
    capture(app.activeTabId)
    activate(id)
}

private fun BrowserModel.changePair(pair: TabPair, ratio: Double?) =
    app.dispatch(Action.ChangeTabPair(pair.leftId, pair.rightId, ratio))

/**
 * BayTabView.showPage() releases the previous compositor surface for this WindowAndroid.
 * Keep exactly one PagesHost. The other side is explicitly a saved preview, even on a large tablet.
 */
@Composable
internal fun PairPages(
    browser: BrowserModel, strings: Strings, reachable: Boolean, modifier: Modifier,
    visible: Boolean, topInset: Int, header: Color,
) {
    val app = browser.app
    val pair = app.tabPairs.firstOrNull { it.containsTab(app.activeTabId) && !browser.fullscreen }
    BoxWithConstraints(modifier) {
        val width = maxWidth
        val tablet = LocalConfiguration.current.smallestScreenWidthDp >= 600
        fun constrain(ratio: Double) = tabPairRatio(width.value.toDouble(), tablet, ratio)
        val base = if (pair == null) 0.0 else constrain(pair.ratio)
        val pixels = constraints.maxWidth.coerceAtLeast(1)
        var drag by remember(pair, pixels) { mutableFloatStateOf(0f) }
        val split = base > 0.0
        val fraction = when {
            !split -> 0.5
            drag == 0f -> base
            else -> constrain(base + drag / pixels)
        }
        val left = width * fraction.toFloat()
        val right = width - left
        val activeRight = pair?.rightId == app.activeTabId
        val reserve = if (pair == null) Modifier else Modifier.statusBarsPadding().padding(top = 48.dp)
        val inset = when {
            !split -> Modifier
            activeRight -> Modifier.absolutePadding(left = left + 4.dp)
            else -> Modifier.absolutePadding(right = right + 4.dp)
        }
        PagesHost(
            browser, reachable, Modifier.fillMaxSize().then(reserve).then(inset),
            visible = visible, topInset = if (pair == null) topInset else 0, header = header,
        )
        if (pair != null && visible && (browser.failure != null || browser.lifecycle.renderer != null)) {
            Box(Modifier.fillMaxSize().then(reserve).then(inset).clipToBounds()) {
                PageRecovery(browser, strings, Modifier)
            }
        }
        if (pair != null && visible) CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            if (split) {
                val other = if (activeRight) pair.leftId else pair.rightId
                app.tabs.firstOrNull { it.id == other }?.let { tab ->
                    Box(
                        Modifier.align(if (activeRight) Alignment.CenterStart else Alignment.CenterEnd)
                            .width((if (activeRight) left else right) - 4.dp).fillMaxHeight().padding(top = 48.dp)
                            .clipToBounds().testTag("tab-pair-preview").clickable(role = Role.Button) { browser.focusPane(other) },
                        contentAlignment = Alignment.Center,
                    ) {
                        TabPicture(browser, tab)
                        BayText(
                            strings.t("tabPair.preview"),
                            Modifier.background(Theme.colors.surface, RoundedCornerShape(Radius.control)).padding(Space.md),
                            variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, textAlign = TextAlign.Center,
                        )
                    }
                }
                Box(
                    Modifier.align(Alignment.CenterStart).offset(x = left - 4.dp).width(8.dp).fillMaxHeight()
                        .then(reserve).background(Theme.colors.surface),
                )
                Box(
                    Modifier.align(Alignment.CenterStart).offset(x = left - 24.dp).size(48.dp, 80.dp)
                        .testTag("tab-pair-resize").semantics {
                            contentDescription = strings.t("tabPair.resize")
                            progressBarRangeInfo = ProgressBarRangeInfo(
                                fraction.toFloat(), constrain(0.0).toFloat()..constrain(1.0).toFloat(),
                            )
                            setProgress { browser.changePair(pair, constrain(it.toDouble())) }
                        }.pointerInput(pair, pixels) {
                            detectHorizontalDragGestures(
                                onDragCancel = { drag = 0f },
                                onDragEnd = {
                                    browser.changePair(pair, constrain(base + drag / pixels))
                                    drag = 0f
                                },
                            ) { change, delta ->
                                change.consume()
                                drag += delta
                            }
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Box(Modifier.size(4.dp, 42.dp).background(Theme.colors.muted, RoundedCornerShape(2.dp)))
                }
            }
            Row(Modifier.fillMaxWidth().statusBarsPadding().height(48.dp).background(Theme.colors.surface)) {
                PaneTitle(browser, strings, pair.leftId, Modifier.width((left - 24.dp).coerceAtLeast(0.dp)))
                Box(
                    Modifier.size(48.dp).testTag("tab-pair-separate").semantics { contentDescription = strings.t("tabPair.separate") }
                        .clickable(role = Role.Button) { browser.changePair(pair, null) },
                    contentAlignment = Alignment.Center,
                ) { BayIconView(BayIcon.UNFOLD, size = IconSize.small) }
                PaneTitle(browser, strings, pair.rightId, Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun PaneTitle(browser: BrowserModel, strings: Strings, id: String, modifier: Modifier) {
    val tab = browser.app.tabs.firstOrNull { it.id == id } ?: return
    val title = pageTitle(tab.title, tab.url)
    val active = browser.app.activeTabId == id
    Box(modifier.fillMaxHeight().background(if (active) Theme.colors.accent.copy(alpha = 0.12f) else Color.Transparent)) {
        Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).fillMaxHeight().testTag("tab-pair-focus-$id").semantics { selected = active }
                    .clickable(role = Role.Button) { browser.focusPane(id) }.padding(start = Space.sm),
                horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(browser.app, tab.url, 20.dp)
                BayText(title, variant = TextVariant.FOOTNOTE, weight = FontWeight.Medium, maxLines = 1)
            }
            Box(
                Modifier.size(48.dp).testTag("tab-pair-close-$id")
                    .semantics { contentDescription = strings.t("tabs.closeLabel", mapOf("title" to title)) }
                    .clickable(role = Role.Button) { browser.discard(id) },
                contentAlignment = Alignment.Center,
            ) { BayIconView(BayIcon.CLOSE, size = IconSize.small) }
        }
        if (active) Box(Modifier.align(Alignment.BottomStart).fillMaxWidth().height(2.dp).background(Theme.colors.accent))
    }
}

@Composable
internal fun PairDropEdges(drop: TabDrop, strings: Strings) {
    val source = drop.source as? Landing.Card ?: return
    val beside = drop.browser.app.activeTabId
    if (!widePairs() || !drop.browser.canPair(source.id, beside)) return
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.SpaceBetween) {
            for (right in listOf(false, true)) {
                Column(
                    Modifier.width(80.dp).fillMaxHeight().background(Theme.colors.surface)
                        .landing(drop, Landing.Edge(right, beside)).padding(Space.xs),
                    horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center,
                ) {
                    BayIconView(BayIcon.TABS, size = IconSize.small)
                    BayText(strings.t("tabPair.create"), variant = TextVariant.CAPTION, textAlign = TextAlign.Center)
                }
            }
        }
    }
}

@Composable
internal fun PairCard(browser: BrowserModel, strings: Strings, pair: TabPair, width: Dp, height: Dp, modifier: Modifier) {
    val shape = RoundedCornerShape(Radius.tile)
    val app = browser.app
    val ids = listOf(pair.leftId, pair.rightId)
    DisposableEffect(ids) { onDispose { ids.forEach { browser.cardPlaces.remove(it) } } }
    CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
        Column(modifier.width(width).testTag("tab-pair-${pair.leftId}"), horizontalAlignment = Alignment.CenterHorizontally) {
            Row(
                Modifier.fillMaxWidth().height(height).clip(shape).background(Theme.colors.surface)
                    .border(2.dp, if (pair.containsTab(app.activeTabId)) Theme.colors.accent else Theme.colors.fill, shape)
                    .onGloballyPositioned { coords ->
                        ids.forEach { browser.cardPlaces.placed(it, coords) }
                    },
                horizontalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                for (id in ids) {
                    val tab = app.tabs.firstOrNull { it.id == id } ?: continue
                    val focused = pair.focusedRight == (pair.rightId == id)
                    val image = rememberFileImage(tab.snapshot, with(LocalDensity.current) { width.roundToPx() })
                    Column(
                        Modifier.weight(1f).fillMaxHeight().testTag("tab-pair-open-$id").semantics { selected = focused }
                            .background(if (focused) Theme.colors.accent.copy(alpha = 0.12f) else Theme.colors.fill)
                            .clickable(role = Role.Button) { browser.activate(id) },
                        verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        if (image == null) SiteIcon(app, tab.url)
                        else Image(image, null, Modifier.weight(1f).fillMaxWidth(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
                        BayText(pageTitle(tab.title, tab.url), Modifier.padding(Space.sm), variant = TextVariant.CAPTION, maxLines = 1)
                    }
                }
            }
            BayText(
                strings.t("tabPair.separate"),
                Modifier.testTag("tab-pair-separate-${pair.leftId}").clickable(role = Role.Button) { browser.changePair(pair, null) }
                    .padding(Space.md),
                variant = TextVariant.CAPTION, color = Theme.colors.overWallpaper,
            )
        }
    }
}
