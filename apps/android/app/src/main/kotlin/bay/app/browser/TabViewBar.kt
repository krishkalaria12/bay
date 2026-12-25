package bay.app.browser

import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.Haptics
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.baySurface
import bay.design.pressFeedback

@OptIn(ExperimentalFoundationApi::class)
/**
 * One of the bar's round buttons. `bare`, it stands on the bar's own capsule; else it has a surface of its own, as the
 * tab view's have. `hold` is what holding it does, and `actions` the same for a screen reader.
 */
@Composable
internal fun BarButton(
    id: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, bare: Boolean = false,
    hold: Modifier = Modifier, actions: () -> List<CustomAccessibilityAction> = { emptyList() }, content: @Composable () -> Unit,
) {
    val colors = Theme.colors
    val button = modifier
        .testTag(id)
        .pressFeedback(onClick = onClick).then(hold)
        // The label says what the button does; the icon or text inside it isn't read again.
        .clearAndSetSemantics { contentDescription = label; role = Role.Button; customActions = actions() }
        .size(if (bare) BarSize.button else BarSize.height)
    Box(
        if (bare) button else button.clip(CircleShape).background(colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape),
        contentAlignment = Alignment.Center,
    ) { content() }
}

/** The tab view's bar: the archive, the spaces and a new tab, or what to do with the picked cards. */
@Composable
internal fun TabViewBar(browser: BrowserModel, strings: Strings) {
    Row(horizontalArrangement = Arrangement.spacedBy(Space.md, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
        if (browser.organizer.selecting) {
            val organizer = browser.organizer
            val ids = organizer.selection
            BarButton("tab-select-cancel", strings.t("tabs.cancel"), organizer::cancel) { BayIconView(BayIcon.CLOSE, size = IconSize.control) }
            Row(
                Modifier.weight(1f).height(BarSize.height).testTag("tab-select-actions")
                    .background(Theme.colors.flatSurface, CircleShape)
                    .pressFeedback(enabled = ids.isNotEmpty()) { organizer.commands(ids) }
                    .clearAndSetSemantics {
                        role = Role.Button
                        contentDescription = strings.t("tabGroup.menu") + ", " + strings.t("tabGroup.selected", mapOf("count" to "${ids.size}"))
                        if (ids.isEmpty()) disabled()
                    },
                horizontalArrangement = Arrangement.spacedBy(Space.sm, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BayText(strings.t("tabGroup.selected", mapOf("count" to "${ids.size}")), variant = TextVariant.CALLOUT, maxLines = 1)
                BayIconView(BayIcon.MORE, size = IconSize.small, color = Theme.colors.muted)
            }
        } else {
            BarButton("bar-archive", strings.t("bar.archive"), { browser.openDrawer(archive = true) }) { BayIconView(BayIcon.ARCHIVE, size = IconSize.control) }
            SpacesCapsule(browser, strings, Modifier.weight(1f, fill = false))
            BarButton("bar-new-tab", strings.t("bar.newTab"), { browser.searchNewTab() }) { BayIconView(BayIcon.ADD, size = IconSize.control) }
        }
    }
}

/** The tab view's spaces between archive and new tab: each space's emoji or a dot in its colour, the one showing larger. */
@Composable
private fun SpacesCapsule(browser: BrowserModel, strings: Strings, modifier: Modifier) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    val colors = Theme.colors
    // Hold the spaces, then slide: the space under the finger shows, with a tick as each one comes and its name above.
    var scrubLabel by remember { mutableStateOf<String?>(null) }
    var scrubbed by remember { mutableStateOf(-1) }
    val scroll = rememberScrollState()
    val cell = with(LocalDensity.current) { SPACE_TARGET.roundToPx() }
    val rtl = androidx.compose.ui.platform.LocalLayoutDirection.current == androidx.compose.ui.unit.LayoutDirection.Rtl
    val activeIndex = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
    // Only the Space strip scrolls. Keep both add buttons reachable on narrow phones
    // and reveal a Space selected by moving a tab, Undo, or the overview.
    LaunchedEffect(activeIndex, scroll.viewportSize, cell, scrubbed) {
        if (activeIndex < 0 || scroll.viewportSize == 0 || scrubbed >= 0) return@LaunchedEffect
        val start = activeIndex * cell
        val end = start + cell
        if (start < scroll.value || end > scroll.value + scroll.viewportSize) {
            scroll.animateScrollTo((start - (scroll.viewportSize - cell) / 2).coerceIn(0, scroll.maxValue))
        }
    }
    Box(modifier) {
    scrubLabel?.let { label ->
        BayText(
            label,
            Modifier.align(Alignment.TopCenter).offset(y = (-44).dp).baySurface(RoundedCornerShape(Radius.control))
                .padding(horizontal = Space.md, vertical = Space.xs).testTag("bar-space-scrub-label"),
            variant = TextVariant.FOOTNOTE,
            weight = FontWeight.SemiBold,
            maxLines = 1,
        )
    }
    Row(
        Modifier.height(BarSize.height).clip(CircleShape).background(colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape)
            .padding(horizontal = Space.sm).testTag("bar-spaces"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f, fill = false).widthIn(max = SPACE_TARGET * 5).horizontalScroll(scroll).pointerInput(app.spaces.size, rtl) {
                fun reach(x: Float) {
                    val logicalX = if (rtl) size.width - x else x
                    val index = (logicalX / size.width * app.spaces.size).toInt().coerceIn(0, app.spaces.size - 1)
                    if (index == scrubbed) return
                    scrubbed = index
                    Haptics.select(view)
                    scrubLabel = spaceName(app.spaces[index], strings)
                    browser.selectSpace(app.spaces[index].id)
                }
                detectDragGesturesAfterLongPress(
                    onDragStart = { if (app.spaces.size > 1) reach(it.x) },
                    onDrag = { change, _ -> if (app.spaces.size > 1) reach(change.position.x) },
                    onDragEnd = { scrubbed = -1; scrubLabel = null },
                    onDragCancel = { scrubbed = -1; scrubLabel = null },
                )
            },
        ) {
            app.spaces.forEach { space ->
                val active = space.id == app.activeSpaceId
                // A tab card dragged over it lights it in its colour: let go, and the tab moves here.
                androidx.compose.runtime.DisposableEffect(space.id) {
                    onDispose { browser.spaceDropFrames.remove(space.id) }
                }
                val dropping = browser.cardDropSpace == space.id
                val grow by androidx.compose.animation.core.animateFloatAsState(if (dropping) 1.25f else 1f, label = "drop")
                Box(
                    Modifier.size(SPACE_TARGET).testTag("bar-space-${space.id}")
                        .onGloballyPositioned { browser.spaceDropFrames[space.id] = it.boundsInWindow() }
                        .graphicsLayer { scaleX = grow; scaleY = grow }
                        .background(if (dropping) spaceColor(space.color).copy(alpha = 0.35f) else Color.Transparent, CircleShape)
                        .pressFeedback { browser.selectSpace(space.id) }
                        .clearAndSetSemantics { contentDescription = strings.t("tabs.switchSpace", mapOf("name" to spaceName(space, strings))); role = Role.Button; selected = active },
                    contentAlignment = Alignment.Center,
                ) {
                    val icon = space.icon
                    if (icon != null) {
                        BayText(icon, Modifier.alpha(if (active) 1f else 0.55f), variant = if (active) TextVariant.TITLE else TextVariant.CALLOUT)
                    } else {
                        Box(Modifier.size(if (active) 16.dp else 9.dp).background(spaceColor(space.color), if (active) RoundedCornerShape(4.dp) else CircleShape))
                    }
                }
            }
        }
        Box(
            Modifier.size(SPACE_TARGET).testTag("bar-new-space")
                .pressFeedback { browser.newSpace() }
                .clearAndSetSemantics { contentDescription = strings.t("tabsMenu.newSpace"); role = Role.Button },
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.ADD, size = IconSize.small, color = colors.muted) }
    }
    }
}

/** Each space's button in the capsule, and the new-space button: Android's smallest touch target. */
private val SPACE_TARGET = 48.dp
