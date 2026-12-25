package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.ZoomRow
import bay.design.ZoomWords
import bay.design.pressFeedback
import bay.design.style

private val TILE_HEIGHT = 76.dp
private const val ZOOM_MIN = 80
private const val ZOOM_MAX = 200

/** The headings of the page showing, read again once it has loaded; null when it has none. */
@Composable
internal fun rememberPageOutline(browser: BrowserModel, visible: Boolean): BrowserModel.Outline? {
    if (!visible) return null
    var outline by remember(browser.activeTab?.id, browser.activeUrl, browser.readerTab, browser.activeNavigation.isLoading) {
        mutableStateOf<BrowserModel.Outline?>(null)
    }
    LaunchedEffect(browser.activeTab?.id, browser.activeUrl, browser.readerTab, browser.activeNavigation.isLoading) {
        outline = browser.pageOutline()
    }
    return outline
}

@Composable
internal fun HeadingRows(browser: BrowserModel, outline: BrowserModel.Outline) {
    outline.rows.forEachIndexed { index, row ->
        ActionRow(row.label, "outline-$index", inset = Space.lg + Space.md * row.depth) {
            browser.jumpToHeading(outline, index)
        }
    }
}

/** A rounded square with an icon over its label, four to a row: the page menu's and the tab sheet's. */
@Composable
fun RowScope.MenuTile(id: String, icon: BayIcon, label: String, description: String = label, active: Boolean = false, onClick: () -> Unit) {
    val colors = Theme.colors
    Column(
        Modifier.weight(1f).heightIn(min = TILE_HEIGHT).testTag(id)
            .clearAndSetSemantics {
                contentDescription = description
                role = androidx.compose.ui.semantics.Role.Button
                if (active) selected = true
            }
            .pressFeedback(onClick = onClick)
            .background(if (active) colors.accent.copy(alpha = 0.15f) else colors.fill, RoundedCornerShape(Radius.tile)),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.xs, Alignment.CenterVertically),
    ) {
        BayIconView(icon, size = IconSize.control, color = if (active) colors.accent else colors.foreground)
        // A quarter of the screen is narrow for some languages: a long word breaks with a hyphen rather than losing its end.
        val style = TextVariant.CAPTION.style(FontWeight.Medium, if (active) colors.accent else colors.foreground)
        BasicText(
            label, Modifier.padding(horizontal = Space.xs), maxLines = 2, overflow = TextOverflow.Ellipsis,
            style = style.copy(textAlign = TextAlign.Center, hyphens = Hyphens.Auto, lineBreak = LineBreak.Paragraph),
        )
    }
}

/** Page zoom, a tenth at a time, kept for this site; the size goes back to Bay's own. */
@Composable
internal fun SiteZoomRow(browser: BrowserModel, strings: Strings, valueID: String, smallerID: String, largerID: String) {
    val zoom = browser.pageZoom
    val usual = browser.app.preferences.textSize.toInt()
    fun step(by: Int): () -> Unit = { browser.setZoom((Math.round(zoom / 10.0).toInt() * 10 + by).coerceIn(ZOOM_MIN, ZOOM_MAX)) }
    ZoomRow(
        ZoomWords(
            strings.t("site.zoom"), strings.percent(zoom), strings.t("site.zoom.out"), strings.t("site.zoom.in"),
            strings.t("site.zoom.reset", mapOf("size" to "$usual")),
        ),
        valueID, smallerID, largerID,
        onSmaller = step(-10).takeIf { zoom > ZOOM_MIN }, onLarger = step(10).takeIf { zoom < ZOOM_MAX },
        onReset = { browser.setZoom(usual) }.takeIf { zoom != usual },
    )
}
