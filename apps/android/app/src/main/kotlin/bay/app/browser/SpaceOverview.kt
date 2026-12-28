package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import bay.app.Strings
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.SpaceSummary
import bay.core.pageTitle
import bay.design.*
import kotlin.math.roundToInt

/** The overview reads cached pictures and store records. Only a chosen page needs an engine. */
@Composable
internal fun SpaceOverview(browser: BrowserModel, strings: Strings) {
    val visible = browser.panel == Panel.SPACE_OVERVIEW
    var moving by remember(visible) { mutableStateOf<BrowserTab?>(null) }
    var destination by remember(visible) { mutableStateOf<BrowserSpace?>(null) }
    // Kept here, since the list goes away while a tab is moved: Cancel comes back to the same spaces open. Cleared on
    // the way in, not out, so the rows don't close while the sheet leaves.
    val open = remember { mutableStateOf(emptySet<String>()) }
    LaunchedEffect(visible) { if (visible) open.value = emptySet() }
    val tab = moving
    val target = destination
    val back = { if (destination != null) destination = null else moving = null }
    val title = strings.t(if (tab == null) "spaces.overview" else "tabGroup.move")
    val app = browser.app
    val position = if (visible && tab == null) rememberPanelScroll(browser, "overview") else null
    PanelSheet(visible, title, "space-overview", strings.sheetWords(title), { browser.panel = null },
        onBack = if (tab == null) null else back, level = if (tab == null) 0 else if (target == null) 1 else 2, scrollModifier = position?.modifier) {
        if (tab != null) {
            BayText(pageTitle(tab.title, tab.url), Modifier.padding(bottom = Space.md), variant = TextVariant.HEADLINE, maxLines = 2)
            if (target == null) {
                RowGroup {
                    app.spaces.filter { it.id != tab.spaceId }.forEach { space ->
                        ActionRow(strings.t("tabs.moveToSpace", mapOf("name" to spaceName(space, strings))),
                            "overview-target-${space.id}", chevron = true) { destination = space }
                    }
                }
            } else {
                BayText(strings.t("spaces.moveWarning", mapOf("name" to spaceName(target, strings))), Modifier.padding(bottom = Space.lg))
                RowGroup {
                    ActionRow(strings.t("tabGroup.move"), "overview-confirm") {
                        browser.moveFromOverview(tab, target)
                        moving = null
                        destination = null
                    }
                    RowDivider()
                    ActionRow(strings.t("tabs.cancel"), "overview-cancel") { back() }
                }
            }
        } else {
            SpaceList(browser, strings, open, { position?.row(it) ?: Modifier }) { moving = it }
            browser.toast?.takeIf { it.editor == Panel.SPACE_OVERVIEW }?.let { Toast(it, browser::dismissToast) }
        }
    }
}

/**
 * Every space with how many pages it has open. Tap one to go there, open it to see its pages, or hold and drag it to
 * another place: the rows close for that, so a space is only one row away from the next.
 */
@Composable
private fun SpaceList(
    browser: BrowserModel, strings: Strings, opened: MutableState<Set<String>>, row: @Composable (String) -> Modifier, move: (BrowserTab) -> Unit,
) {
    val app = browser.app
    val view = LocalView.current
    val summaries = remember(app.revision) { app.store.spaceSummaries() }
    var order by remember(app.spaces) { mutableStateOf(app.spaces.map { it.id }) }
    var open by opened
    var dragged by remember { mutableStateOf<String?>(null) }
    var offset by remember { mutableFloatStateOf(0f) }
    val step = with(LocalDensity.current) { (SPACE_ROW + Space.sm).toPx() }

    fun drop() {
        val id = dragged ?: return
        dragged = null
        offset = 0f
        browser.reorderSpace(id, order.indexOf(id))
    }

    Column(verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        order.forEach { id ->
            val summary = summaries.firstOrNull { it.space.id == id } ?: return@forEach
            key(id) {
                val carried = dragged == id
                OverviewSpace(
                    browser, strings, summary, open = dragged == null && id in open, onOpen = { open = if (id in open) open - id else open + id }, move,
                    row(id).zIndex(if (carried) 1f else 0f).graphicsLayer { translationY = if (carried) offset else 0f }
                        .then(if (carried) Modifier.shadow(8.dp, RoundedCornerShape(Radius.card)) else Modifier),
                    Modifier.pointerInput(id, step, app.spaces) {
                        detectDragGesturesAfterLongPress(
                            onDragStart = {
                                dragged = id
                                offset = 0f
                                Haptics.hold(view)
                            },
                            onDrag = { change, amount ->
                                change.consume()
                                offset += amount.y
                                val from = order.indexOf(id)
                                val by = (offset / step).roundToInt().coerceIn(-from, order.lastIndex - from)
                                if (by == 0) return@detectDragGesturesAfterLongPress
                                order = order.toMutableList().apply { add(from + by, removeAt(from)) }
                                offset -= by * step
                                Haptics.select(view)
                            },
                            onDragEnd = ::drop,
                            onDragCancel = {
                                dragged = null
                                offset = 0f
                                order = app.spaces.map { it.id }
                            },
                        )
                    },
                )
            }
        }
        RowGroup { ActionRow(strings.t("tabsMenu.newSpace"), "overview-new-space", icon = BayIcon.ADD, onClick = browser::newSpace) }
        if (app.spaces.size > 1) BayText(strings.t("spaces.reorder"), Modifier.padding(horizontal = Space.xs), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
    }
}

private val SPACE_ROW = 56.dp

@Composable
private fun OverviewSpace(
    browser: BrowserModel, strings: Strings, summary: SpaceSummary, open: Boolean, onOpen: () -> Unit, move: (BrowserTab) -> Unit,
    modifier: Modifier, drag: Modifier,
) {
    val app = browser.app
    val space = summary.space
    val name = spaceName(space, strings)
    val active = space.id == app.activeSpaceId && !browser.inPrivate
    val index = app.spaces.indexOfFirst { it.id == space.id }
    val count = summary.tabs.toInt()
    val tint = spaceColor(space.color)
    val shape = RoundedCornerShape(Radius.card)
    Column(modifier.fillMaxWidth().background(Theme.colors.background, shape).background(tint.copy(alpha = 0.1f), shape)
        .border(1.dp, tint.copy(alpha = if (active) 0.7f else 0.2f), shape)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(
                Modifier.weight(1f).height(SPACE_ROW).testTag("overview-space-${space.id}").pressFeedback {
                    browser.panel = null
                    browser.switchSpace(space.id, announce = false)
                }.then(drag).semantics(mergeDescendants = true) {
                    selected = active
                    // The order without a drag, for a screen reader.
                    customActions = listOfNotNull(
                        if (index > 0) CustomAccessibilityAction(strings.t("tabs.folderUp")) { browser.reorderSpace(space.id, index - 1); true } else null,
                        if (index < app.spaces.lastIndex) CustomAccessibilityAction(strings.t("tabs.folderDown")) { browser.reorderSpace(space.id, index + 1); true } else null,
                    )
                }.padding(start = Space.md),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.md),
            ) {
                SpaceGlyph(space, name, 28.dp)
                BayText(name, Modifier.weight(1f), TextVariant.HEADLINE, FontWeight.SemiBold, maxLines = 1)
                BayText(
                    if (count == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to "$count")),
                    variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED,
                )
                if (active) BayIconView(BayIcon.CHECK, size = IconSize.small, color = Theme.colors.accent)
            }
            SheetIconButton(if (open) BayIcon.UP else BayIcon.DOWN, name, Modifier.testTag("overview-open-${space.id}").semantics {
                if (open) collapse { onOpen(); true } else expand { onOpen(); true }
            }, onClick = onOpen)
        }
        if (open) SpacePages(browser, strings, space, move)
    }
}

/** A space's pins and its open pages, the last used first. */
@Composable
private fun SpacePages(browser: BrowserModel, strings: Strings, space: BrowserSpace, move: (BrowserTab) -> Unit) {
    val app = browser.app
    val pins = remember(app.revision, space.id) { app.store.pinnedSites(space.id) }
    val tabs = remember(app.revision, space.id) {
        val bound = app.store.pinTabs(space.id).values.toSet()
        app.store.spaceTabs(space.id).filter { it.id !in bound }.sortedByDescending { it.lastVisit }
    }
    Column(Modifier.padding(horizontal = Space.md).padding(bottom = Space.md), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        if (pins.isNotEmpty()) LazyRow(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
            items(pins, key = { it.id }) { pin ->
                Box(Modifier.size(44.dp).background(Theme.colors.fill, RoundedCornerShape(Radius.control))
                    .testTag("overview-pin-${pin.id}").semantics { contentDescription = pageTitle(pin.title, pin.url) }
                    .pressFeedback {
                        browser.panel = null
                        browser.switchSpace(space.id, announce = false)
                        browser.openPin(pin)
                    }, contentAlignment = Alignment.Center) { SiteIcon(app, pin.url, 24.dp) }
            }
        }
        if (tabs.isNotEmpty()) LazyRow(horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
            items(tabs, key = { it.id }) { tab ->
                val label = if (tab.url.isEmpty()) strings.t("tabs.newTab") else pageTitle(tab.title, tab.url)
                Column(Modifier.width(140.dp).clip(RoundedCornerShape(Radius.control)).background(Theme.colors.background)) {
                    Box(Modifier.fillMaxWidth().height(82.dp).background(Theme.colors.fill)
                        .testTag("overview-tab-${tab.id}").semantics { contentDescription = label }
                        .pressFeedback { browser.panel = null; browser.activate(tab.id) }, contentAlignment = Alignment.Center) {
                        val bitmap = rememberFileImage(tab.snapshot, with(LocalDensity.current) { 140.dp.roundToPx() })
                        when {
                            bitmap != null -> Image(bitmap, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                            tab.url.isNotEmpty() -> SiteIcon(app, tab.url, 28.dp)
                            else -> BayIconView(BayIcon.ADD, size = IconSize.control, color = Theme.colors.muted)
                        }
                    }
                    Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).padding(horizontal = Space.xs), verticalAlignment = Alignment.CenterVertically) {
                        BayText(label, Modifier.weight(1f), TextVariant.CAPTION, maxLines = 1)
                        if (app.spaces.size > 1 && tab.url.isNotEmpty()) {
                            SheetIconButton(BayIcon.MORE, strings.t("spaces.moveTab", mapOf("name" to label)),
                                Modifier.testTag("overview-move-${tab.id}")) { move(tab) }
                        }
                    }
                }
            }
        }
    }
}
