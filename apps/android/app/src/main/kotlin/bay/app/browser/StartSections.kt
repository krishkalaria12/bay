package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.PinnedSite
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.PillButton
import bay.design.Radius
import bay.design.Row as RowToken
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.baySurface
import bay.design.overWallpaper
import bay.design.pressFeedback

private val TILE = 64.dp
private val TILE_ICON = 32.dp
private val ROW_ICON = 28.dp

/** The least a tile's column takes: four stand side by side on the narrowest phone, three once names need the width. */
private val COLUMN = 72.dp
private val ROOMY_COLUMN = 104.dp
private const val ROOMY_TEXT = 1.5f

/** The space's Essentials, and a tile that adds one. */
@Composable
internal fun StartEssentials(browser: BrowserModel, strings: Strings, sites: List<PinnedSite>) {
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val least = if (LocalDensity.current.fontScale >= ROOMY_TEXT) ROOMY_COLUMN else COLUMN
        val columns = (maxWidth / least).toInt().coerceAtLeast(1)
        Column(verticalArrangement = Arrangement.spacedBy(Space.lg)) {
            // The tile that adds one comes last.
            (sites + null).chunked(columns).forEachIndexed { line, tiles ->
                Row {
                    tiles.forEachIndexed { column, site ->
                        if (site != null) Essential(browser, strings, site, line * columns + column) else AddTile(browser, strings)
                    }
                    repeat(columns - tiles.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@Composable
private fun RowScope.Essential(browser: BrowserModel, strings: Strings, site: PinnedSite, index: Int) {
    val app = browser.app
    var menu by remember(site.id) { mutableStateOf(false) }
    val badge = app.pinBadges[site.id]
    val name = (badge?.title ?: site.title).ifEmpty { siteName(site.url) }
    Column(
        Modifier.weight(1f).testTag("start-pin-$index")
            .semantics {
                contentDescription = strings.t("start.openSite", mapOf("name" to badge.spoken(name, strings)))
                customActions = listOfNotNull(
                    if (browser.awayFromHome(site)) CustomAccessibilityAction(strings.t("tabGroup.home")) { browser.returnPinHome(site); true } else null,
                    CustomAccessibilityAction(strings.t("pin.unpin")) { browser.unpin(site) },
                )
            }
            .combinedClickable(remember { MutableInteractionSource() }, null, onLongClick = { menu = true }) { browser.openPin(site) },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        Box(Modifier.size(TILE).baySurface(Radius.tile), contentAlignment = Alignment.Center) {
            SiteIcon(app, site.url, TILE_ICON, bare = true)
            PinUnread(badge, Modifier.align(Alignment.TopEnd).padding(3.dp))
            if (menu) HoldMenu(onDismiss = { menu = false }) {
                PinHomeChoice(browser, site, strings) { menu = false }
                MenuChoice(strings.t("pin.unpin"), destructive = true) { menu = false; browser.unpin(site) }
            }
        }
        TileName(name)
    }
}

@Composable
private fun RowScope.AddTile(browser: BrowserModel, strings: Strings) {
    val edge = Theme.colors.overWallpaper
    Column(
        Modifier.weight(1f).testTag("start-add")
            .clearAndSetSemantics { contentDescription = strings.t("start.addTitle"); role = Role.Button }
            .pressFeedback { browser.panel = Panel.START_ADD },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        Box(
            Modifier.size(TILE).drawBehind {
                val dash = PathEffect.dashPathEffect(floatArrayOf(5.dp.toPx(), 4.dp.toPx()))
                drawRoundRect(edge, cornerRadius = CornerRadius(Radius.tile.toPx()), style = Stroke(1.5.dp.toPx(), pathEffect = dash))
            },
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.ADD, size = IconSize.control, color = Theme.colors.foreground) }
        TileName(strings.t("start.add"))
    }
}

@Composable
private fun TileName(name: String) {
    BayText(name, Modifier.padding(horizontal = Space.xxs), variant = TextVariant.CAPTION, maxLines = titleLines(), textAlign = TextAlign.Center)
}

/** A named card of rows, with [trailing] beside its name. With [open], the name goes to the whole list. */
@Composable
internal fun StartList(title: String, testID: String? = null, open: (() -> Unit)? = null, trailing: (@Composable () -> Unit)? = null, rows: @Composable ColumnScope.() -> Unit) {
    val color = Theme.colors.overWallpaper
    Column(verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        Row(Modifier.fillMaxWidth().padding(horizontal = Space.xs), horizontalArrangement = Arrangement.spacedBy(Space.sm), verticalAlignment = Alignment.CenterVertically) {
            val name: @Composable (Modifier) -> Unit = { BayText(title, it, variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, color = color, maxLines = 2) }
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                if (open == null) {
                    name(Modifier.semantics { heading() })
                } else {
                    Row(
                        Modifier.testTag(testID.orEmpty()).clearAndSetSemantics { contentDescription = title; role = Role.Button; heading() }
                            .pressFeedback(onClick = open).heightIn(min = BarSize.target),
                        horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically,
                    ) {
                        name(Modifier.weight(1f, fill = false))
                        BayIconView(BayIcon.CHEVRON, size = IconSize.inline, color = color)
                    }
                }
            }
            trailing?.invoke()
        }
        Column(Modifier.fillMaxWidth().baySurface(Radius.card).padding(vertical = Space.xs), content = rows)
    }
}

/** A page to open: its site's icon, its title and its site. A folder of bookmarks has no address. */
@Composable
internal fun StartRow(app: AppModel, strings: Strings, url: String?, title: String, divided: Boolean, testID: String, onOpen: () -> Unit) {
    if (divided) Box(Modifier.fillMaxWidth().padding(start = Space.lg + ROW_ICON + Space.md).height(1.dp).background(Theme.colors.foreground.copy(alpha = 0.1f)))
    Row(
        Modifier.fillMaxWidth().testTag(testID)
            .semantics { contentDescription = strings.t("start.openSite", mapOf("name" to title)) }
            .pressFeedback(onClick = onOpen).heightIn(min = RowToken.height).padding(horizontal = Space.lg, vertical = Space.sm),
        horizontalArrangement = Arrangement.spacedBy(Space.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (url != null) SiteIcon(app, url, ROW_ICON)
        else Box(Modifier.size(ROW_ICON), contentAlignment = Alignment.Center) { BayIconView(BayIcon.FOLDER, size = IconSize.row) }
        Column(Modifier.weight(1f)) {
            BayText(title, variant = TextVariant.CALLOUT, weight = FontWeight.Medium, maxLines = titleLines())
            if (url != null) BayText(siteName(url), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 1)
        }
    }
}

@Composable
internal fun CustomizeButton(browser: BrowserModel, strings: Strings) {
    PillButton(strings.t("start.customize"), Modifier.testTag("start-customize"), compact = true) { browser.panel = Panel.START_CUSTOMIZE }
}

/** Opens a page from another device where it was read to there. */
internal fun BrowserModel.openDevicePage(url: String, device: String) {
    val match = app.syncedTabMatches(url).firstOrNull { it.url == url }
    val source = match?.sources?.firstOrNull { it.deviceId == device }
    if (source == null) open(OpenTarget.Url(url), privately = false) else openSyncedTab(match, source, resume = true)
}
