package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.PanelSheet
import bay.design.SheetIconButton
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback

/** The drawer and switcher keep their own editing state and viewport under this sheet. */
internal class FolderPreview(
    val id: String,
    val title: String,
    val onRename: () -> Unit,
    val onDelete: () -> Unit,
    val onMove: (() -> Unit)? = null,
    val savePosition: () -> Unit,
)

@Composable
internal fun FolderPreviewSheet(browser: BrowserModel, strings: Strings, preview: FolderPreview?, close: () -> Unit) {
    val app = browser.app
    val bookmarks = preview?.onMove != null
    // Retain only the display values through the exit transition, never callbacks into a closed drawer.
    var displayed by remember(app.activeSpaceId) { mutableStateOf<Pair<String, List<bay.core.FolderPreviewItem>>?>(null) }
    val current = remember(preview, app.revision) {
        preview?.let { it.title to app.store.folderPreview(app.activeSpaceId, it.id, bookmarks) }
    }
    if (current != null) androidx.compose.runtime.SideEffect { displayed = current }
    val (title, items) = current ?: displayed ?: return
    LaunchedEffect(preview) {
        if (preview != null && browser.activeTab?.private != true) {
            app.telemetry.browserAction(BrowserAction.FOLDER_PREVIEW, AppModel.now())
        }
    }
    PanelSheet(
        preview != null, title, "folder-preview", strings.sheetWords(title), close, maxFraction = 0.58f,
        accessory = {
            var menu by remember { mutableStateOf(false) }
            Box {
                SheetIconButton(BayIcon.MORE, strings.t("bar.more"), Modifier.testTag("folder-preview-menu")) { menu = true }
                if (menu && preview != null) HoldMenu(onDismiss = { menu = false }) {
                    MenuChoice(strings.t(if (bookmarks) "drawer.rename" else "tabs.renameFolder")) { close(); preview.onRename() }
                    preview.onMove?.let { move -> MenuChoice(strings.t("drawer.move")) { close(); move() } }
                    MenuChoice(strings.t(if (bookmarks) "drawer.remove" else "tabs.deleteFolder"), destructive = true) { close(); preview.onDelete() }
                }
            }
        },
    ) {
        if (items.isEmpty()) {
            Box(Modifier.fillMaxWidth().padding(vertical = Space.xl), contentAlignment = Alignment.Center) {
                BayText(strings.t("folder.empty"), variant = TextVariant.CALLOUT, tone = TextTone.MUTED)
            }
        }
        items.forEachIndexed { index, item ->
            val name = item.title.ifEmpty { siteName(item.url) }
            val path = if (item.location.isEmpty()) displayUrl(item.url) else item.location + " · " + siteName(item.url)
            Row(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).testTag("folder-preview-item-$index")
                    .semantics(mergeDescendants = true) { role = Role.Button }
                    .pressFeedback(enabled = preview != null) {
                        preview?.savePosition?.invoke()
                        close()
                        browser.openPreviewItem(item, bookmarks)
                    },
                horizontalArrangement = Arrangement.spacedBy(Space.md),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(app, item.url, 28.dp)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    BayText(name, variant = TextVariant.CALLOUT, weight = FontWeight.Medium, maxLines = 1)
                    BayText(path, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED, maxLines = 1)
                }
                if (item.tabId == app.activeTabId) BayIconView(BayIcon.TICK, size = IconSize.inline, color = Theme.colors.accent)
            }
        }
    }
}
