package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.pageTitle
import bay.design.*

/** The overview reads cached pictures and store records. Only a chosen page needs an engine. */
@Composable
internal fun SpaceOverview(browser: BrowserModel, strings: Strings) {
    val visible = browser.panel == Panel.SPACE_OVERVIEW
    var moving by remember(visible) { mutableStateOf<BrowserTab?>(null) }
    var destination by remember(visible) { mutableStateOf<BrowserSpace?>(null) }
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
            app.spaces.forEach { space ->
                key(space.id) {
                    OverviewSection(browser, strings, space, position?.row(space.id) ?: Modifier) { moving = it }
                }
            }
        }
    }
}

@Composable
private fun OverviewSection(browser: BrowserModel, strings: Strings, space: BrowserSpace, modifier: Modifier, move: (BrowserTab) -> Unit) {
    val app = browser.app
    val name = spaceName(space, strings)
    val pins = remember(app.revision, space.id) { app.store.pinnedSites(space.id) }
    val tabs = remember(app.revision, space.id) {
        val bound = app.store.pinTabs(space.id).values.toSet()
        app.allTabs.filter { it.spaceId == space.id && !it.private && it.id !in bound }.sortedByDescending { it.lastVisit }
    }
    val tint = spaceColor(space.color)
    val active = space.id == app.activeSpaceId
    val shape = RoundedCornerShape(Radius.card)
    Column(modifier.fillMaxWidth().padding(bottom = Space.md).background(tint.copy(alpha = 0.1f), shape)
        .border(1.dp, tint.copy(alpha = if (active) 0.7f else 0.2f), shape).padding(Space.md),
        verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        Row(Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag("overview-space-${space.id}").pressFeedback {
            browser.panel = null
            browser.switchSpace(space.id, announce = false)
        }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.md)) {
            SpaceGlyph(space, name, 28.dp)
            BayText(name, Modifier.weight(1f), TextVariant.HEADLINE, FontWeight.SemiBold, maxLines = 1)
            BayText(if (tabs.size == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to tabs.size.toString())),
                variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            if (active) BayIconView(BayIcon.CHECK, size = IconSize.small, color = Theme.colors.accent)
        }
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
