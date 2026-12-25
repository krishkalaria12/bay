package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.PinnedSite
import bay.design.Radius
import bay.design.Theme

private const val ESSENTIAL_COLUMNS = 3

/** The widest an Essential's tile gets before a row takes another. */
private val TILE_MAX = 130.dp

/** The space's Essentials: their icons on tiles, three to a row on a phone and more where there's room. */
@Composable
internal fun Essentials(browser: BrowserModel, strings: Strings, essentials: List<PinnedSite>, drop: TabDrop, room: Dp) {
    val columns = (room / TILE_MAX).toInt().coerceAtLeast(ESSENTIAL_COLUMNS)
    // Half a point narrower than an exact fit, so rounding never wraps the last tile onto a row of its own.
    val width = (room - TAB_GAP * (columns - 1)) / columns - 0.5.dp
    FlowRow(horizontalArrangement = Arrangement.spacedBy(TAB_GAP), verticalArrangement = Arrangement.spacedBy(TAB_GAP), maxItemsInEachRow = columns) {
        essentials.forEachIndexed { index, pin -> key(pin.id) { EssentialTile(browser, strings, pin, index, width, drop) } }
    }
}

@Composable
private fun EssentialTile(browser: BrowserModel, strings: Strings, pin: PinnedSite, index: Int, width: Dp, drop: TabDrop) {
    val app = browser.app
    val active = app.pinTabs[pin.id] == app.activeTabId
    val badge = app.pinBadges[pin.id]
    val name = (badge?.title ?: pin.title).ifEmpty { displayUrl(pin.url) }
    var menu by remember(pin.id) { mutableStateOf(false) }
    Box(
        Modifier.size(width, 64.dp)
            .testTag("tab-essential-$index")
            .clearAndSetSemantics {
                contentDescription = badge.spoken(name, strings)
                role = Role.Button
                onClick { browser.openPin(pin); true }
                selected = active
                customActions = listOfNotNull(
                    CustomAccessibilityAction(strings.t("tabGroup.menu")) { menu = true; true },
                    if (browser.awayFromHome(pin)) CustomAccessibilityAction(strings.t("tabGroup.home")) { browser.returnPinHome(pin); true } else null,
                    CustomAccessibilityAction(badge.toggleLabel(strings)) { browser.toggleBadge(pin); true },
                    CustomAccessibilityAction(strings.t("pin.unpin")) { browser.unpin(pin); true },
                )
            }
            .carry(drop, Landing.Pin(pin.id, true), tap = { browser.openPin(pin) }, hold = { menu = true })
            .background(Theme.colors.fill, RoundedCornerShape(Radius.tile))
            .border(2.dp, if (active) Theme.colors.accent else Color.Transparent, RoundedCornerShape(Radius.tile)),
        contentAlignment = Alignment.Center,
    ) {
        SiteIcon(app, pin.url, 30.dp)
        PinUnread(badge, Modifier.align(Alignment.TopEnd).padding(5.dp))
        if (menu) {
            HoldMenu(onDismiss = { menu = false }) {
                PinHomeChoice(browser, pin, strings) { menu = false }
                PinPositionChoices(browser, pin, strings) { menu = false }
                MenuChoice(badge.toggleLabel(strings)) { menu = false; browser.toggleBadge(pin) }
                MenuChoice(strings.t("pin.unpin"), destructive = true) { menu = false; browser.unpin(pin) }
            }
        }
    }
}
