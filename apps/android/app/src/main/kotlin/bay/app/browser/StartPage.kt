package bay.app.browser

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.core.PinKind
import bay.core.StartPageParts
import bay.core.SyncStatus
import bay.core.devicePages
import bay.design.PillButton
import bay.design.TextTone
import bay.core.pageTitle
import bay.design.BarSize
import bay.design.BayText
import bay.design.Motion
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.clearOfSides
import bay.design.overWallpaper
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Locale
import kotlin.math.max
import kotlinx.coroutines.delay

private const val RECENT = 3u
private const val BOOKMARKS = 5
private const val DEVICE_PAGES = 3u

/** The parts of the start page, in the order they stand. Customize switches each on or off. */
internal enum class StartPart(val id: String) {
    ESSENTIALS("essentials"),
    RECENT("recent"),
    BOOKMARKS("bookmarks"),
    DEVICES("devices");

    fun shown(parts: StartPageParts): Boolean = when (this) {
        ESSENTIALS -> parts.essentials
        RECENT -> parts.recent
        BOOKMARKS -> parts.bookmarks
        DEVICES -> parts.devices
    }

    fun switched(parts: StartPageParts): StartPageParts = when (this) {
        ESSENTIALS -> parts.copy(essentials = !parts.essentials)
        RECENT -> parts.copy(recent = !parts.recent)
        BOOKMARKS -> parts.copy(bookmarks = !parts.bookmarks)
        DEVICES -> parts.copy(devices = !parts.devices)
    }
}

/**
 * The page a tab without a site shows, over the wallpaper: a greeting, the space's Essentials, the pages visited last,
 * its bookmarks and the pages open on the computer. It stands on the bar, where the thumb reaches it, and scrolls when
 * there's more than fits. The greeting shows only where everything else has its room.
 */
@Composable
internal fun StartPage(browser: BrowserModel, strings: Strings) {
    val scroll = rememberScrollState()
    val customizing = browser.panel == Panel.START_CUSTOMIZE
    BoxWithConstraints(Modifier.fillMaxSize().testTag("start-page")) {
        val height = maxHeight
        val nav = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
        val status = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
        // While Customize is open the page stands on its sheet, so what a switch changes is in sight.
        val foot by animateDpAsState(
            if (customizing) height * CUSTOMIZE_SHARE + Space.md else nav + BarSize.bottom + BarSize.height + Space.lg,
            Motion.settle.spec(), label = "start-foot",
        )
        val places = remember { PartPlaces() }
        val shown = browser.app.preferences.startPage
        ShowSwitchedOn(shown, places, scroll, height, foot)
        Box(Modifier.fillMaxSize().verticalScroll(scroll).clearOfSides(), contentAlignment = Alignment.TopCenter) {
            val inside = Modifier.widthIn(max = BarSize.maxWidth).fillMaxWidth().padding(top = status + Space.lg, bottom = foot).padding(horizontal = Space.gutter)
            GreetingOver(height, inside, greeting = { Greeting(strings) }) {
                Parts(browser, strings, shown, places, scroll)
            }
        }
    }
}

/** Where each part ends on the scrolled page, to bring one just switched on into view. */
private class PartPlaces {
    val ends = HashMap<StartPart, Float>()

    fun at(part: StartPart, scroll: ScrollState) = Modifier.onGloballyPositioned { ends[part] = it.positionInRoot().y + it.size.height + scroll.value }
}

/** Scrolls down to a part that was just switched on when it's under the sheet. */
@Composable
private fun ShowSwitchedOn(shown: StartPageParts, places: PartPlaces, scroll: ScrollState, height: Dp, foot: Dp) {
    val density = LocalDensity.current
    var before by remember { mutableStateOf(shown) }
    LaunchedEffect(shown) {
        val part = StartPart.entries.firstOrNull { it.shown(shown) && !it.shown(before) }
        before = shown
        if (part == null) return@LaunchedEffect
        // It grows in; its end moves until it has.
        delay(SETTLED_MS)
        val end = places.ends[part] ?: return@LaunchedEffect
        val visible = with(density) { (height - foot).toPx() }
        if (end - scroll.value > visible) scroll.animateScrollTo((end - visible).toInt(), Motion.settle.spec())
    }
}

private const val SETTLED_MS = 350L

/**
 * [content] at the page's foot with [greeting] over it, left out where there's no room for both without scrolling. The
 * page is at least [height] tall, its paddings ([modifier]) included.
 */
@Composable
private fun GreetingOver(height: Dp, modifier: Modifier, greeting: @Composable () -> Unit, content: @Composable () -> Unit) {
    var fits by remember { mutableStateOf(true) }
    val opacity by animateFloatAsState(if (fits) 1f else 0f, Motion.tint(), label = "greeting")
    // The paddings are inside the page's height, so what's left of it is measured under them.
    Layout({ Box { greeting() }; Box { content() } }, Modifier.heightIn(min = height).then(modifier)) { (top, lists), constraints ->
        val loose = constraints.copy(minHeight = 0)
        val rows = lists.measure(loose)
        val head = top.measure(loose)
        val gap = Space.section.roundToPx()
        val room = constraints.minHeight
        fits = head.height + gap + rows.height <= room
        val tall = max(room, rows.height)
        layout(constraints.maxWidth, tall) {
            val start = tall - rows.height
            if (opacity > 0f && start - gap - head.height >= 0) head.placeWithLayer(0, start - gap - head.height) { alpha = opacity }
            rows.place(0, start)
        }
    }
}

@Composable
private fun Parts(browser: BrowserModel, strings: Strings, shown: StartPageParts, places: PartPlaces, scroll: ScrollState) {
    val app = browser.app
    val essentials = app.pins.filter { it.kind == PinKind.ESSENTIAL }
    val recent = remember(app.revisions.history, app.revisions.pins, app.activeSpaceId, shown.essentials) { app.store.recentPages(app.activeSpaceId, RECENT, besideEssentials = shown.essentials) }
    val bookmarks = remember(app.revisions.bookmarks, app.activeSpaceId) { app.store.bookmarkTreeRows(app.activeSpaceId, emptyList()).take(BOOKMARKS) }
    val space = app.activeSpaceId
    val showDevices = shown.devices && !app.leavingSync && app.syncView.status != SyncStatus.OFF && app.syncView.types.tabs
    val devices = remember(space, app.syncView, showDevices) {
        if (showDevices) devicePages(app.spaceSyncView, AppModel.now(), DEVICE_PAGES) else emptyList()
    }
    var allDevices by remember(space) { mutableStateOf(false) }
    val filled = { part: StartPart ->
        part.shown(shown) && when (part) {
            StartPart.ESSENTIALS -> true
            StartPart.RECENT -> recent.isNotEmpty()
            StartPart.BOOKMARKS -> bookmarks.isNotEmpty()
            StartPart.DEVICES -> showDevices
        }
    }
    // Customize stands beside the first list's name, or alone when there's no list.
    val first = StartPart.entries.firstOrNull { it != StartPart.ESSENTIALS && filled(it) }
    val customize: @Composable () -> Unit = { CustomizeButton(browser, strings) }
    Column(Modifier.fillMaxWidth()) {
        StartPart.entries.forEach { part ->
            val into = expandVertically(Motion.settle.spec(), Alignment.Top) + fadeIn(Motion.tint())
            val out = shrinkVertically(Motion.settle.spec(), Alignment.Top) + fadeOut(Motion.tint())
            AnimatedVisibility(filled(part), places.at(part, scroll), enter = into, exit = out) {
                Box(Modifier.padding(top = if (part == StartPart.ESSENTIALS) 0.dp else Space.section)) {
                    val trailing = if (part == first) customize else null
                    when (part) {
                        StartPart.ESSENTIALS -> StartEssentials(browser, strings, essentials)
                        StartPart.RECENT -> StartList(strings.t("start.recent"), trailing = trailing) {
                            recent.forEachIndexed { index, entry ->
                                StartRow(app, strings, entry.url, pageTitle(entry.title, entry.url), index > 0, "start-recent-$index") {
                                    browser.open(OpenTarget.Url(entry.url), privately = false)
                                    app.telemetry.browserAction(BrowserAction.START_RECENT, AppModel.now())
                                }
                            }
                        }
                        StartPart.BOOKMARKS -> StartList(strings.t("bookmarks.title"), "start-bookmarks-all", { browser.openLibrary() }, trailing) {
                            bookmarks.forEachIndexed { index, row ->
                                StartRow(app, strings, row.url.takeUnless { row.folder }, row.title.ifEmpty { displayUrl(row.url) }, index > 0, "start-bookmark-$index") {
                                    if (row.folder) browser.openLibrary(folder = row.id) else browser.open(OpenTarget.Url(row.url), privately = false)
                                }
                            }
                        }
                        StartPart.DEVICES -> if (showDevices) {
                            Column(Modifier.testTag("start-devices"), verticalArrangement = Arrangement.spacedBy(Space.md)) {
                                if (devices.isEmpty()) {
                                    StartList(strings.t("search.otherDevices"), trailing = trailing) {
                                        BayText(strings.t("handoff.empty"), Modifier.padding(Space.md), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
                                    }
                                }
                                devices.take(if (allDevices) devices.size else 1).forEachIndexed { deviceIndex, other ->
                                    val status = if (app.syncView.status == SyncStatus.OFFLINE) strings.t("sync.status.offline") else null
                                    val name = strings.t("sync.tabsOn", mapOf("device" to other.name))
                                    val title = listOfNotNull(status, name, snapshotAge(other.seenMs)).joinToString(" · ")
                                    val prefix = if (deviceIndex == 0) "start-device" else "start-device-$deviceIndex"
                                    StartList(title, trailing = if (deviceIndex == 0) trailing else null) {
                                        other.pages.forEachIndexed { index, page ->
                                            StartRow(app, strings, page.url, pageTitle(page.title, page.url), index > 0, "$prefix-$index") {
                                                browser.reviewHandoff(space, other.deviceId, page.url)
                                            }
                                        }
                                    }
                                }
                                if (devices.size > 1) {
                                    PillButton(strings.t(if (allDevices) "handoff.less" else "handoff.all"), Modifier.testTag("start-all-devices"), compact = true) {
                                        allDevices = !allDevices
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if (first == null) Box(Modifier.align(Alignment.End).padding(top = Space.section)) { customize() }
    }
}

/** "Good morning" and the date. */
@Composable
private fun Greeting(strings: Strings) {
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(60_000)
            now = System.currentTimeMillis()
        }
    }
    val hour = Calendar.getInstance().apply { timeInMillis = now }.get(Calendar.HOUR_OF_DAY)
    val key = when (hour) {
        in 5..11 -> "start.morning"
        in 12..16 -> "start.afternoon"
        else -> "start.evening"
    }
    val locale = Locale.forLanguageTag(strings.locale)
    val pattern = android.text.format.DateFormat.getBestDateTimePattern(locale, "EEEEdMMMM")
    val date = SimpleDateFormat(pattern, locale).format(now)
    Column(Modifier.semantics(mergeDescendants = true) { heading() }.testTag("start-greeting")) {
        BayText(strings.t(key), variant = TextVariant.DISPLAY)
        BayText(date, variant = TextVariant.SUBHEAD, weight = FontWeight.Medium, color = Theme.colors.overWallpaper)
    }
}
