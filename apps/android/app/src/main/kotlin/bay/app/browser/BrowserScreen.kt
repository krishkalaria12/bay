package bay.app.browser

import android.view.accessibility.AccessibilityManager
import androidx.activity.compose.LocalActivity
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imeAnimationTarget
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.ui.platform.LocalView
import android.view.View
import android.view.ViewTreeObserver
import bay.engine.BayEngineView
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Motion
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.reducedMotion
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.runtime.DisposableEffect
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings

/** How small the switcher starts as it comes up behind the shrinking page, and goes as the page grows back. */
private const val SWITCHER_FROM = 0.94f

/** How much sooner than the page reaches its card the wallpaper behind it is all there. */
private const val COVER_SPEED = 4f

/**
 * The bar in the room it always keeps in its column, so what stands over it doesn't move when it goes. It follows the
 * compositor under the finger, easing the last step of a fling and springing back on reversal.
 */
@Composable
private fun ReadingBarRow(browser: BrowserModel, strings: Strings, canHide: Boolean) {
    // Typing in the page's own field, the bar leaves the room to the keyboard.
    val progress = if (browser.pageTyping) 1f else if (canHide) browser.barProgress else 0f
    val reduced = reducedMotion()
    val fraction by animateFloatAsState(
        targetValue = progress,
        animationSpec = when (progress) {
            0f -> Motion.settle.spec()
            1f -> Motion.exit()
            // Chromium can coalesce several scroll frames into one offset update.
            else -> tween(60, easing = LinearOutSlowInEasing)
        },
        label = "readingBar",
    )
    Box(Modifier.fillMaxWidth().height(BarSize.height)) {
        // Remove the whole bar and its drag handler so gestures reach the site underneath.
        if (fraction < 1f) {
            BrowserBar(browser, strings, Modifier.fillMaxWidth().graphicsLayer {
                val hidden = fraction.coerceIn(0f, 1f)
                alpha = 1f - hidden
                scaleX = if (reduced) 1f else 1f - 0.06f * hidden
                scaleY = scaleX
            })
        }
    }
}

/**
 * Whether a field in the page has the keyboard: it's up, and the focus is the engine's own view rather than one of
 * Bay's fields. The keyboard on its way out no longer counts, so the bar comes back as it goes.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun pageHasKeyboard(browser: BrowserModel): Boolean {
    val view = LocalView.current
    val density = LocalDensity.current
    val up = WindowInsets.imeAnimationTarget.getBottom(density) > 0
    var inPage by remember { mutableStateOf(false) }
    DisposableEffect(view, up) {
        fun look(focus: View?) {
            inPage = up && generateSequence<Any>(focus) { (it as? View)?.parent }.any { it is BayEngineView }
        }
        val listener = ViewTreeObserver.OnGlobalFocusChangeListener { _, focus -> look(focus) }
        view.viewTreeObserver.addOnGlobalFocusChangeListener(listener)
        look(view.rootView.findFocus())
        onDispose { view.viewTreeObserver.removeOnGlobalFocusChangeListener(listener) }
    }
    return inPage && browser.overlay == Overlay.NONE && browser.hasPage
}

/** Bay's one screen: the page showing (or the start page), the floating bar, and what opens over them. */
@Composable
fun BrowserScreen(browser: BrowserModel, strings: Strings, onSettings: () -> Unit) =
    SideTheme(browser) { BrowserLayers(browser, strings, onSettings) }

@Composable
private fun BrowserLayers(browser: BrowserModel, strings: Strings, onSettings: () -> Unit) {
    val app = browser.app
    val accessibility = LocalContext.current.getSystemService(AccessibilityManager::class.java)
    var keepBar by remember(accessibility) { mutableStateOf(accessibility?.isTouchExplorationEnabled == true) }
    DisposableEffect(accessibility) {
        val listener = AccessibilityManager.TouchExplorationStateChangeListener { keepBar = it }
        accessibility?.addTouchExplorationStateChangeListener(listener)
        onDispose { accessibility?.removeTouchExplorationStateChangeListener(listener) }
    }
    LaunchedEffect(app.activeTabId) {
        browser.selection = null
        browser.lift.reset()
        browser.showBar()
    }
    LaunchedEffect(app.activeTabId, app.tabs.map { it.url }) { browser.refreshMounted() }
    LaunchedEffect(app.activeTabId, browser.overlay, browser.panel, browser.locked, browser.covered, browser.drawerOpen) {
        browser.resumePreview()
    }
    LaunchedEffect(app.preferences) { browser.preferencesChanged() }
    // A site with the mini player off pauses once its tab is left.
    LaunchedEffect(app.activeTabId, browser.overlay, browser.hasPage) { browser.pauseLeftMedia() }
    FullscreenWindow(browser.fullscreen)
    val typing = pageHasKeyboard(browser)
    LaunchedEffect(typing) { browser.pageTyping = typing }
    LaunchedEffect(app.activeSpaceId) { browser.folderPreview = null }
    // A page's question comes up once its tab is on screen with nothing over it.
    LaunchedEffect(browser.canAsk, app.activeTabId) { browser.presentRequest() }
    // While a sheet or Settings is open, the browser behind it steps out of TalkBack's way, as iOS does under its sheets.
    val behind = browser.sheetOpen || browser.covered
    // The picker's card stays above the sheet it opened (Inspect's details), so it's reachable there.
    val pickerOnTop = browser.picking != null && browser.panel == Panel.INSPECT
    // Over a page the status bar's strip is the colour at the page's top. The bar follows the theme, as its sheets do.
    val pageShows = browser.pageShows
    val topColor = browser.topColor
    val footColor = browser.bottomColor
    val systemDark = isSystemInDarkTheme()
    LaunchedEffect(systemDark) { browser.themeChanged() }
    LaunchedEffect(app.activeTabId, browser.overlay, browser.drawerOpen) { browser.forgetFolderOrigin() }
    // Composed before everything that can cover the browser, whose own handlers so come first.
    androidx.activity.compose.BackHandler(enabled = browser.backStep != null, onBack = browser::back)

    val wallpaperDark = app.wallpaperDark ?: systemDark
    Box(Modifier.fillMaxSize()) {
        // The bar's column: the player, toasts and the bar, or the picker's card in its place. While the picker has a
        // sheet open (Inspect's details), the card and its notices stay above the sheet, as they did before it opened.
        val bottom: @Composable BoxScope.() -> Unit = {
            // Fullscreen takes the entire column away. Reading hides only the browser controls.
            val onPage = browser.overlay == Overlay.NONE
            val away by animateFloatAsState(if (onPage && browser.fullscreen) 1f else 0f, tween(200), label = "bar")
            // Search takes the bar's place, and its card grows out of the bar's pill and back into it (SearchCard).
            val inSearch = browser.overlay == Overlay.SEARCH
            val shown by animateFloatAsState(if (inSearch) 0f else 1f, if (inSearch) Motion.exit() else Motion.tint(), label = "bar-search")
            Column(
                Modifier.align(Alignment.BottomCenter).fillMaxWidth()
                    .graphicsLayer { translationY = away * size.height; alpha = shown }
                    .then(if (inSearch) Modifier.clearAndSetSemantics {} else Modifier)
                    .navigationBarsPadding().padding(horizontal = BarSize.margin).padding(bottom = BarSize.bottom)
                    .wrapContentWidth().widthIn(max = BarSize.maxWidth),
            ) {
                browser.player?.let { (tab, media) ->
                    MiniPlayer(browser, strings, tab, media)
                    Spacer(Modifier.height(Space.sm))
                }
                val tip = browser.tip
                val picking = browser.picking
                val selecting = onPage && !browser.covered && browser.panel == null && browser.find == null && picking == null &&
                    !browser.fullscreen && !browser.tabChoicesLocked
                MessageSlot(browser, strings, barMessage(
                    // Under Settings the toast shows on Settings instead (SettingsScreen).
                    browser.toast?.takeIf { !browser.covered && (it.editor == null || it.editor != browser.panel) },
                    browser.selection?.takeIf { selecting && it.tabId == app.activeTabId },
                    browser.downloadToast?.id, tip,
                ))
                // The picker's card sits over the bar, which stays: Settings and the page menu are still in reach.
                if (picking != null && browser.hasPage) {
                    PickerCard(browser, strings, picking)
                    Spacer(Modifier.height(Space.md))
                }
                if (browser.find != null && browser.hasPage) {
                    FindBar(browser, strings)
                } else {
                    val canHide = onPage && browser.hasPage && !keepBar && !browser.peeking && !browser.holdMenu.open &&
                        tip == null && picking == null && browser.failure?.tabId != app.activeTabId && browser.lifecycle.renderer == null
                    ReadingBarRow(browser, strings, canHide)
                }
            }
        }
        Box(Modifier.fillMaxSize().then(if (behind) Modifier.clearAndSetSemantics {} else Modifier)) {
        SideBackground(browser)
        // The pages stay in place under the switcher, so a page isn't torn down and reloaded on the way back.
        if (browser.hasPage || browser.mounted.isNotEmpty()) {
            val shown = pageShows
            // The page runs under the floating bar to the screen's foot and is never resized as the bar comes and goes:
            // a resize mid-scroll lays the page out again and reallocates its surface, which shook the whole page. The
            // engine takes the bar as the page's bottom toolbar instead, lifting what a site pins to its bottom above it.
            val density = LocalDensity.current
            // Only the system navigation area stays reserved while reading. TalkBack keeps the full bar.
            val navigation = WindowInsets.navigationBars.getBottom(density)
            // Find owns a fixed viewport above its input and the IME, including the last line of a page.
            val finding = browser.find != null
            val barCover = when {
                finding -> 0
                // The keyboard has the bar's place, and the page all the room over it.
                browser.pageTyping -> navigation
                else -> navigation + with(density) { BAR_COVER.roundToPx() }
            }
            val minimum = if (keepBar || finding) barCover else navigation
            LaunchedEffect(barCover, minimum) { browser.barCoverChanged(barCover, minimum) }
            if (shown) {
                // A new surface has no sampled colour before its first frame. Avoid a white flash in dark mode.
                Box(Modifier.fillMaxSize().background(footColor ?: Theme.colors.background).clearAndSetSemantics {})
            }
            // Keep the page below the status bar, but let its pull indicator reach the camera cutout.
            val top = if (browser.fullscreen) 0 else WindowInsets.statusBars.getTop(density)
            val header = topColor ?: Theme.colors.background
            if (shown && top > 0) {
                Box(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).background(header).clearAndSetSemantics {})
            }
            // After a switch from a page, the new space's page comes in from the side its space sits on. Its starting place
            // is set in the frame the switch lands in: set a frame later, the new page first showed where the old one was
            // and then jumped aside.
            val spaceIndex = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
            val lastSpace = remember { intArrayOf(spaceIndex) }
            val pageWidth = with(LocalDensity.current) { androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp.dp.toPx() }
            browser.tabSwipe.width = pageWidth
            val slide = remember(spaceIndex) {
                val from = lastSpace[0]
                lastSpace[0] = spaceIndex
                val slides = from >= 0 && spaceIndex >= 0 && from != spaceIndex && browser.overlay == Overlay.NONE
                androidx.compose.animation.core.Animatable(if (slides) (if (spaceIndex > from) 1 else -1) * pageWidth * 0.5f else 0f)
            }
            LaunchedEffect(slide) {
                slide.animateTo(0f, Motion.settle.spec())
            }
            PairPages(
                browser, strings, shown && !behind && browser.overlay == Overlay.NONE && !browser.drawerOpen && browser.lifecycle.renderer == null && browser.failure?.tabId != app.activeTabId,
                Modifier.fillMaxSize()
                    .then(if (finding) Modifier.navigationBarsPadding().imePadding().padding(bottom = BarSize.height + BarSize.bottom * 2) else Modifier)
                    .graphicsLayer { translationX = slide.value }.givesWay(browser.tabSwipe),
                visible = shown && browser.preview == null, topInset = top, header = header,
            )
            browser.preview?.let { page ->
                androidx.compose.foundation.Image(
                    page.backdrop, null, Modifier.fillMaxSize().statusBarsPadding(),
                    contentScale = androidx.compose.ui.layout.ContentScale.FillBounds,
                )
            }
            if (shown && browser.preview == null) {
                // The tab's picture over its page until the page draws, moving with it as a space's page slides in.
                TabCoverLayer(browser, Modifier.graphicsLayer { translationX = slide.value }.givesWay(browser.tabSwipe))
            }
            // On a fullscreen site, a tap along the bottom edge brings the bar back for a moment.
            if (browser.fullscreen) {
                Box(
                    Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(28.dp).testTag("fullscreen-edge")
                        .pointerInput(Unit) { detectTapGestures { browser.peekBar() } },
                )
            }
        }
        // What search is over is out of a screen reader's way, as its card is all there is to use.
        val underSearch = if (browser.overlay == Overlay.SEARCH) Modifier.clearAndSetSemantics {} else Modifier
        val lift = browser.lift
        if (!browser.tabsUp || lift.moving) {
            if (!browser.hasPage) {
                // The start page only fades as the tab view comes over it.
                val fades = Modifier.graphicsLayer { alpha = if (lift.moving) 1f - lift.shown else 1f }
                SideTheme(browser, wallpaperDark) { Box(underSearch.givesWay(browser.tabSwipe).then(fades)) { StartScreen(browser, strings) } }
            } else if (browser.fullscreen || app.tabPairs.none { it.containsTab(app.activeTabId) }) {
                PageRecovery(browser, strings, Modifier.statusBarsPadding())
            }
        }
        if (browser.tabsUp || lift.moving) TabsLayer(browser, strings, wallpaperDark, underSearch, onSettings)
        if (browser.overlay == Overlay.NONE && browser.preview == null) TabSwipeLayer(browser, strings)
        // The start page a new tab would open on, under the search that came with it.
        if (browser.overlay == Overlay.SEARCH && browser.searching?.swipedIn == true) SideBackground(browser)
        val activity = LocalActivity.current
        if (browser.tabChoicesLocked && browser.overlay == Overlay.NONE) {
            PrivateLock(strings) { activity?.let(browser::unlock) }
        }
        browser.zoom?.let { zoom -> TabZoom(browser, zoom, browser::zoomFinished) }
        if (!pickerOnTop) bottom()
        HoldMenuLayer(app, browser.holdMenu, strings)
        // The card stays a moment after search is left, whichever way, to go back into the bar.
        LaunchedEffect(browser.overlay) {
            if (browser.overlay == Overlay.SEARCH) return@LaunchedEffect
            kotlinx.coroutines.delay(SearchSheet.LEAVING_MS)
            browser.searching = null
        }
        browser.searching?.let { SearchCard(browser, strings, it, onSettings) }
        androidx.compose.animation.AnimatedVisibility(
            browser.drawerOpen,
            enter = androidx.compose.animation.slideInHorizontally { it } + androidx.compose.animation.fadeIn(),
            exit = androidx.compose.animation.slideOutHorizontally { it } + androidx.compose.animation.fadeOut(),
        ) { BookmarksDrawer(browser, strings) { browser.folderPreview = it } }
        androidx.compose.animation.AnimatedVisibility(
            browser.topNote != null,
            Modifier.align(Alignment.TopCenter).statusBarsPadding().padding(top = Space.xs),
            enter = androidx.compose.animation.slideInVertically { -it } + androidx.compose.animation.fadeIn(),
            exit = androidx.compose.animation.slideOutVertically { -it } + androidx.compose.animation.fadeOut(),
        ) {
            browser.topNote?.let { TopPill(it, browser::dismissTopNote) }
        }
        }
        SpaceEditPanel(browser, strings, browser.activeSpace, browser.panel == Panel.SPACE_EDIT)
        SpaceNewPanel(browser, strings, browser.panel == Panel.SPACE_NEW)
        browser.translations[app.activeTabId]?.let { TranslationPanel(browser, strings, it) }
        PageMenu(browser, strings, browser.panel == Panel.PAGE, onSettings)
        SiteSettingsPanel(browser, strings, browser.panel == Panel.SITE_SETTINGS, onSettings)
        LinkMenu(browser, strings, browser.panel == Panel.LINK)
        PinPanel(browser, strings, browser.panel == Panel.PIN)
        TabToolsPanel(browser, strings)
        FolderPreviewSheet(browser, strings, browser.folderPreview) { browser.folderPreview = null }
        PageRequestPanel(browser, strings, browser.panel == Panel.REQUEST)
        ReaderPanel(browser, strings, browser.panel == Panel.READER)
        InspectPanel(browser, strings, browser.panel == Panel.INSPECT)
        if (pickerOnTop) bottom()
    }
}

/**
 * The tab view, and the page on its way into its card as it comes up behind; back to a page, the card grows into it as
 * the tab view falls away ([TabZoom]). With reduced motion the tab view only fades.
 */
@Composable
private fun TabsLayer(browser: BrowserModel, strings: Strings, dark: Boolean, modifier: Modifier, onSettings: () -> Unit) {
    val lift = browser.lift
    val reduced = reducedMotion()
    val leave by animateFloatAsState(if (browser.zoom != null) 1f else 0f, Motion.open.spec(), label = "switcher-leave")
    if (browser.hasPage) {
        // It covers the page before that has given up much of the screen, and a locked page from the start.
        val locked = browser.tabChoicesLocked
        Box(Modifier.graphicsLayer { alpha = if (lift.moving && !locked) (lift.shown * COVER_SPEED).coerceAtMost(1f) else 1f }) { SideBackground(browser) }
    }
    Box(
        modifier.fillMaxSize().graphicsLayer {
            val shown = (if (lift.moving) lift.shown else 1f) * (1 - leave)
            alpha = shown
            scaleX = if (reduced) 1f else SWITCHER_FROM + (1 - SWITCHER_FROM) * shown
            scaleY = scaleX
        },
    ) {
        SideTheme(browser, dark) { TabSwitcher(browser, strings, onSettings) { browser.folderPreview = it } }
    }
    if (!reduced) lift.tab?.let { TabMorph(browser, it, browser.cardPlaces[it.id], 1f - lift.shown) }
}

/** The start page: the whole screen opens search, with the pins and recent pages beside it. */
@Composable
private fun StartScreen(browser: BrowserModel, strings: Strings) {
    Box(
        Modifier.fillMaxSize()
            .testTag("start-screen")
            .semantics { contentDescription = strings.t("start.tapToSearch"); role = Role.Button }
            .clickable(remember { MutableInteractionSource() }, null) { browser.search(inNewTab = false) },
    )
    Column(
        Modifier.fillMaxSize().navigationBarsPadding().padding(bottom = BarSize.height + Space.xxl),
        verticalArrangement = Arrangement.spacedBy(Space.xl, Alignment.Bottom),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (browser.inPrivate) PrivateStart(strings)
        else StartPage(browser, strings, onOpen = { browser.open(OpenTarget.Url(it), privately = false) })
        Column(Modifier.clearAndSetSemantics {}, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
            BayText(strings.t("start.tapToSearch"), variant = TextVariant.SUBHEAD, weight = FontWeight.Medium, color = Theme.colors.overWallpaper)
            BayIconView(BayIcon.DOWN, size = IconSize.small, color = Theme.colors.overWallpaper)
        }
    }
}

/** Hides the status and navigation bars while a site set to Always fullscreen shows; a swipe from the edge brings them. */
@Composable
private fun FullscreenWindow(on: Boolean) {
    val view = androidx.compose.ui.platform.LocalView.current
    DisposableEffect(on) {
        val window = generateSequence(view.context) { (it as? android.content.ContextWrapper)?.baseContext }
            .filterIsInstance<android.app.Activity>().firstOrNull()?.window
        val controller = window?.let { androidx.core.view.WindowCompat.getInsetsController(it, view) }
        val bars = androidx.core.view.WindowInsetsCompat.Type.systemBars()
        if (on) {
            controller?.systemBarsBehavior = androidx.core.view.WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller?.hide(bars)
        }
        onDispose { if (on) controller?.show(bars) }
    }
}

/** A page colour read from the page ([r, g, b], 0–255), or null when it has none. */
internal fun pageColor(rgb: List<Double>?): Color? =
    rgb?.takeIf { it.size >= 3 }?.let { Color(it[0].toFloat() / 255, it[1].toFloat() / 255, it[2].toFloat() / 255) }

/** Render failures inside the active pane so the companion and pair controls remain accessible. */
@Composable
internal fun PageRecovery(browser: BrowserModel, strings: Strings, modifier: Modifier) {
    val failure = browser.failure
    val renderer = browser.lifecycle.renderer
    if (renderer != null && browser.preview == null) {
        RendererCover(browser, strings, renderer)
    } else if (failure != null) {
        val context = LocalContext.current
        PageError(failure, strings, browser::retry, modifier) { browser.openNetworkSettings(context, strings) }
    }
}
