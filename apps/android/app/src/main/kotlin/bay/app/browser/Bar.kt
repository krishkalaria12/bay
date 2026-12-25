package bay.app.browser

import androidx.activity.compose.LocalActivity
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.ContentDrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.LayoutDirection
import bay.core.Action
import bay.core.BarAddress
import bay.core.BarAddressIcon
import bay.core.TipId
import bay.core.barAddress
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.delay
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.BayTheme
import bay.design.Elevation
import bay.design.IconSize
import bay.design.Motion
import bay.design.PrivateColor
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.elevated
import bay.design.pressFeedback
import bay.design.reducedMotion
import bay.design.style
import bay.engine.NavigationState

/** Letters in the bar grow with the phone's, up to where the site's name would no longer fit beside its buttons. */
@Composable
internal fun BarText(content: @Composable () -> Unit) {
    val density = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale.coerceAtMost(BarSize.TEXT_MAX_SCALE)), content = content)
}

/**
 * The floating bar. Over a page and the start page: the tabs, where you are with the menu at its end, and a new tab. In
 * the tab view: the archive, the spaces and a new tab.
 */
@Composable
fun BrowserBar(browser: BrowserModel, strings: Strings, modifier: Modifier = Modifier) {
    Box(modifier, contentAlignment = Alignment.Center) {
        BarText {
            if (browser.tabsUp) TabViewBar(browser, strings) else PageBar(browser, strings)
        }
    }
}

/** What the bar and search are painted with: the theme's, or the dark that says private in both themes. */
internal class BarPaint(val surface: Color, val fill: Color, val ink: Color, val muted: Color)

@Composable
internal fun barPaint(privately: Boolean, surface: Color): BarPaint =
    if (privately) BarPaint(PrivateColor.surface, PrivateColor.fill, PrivateColor.ink, PrivateColor.muted)
    else Theme.colors.let { BarPaint(surface, it.fill, it.foreground, it.muted) }

@Composable
private fun PageBar(browser: BrowserModel, strings: Strings) {
    val privately = browser.activeTab?.private == true
    BayTheme(dark = isSystemInDarkTheme() || privately) {
        val colors = Theme.colors
        val paint = barPaint(privately, colors.surface)
        val slide = remember { SpaceSlide() }
        val frame = remember { arrayOf(Rect.Zero) }
        val accent = colors.accent
        Row(
            Modifier.fillMaxWidth().height(BarSize.height)
                .onGloballyPositioned { frame[0] = it.boundsInWindow() }
                .tabDrag(browser, up = { browser.liftBar() }) { slide.sliding || browser.holdMenu.open }
                // The ring round the bar the bar tip means, a little outside it.
                .then(if (browser.tip == TipId.BAR) Modifier.drawWithContent { drawContent(); ring(accent) } else Modifier)
                // A shadow only: it would clip to the capsule by default, cutting off the spaces a held Tabs raises above it.
                .elevated(Elevation.floating, CircleShape)
                .background(paint.surface, CircleShape)
                .border(0.5.dp, colors.hairline, CircleShape)
                .padding(BarSize.padding),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TabsButton(browser, strings, slide)
            AddressPill(browser, strings, paint, Modifier.padding(start = BarSize.gap).weight(1f))
            // The start page's address already searches for a new page, so it has no + beside it.
            AnimatedVisibility(
                browser.hasPage,
                enter = fadeIn(Motion.tint()) + expandHorizontally(Motion.snap.spec()),
                exit = fadeOut(Motion.tint()) + shrinkHorizontally(Motion.snap.spec()),
            ) {
                val holds = { newTabItems(browser, strings) }
                BarButton(
                    "bar-new-tab", strings.t(if (privately) "bar.newPrivateTab" else "bar.newTab"), { browser.searchNewTab() },
                    Modifier.padding(start = BarSize.gap), bare = true, actions = { holds().drop(1).asActions() },
                    hold = Modifier.holdMenu(browser.holdMenu, HoldSide.END, { frame[0] }, holds),
                ) { BayIconView(BayIcon.ADD, size = IconSize.control, color = paint.ink) }
            }
        }
    }
}

/** Where you are, or are heading while the bar is swiped: tap it to edit the address, hold it for what's done with one. */
@Composable
private fun AddressPill(browser: BrowserModel, strings: Strings, paint: BarPaint, modifier: Modifier) {
    val app = browser.app
    val activity = LocalActivity.current
    val locked = browser.tabChoicesLocked
    val heading = browser.tabSwipe.heading
    val url = when {
        // A locked private page's name stays as covered as the page.
        locked -> ""
        heading != null -> heading.tab?.url.orEmpty()
        browser.hasPage -> browser.activeUrl
        else -> ""
    }
    val privately = browser.activeTab?.private == true
    val address = rememberBarAddress(app, url, privately)
    val frame = remember { arrayOf(Rect.Zero) }
    // What a tap would show of a locked page waits for the unlock.
    fun behindLock(action: () -> Unit): () -> Unit = { if (locked) activity?.let(browser::unlock) else action() }
    Box(
        // Search draws the pill while it comes out of it and goes back.
        modifier.alpha(if (browser.searching == null) 1f else 0f).height(BarSize.button).clip(CircleShape).background(paint.fill)
            .onGloballyPositioned { frame[0] = it.boundsInWindow() },
    ) {
        LoadWash(if (browser.hasPage && heading == null) browser.activeNavigation else NavigationState.EMPTY, app.activeTabId, Modifier.matchParentSize())
        Row(verticalAlignment = Alignment.CenterVertically) {
            val holds = { if (browser.hasPage && !locked) addressItems(browser, strings) else emptyList() }
            val hold = Modifier.holdMenu(browser.holdMenu, HoldSide.START, { frame[0] }, holds)
            val spoken = strings.spoken(address)
            Row(
                Modifier.weight(1f).height(BarSize.button).testTag("bar-search")
                    .pressFeedback(onClick = behindLock(browser::searchFromBar)).then(hold)
                    .clearAndSetSemantics {
                        contentDescription = spoken
                        role = Role.Button
                        customActions = tabActions(browser, strings) + holds().asActions()
                    }
                    .padding(start = Space.md),
                horizontalArrangement = Arrangement.spacedBy(Space.sm),
                verticalAlignment = Alignment.CenterVertically,
            ) { PillAddress(app, strings, address, url, paint) }
            MenuButton(browser, strings, paint, behindLock {
                app.dispatch(Action.TipSeen(TipId.BLOCKING))
                browser.panel = Panel.PAGE
            })
        }
    }
    LoadingSpoken(browser, strings)
}

/** What the pill says of `url`. */
@Composable
internal fun rememberBarAddress(app: AppModel, url: String, privately: Boolean): BarAddress {
    val custom = app.preferences.customSearchUrl.takeIf { app.preferences.searchEngineId == "custom" }
    return remember(url, custom, privately) { barAddress(url, custom, privately) }
}

/** The pill's icon and words. */
@Composable
internal fun RowScope.PillAddress(app: AppModel, strings: Strings, address: BarAddress, url: String, paint: BarPaint) {
    AddressIcon(app, address, url, paint)
    BayText(
        address.text.ifEmpty { strings.t("search.placeholder") }, Modifier.weight(1f),
        variant = TextVariant.CALLOUT, weight = FontWeight.Medium, color = if (address.text.isEmpty()) paint.muted else paint.ink, maxLines = 1,
        // A long site is cut at its front, where anyone can write anything; its real domain is at the end.
        overflow = if (address.icon == BarAddressIcon.RESULTS || address.text.isEmpty()) TextOverflow.Ellipsis else TextOverflow.StartEllipsis,
    )
}

@Composable
internal fun AddressIcon(app: AppModel, address: BarAddress, url: String, paint: BarPaint) {
    when (address.icon) {
        BarAddressIcon.SITE -> SiteIcon(app, url, IconSize.row, bare = true, color = paint.ink)
        BarAddressIcon.PRIVATE -> BayIconView(BayIcon.PRIVATE, size = IconSize.row, color = paint.ink)
        BarAddressIcon.NOT_SECURE -> BayIconView(BayIcon.LOCK_OPEN, size = IconSize.row, color = Theme.colors.danger)
        BarAddressIcon.RESULTS -> BayIconView(BayIcon.SEARCH, size = IconSize.row, color = paint.ink)
        BarAddressIcon.START -> BayIconView(BayIcon.SEARCH, size = IconSize.row, color = paint.muted)
    }
}

/** What a screen reader says for the address: what a tap edits, then private and not secure when they are so. */
private fun Strings.spoken(address: BarAddress): String {
    val what = when {
        address.text.isEmpty() -> t("search.placeholder")
        address.searched -> t("bar.editSearch", mapOf("words" to address.text))
        else -> t("bar.editAddress", mapOf("site" to address.text))
    }
    return listOfNotNull(what, t("tabs.private").takeIf { address.privately }, t("pageMenu.notSecure").takeIf { address.notSecure }).joinToString(", ")
}

/** The tabs beside this one as actions, for a screen reader, which can't swipe the bar. */
private fun tabActions(browser: BrowserModel, strings: Strings): List<CustomAccessibilityAction> =
    listOf(1 to "bar.nextTab", -1 to "bar.previousTab").mapNotNull { (step, label) ->
        val tab = browser.tabSwipe.beside(step) ?: return@mapNotNull null
        CustomAccessibilityAction(strings.t(label)) {
            browser.swipedTo(tab.id)
            true
        }
    }

/** Holding the address: the likeliest nearest the finger, so lowest. */
private fun addressItems(browser: BrowserModel, strings: Strings): List<HoldItem> = listOfNotNull(
    HoldItem("hold-share", strings.t("pageMenu.share"), BayIcon.SHARE, browser::share),
    if (browser.activeNavigation.isLoading) HoldItem("hold-stop", strings.t("pageMenu.stop"), BayIcon.CLOSE, browser::stop)
    else HoldItem("hold-reload", strings.t("pageMenu.reload"), BayIcon.RELOAD, browser::reload),
    HoldItem("hold-paste", strings.t("search.pasteAndGo"), BayIcon.PASTE, browser::pasteAndGo).takeIf { browser.clipboardHasText },
    HoldItem("hold-copy", strings.t("pageMenu.copyLink"), BayIcon.LINK, browser::copyLink),
)

/** Holding +: the tab a tap would start comes first, then its other kind and, outside Private, the tab closed last. */
private fun newTabItems(browser: BrowserModel, strings: Strings): List<HoldItem> {
    val normal = HoldItem("hold-new-tab", strings.t("bar.newTab"), BayIcon.ADD) { browser.searchNewTab(false) }
    val hidden = HoldItem("hold-new-private", strings.t("bar.newPrivateTab"), BayIcon.PRIVATE) { browser.searchNewTab(true) }
    if (browser.activeTab?.private == true) return listOf(hidden, normal)
    if (!browser.canReopen) return listOf(normal, hidden)
    return listOf(normal, hidden, HoldItem("hold-reopen", strings.t("bar.reopenTab"), BayIcon.HISTORY, browser::reopenClosed))
}

/** ••• at the pill's end: a ring runs round it while a file comes in, then a dot stays until the file has been seen. */
@Composable
private fun MenuButton(browser: BrowserModel, strings: Strings, paint: BarPaint, onClick: () -> Unit) {
    val mark = browser.downloadMark
    val accent = Theme.colors.accent
    val label = when {
        mark == null -> strings.t("bar.menu")
        mark.finished -> strings.t("bar.menuDownloaded")
        mark.progress == null -> strings.t("bar.menuDownloadingUnknown")
        else -> strings.t("bar.menuDownloading", mapOf("percent" to "${(mark.progress * 100).toInt()}"))
    }
    val tipped = browser.tip == TipId.BLOCKING
    Box(
        Modifier.size(BarSize.button).testTag("bar-more")
            .then(if (tipped) Modifier.drawWithContent { drawContent(); ring(accent, inset = 4.dp.toPx()) } else Modifier)
            .pressFeedback(onClick = onClick)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) {
        BayIconView(BayIcon.MORE, size = IconSize.control, color = paint.ink)
        if (mark != null && !mark.finished) DownloadRing(mark.progress, accent, paint.ink)
        if (mark?.finished == true) Box(Modifier.align(Alignment.TopEnd).padding(top = 9.dp, end = 9.dp).size(8.dp).background(accent, CircleShape).testTag("bar-downloaded"))
    }
}

/** How much has come in, round •••; a file that doesn't say its size turns a short arc instead. */
@Composable
private fun DownloadRing(progress: Float?, accent: Color, track: Color) {
    val turned = if (progress == null && !reducedMotion()) {
        rememberInfiniteTransition(label = "download").animateFloat(0f, 360f, infiniteRepeatable(tween(1_200, easing = LinearEasing)), label = "download").value
    } else 0f
    val filled by animateFloatAsState(progress ?: 0.25f, Motion.settle.spec(), label = "downloaded")
    Canvas(Modifier.size(34.dp).testTag("bar-downloading")) {
        val stroke = Stroke(2.5.dp.toPx(), cap = StrokeCap.Round)
        val inset = stroke.width / 2
        val size = Size(size.width - stroke.width, size.height - stroke.width)
        drawArc(track.copy(alpha = 0.14f), 0f, 360f, false, Offset(inset, inset), size, style = stroke)
        drawArc(accent, turned - 90f, 360f * filled, false, Offset(inset, inset), size, style = stroke)
    }
}

/** Says when a page starts loading and when it's there, and nothing in between, while a screen reader is on. */
@Composable
private fun LoadingSpoken(browser: BrowserModel, strings: Strings) {
    val view = LocalView.current
    val tab = browser.app.activeTabId
    val loading = browser.hasPage && browser.activeNavigation.isLoading
    val said = remember(tab) { booleanArrayOf(false) }
    LaunchedEffect(tab, loading) {
        val reader = view.context.getSystemService(android.view.accessibility.AccessibilityManager::class.java)
        if (reader?.isTouchExplorationEnabled != true || loading == said[0]) return@LaunchedEffect
        // A stop that a redirect starts again at once is still the same load.
        if (!loading) delay(LOAD_SETTLE_MS * 2)
        said[0] = loading
        view.announceForAccessibility(strings.t(if (loading) "tabLife.loading" else "bar.pageLoaded"))
    }
}

/** The accent ring a tip draws round what it means, `inset` inside the bounds (a little outside them by default). */
private fun ContentDrawScope.ring(color: Color, inset: Float = -4.dp.toPx()) {
    drawRoundRect(
        color,
        topLeft = Offset(inset, inset),
        size = Size(size.width - inset * 2, size.height - inset * 2),
        cornerRadius = CornerRadius((size.height - inset * 2) / 2),
        style = Stroke(2.5.dp.toPx()),
    )
}

/**
 * The accent washing over the pill as its page loads: it runs to the end and fades once the page is there.
 * Chromium's progress starts over on each redirect and frame, and a load can stop and start again within a moment, so
 * within one load the wash only moves forward, and a stop only finishes it once it has lasted. A tab switch starts a
 * wash of its own.
 */
@Composable
private fun LoadWash(state: NavigationState, tabId: String, modifier: Modifier = Modifier) {
    val fill = remember(tabId) { Animatable(if (state.isLoading) maxOf(state.progress.toFloat(), LOAD_START) else 0f) }
    val shown = remember(tabId) { Animatable(if (state.isLoading) 1f else 0f) }
    val loading = state.isLoading
    LaunchedEffect(tabId, loading) {
        if (loading) {
            // A new load after the last one finished starts the wash again; one that resumes keeps its place.
            if (shown.value == 0f || fill.value >= 1f) fill.snapTo(0f)
            shown.animateTo(1f, tween(120))
        } else if (shown.value > 0f) {
            delay(LOAD_SETTLE_MS)
            fill.animateTo(1f, tween(200, easing = FastOutSlowInEasing))
            shown.animateTo(0f, tween(LOAD_FADE_MS))
            fill.snapTo(0f)
        }
    }
    val progress = state.progress.toFloat()
    LaunchedEffect(tabId, loading, progress) {
        if (!loading) return@LaunchedEffect
        val target = maxOf(progress, LOAD_START, fill.value)
        // Eases towards what's loaded, then creeps on while the page is still busy, never quite reaching the end.
        fill.animateTo(target, tween(320, easing = LinearOutSlowInEasing))
        while (true) {
            delay(400)
            fill.animateTo(fill.value + (LOAD_CREEP_LIMIT - fill.value).coerceAtLeast(0f) * 0.08f, tween(380, easing = LinearEasing))
        }
    }
    if (shown.value == 0f) return
    val accent = Theme.colors.accent
    Box(
        modifier.testTag("page-progress").clearAndSetSemantics {}.drawBehind {
            val width = size.width * fill.value.coerceIn(0f, 1f)
            val left = if (layoutDirection == LayoutDirection.Rtl) size.width - width else 0f
            drawRect(accent, Offset(left, 0f), Size(width, size.height), alpha = LOAD_WASH * shown.value)
        },
    )
}

/** How strong the wash is: enough to see it move, with the site's name still plain to read through it. */
private const val LOAD_WASH = 0.14f

/** How long the full wash takes to go. */
private const val LOAD_FADE_MS = 200

/** Where the wash starts, so a load shows at once. */
private const val LOAD_START = 0.08f

/** How far the wash creeps on its own while the page says nothing new. */
private const val LOAD_CREEP_LIMIT = 0.92f

/** How long a stopped load waits before finishing the wash, for the load that often follows at once (a redirect). */
private const val LOAD_SETTLE_MS = 160L
