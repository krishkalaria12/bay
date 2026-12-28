package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTagsAsResourceId
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import androidx.compose.ui.zIndex
import bay.app.Strings
import bay.core.BrowserFolder
import bay.core.PinBadge
import bay.core.PinKind
import bay.core.PinnedSite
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
import bay.design.overWallpaper
import bay.design.pressFeedback
import bay.design.style
import androidx.compose.ui.unit.Dp

/** What the Pinned section's name field is for: a new folder, or one being renamed where it sits. */
sealed interface FolderNaming {
    data object New : FolderNaming

    data class Rename(val id: String) : FolderNaming
}

/** Folder reorder stays separate from dragging a page into or out of the pinned rows. */
private class PinDrag {
    var folder by mutableStateOf<String?>(null)
    var offset by mutableFloatStateOf(0f)
    var target by mutableStateOf<String?>(null)
    val frames = mutableMapOf<String, Rect>()
}

internal data class PinnedRows(
    val loose: List<PinnedSite>,
    val folders: List<Pair<BrowserFolder, List<PinnedSite>>>,
)

internal fun groupPinnedRows(rows: List<PinnedSite>, folders: List<BrowserFolder>): PinnedRows {
    val byFolder = rows.groupBy { it.folderId }
    // The folder list sets the display order, including empty folders and excluding unknown IDs.
    return PinnedRows(byFolder[null].orEmpty(), folders.map { it to byFolder[it.id].orEmpty() })
}

/**
 * The pinned rows, loose ones first and then the folders, under "Pinned" with a + for a new folder. Holding a row lifts
 * it to drag into a folder, out of one (onto "Pinned"), or beside another; let go where it was, its actions are offered.
 * Holding a folder previews its pages without opening it.
 */
@Composable
internal fun PinnedSection(browser: BrowserModel, strings: Strings, rows: List<PinnedSite>, drop: TabDrop, naming: FolderNaming?, onNaming: (FolderNaming?) -> Unit, onPreview: (BrowserFolder) -> Unit) {
    val app = browser.app
    val colors = Theme.colors
    val toggles = browser.pinFolderToggles
    val drag = remember { PinDrag() }
    val (loose, folders) = groupPinnedRows(rows, app.folders)
    // A folder being dragged shows closed, so only its row moves.
    fun isOpen(id: String, inside: List<PinnedSite>) = drag.folder != id && (toggles[id] ?: inside.any { app.pinTabs[it.id] == app.activeTabId })
    @Composable
    fun pinRow(row: PinnedSite, indent: Boolean) = key(row.id) {
        PinRow(browser, strings, row, app.pinTabs[row.id] == app.activeTabId, indent, drop, onFolderOpened = { toggles[it] = true })
    }

    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Row(
            Modifier.fillMaxWidth().testTag("tab-pin-drop").landing(drop, Landing.Pinned)
                .padding(start = Space.sm),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BayText(strings.t("tabs.pinned"), Modifier.weight(1f), variant = TextVariant.FOOTNOTE, weight = FontWeight.Medium, color = colors.overWallpaper)
            Box(
                Modifier.size(BarSize.target).testTag("tab-pinned-new-folder")
                    .pressFeedback { onNaming(FolderNaming.New) }
                    .clearAndSetSemantics { contentDescription = strings.t("tabs.newFolder"); role = Role.Button },
                contentAlignment = Alignment.Center,
            ) { BayIconView(BayIcon.ADD, size = IconSize.inline, color = colors.muted) }
        }
        loose.forEach { pinRow(it, indent = false) }
        folders.forEach { (folder, inside) ->
            key(folder.id) {
                if (naming == FolderNaming.Rename(folder.id)) {
                    FolderNameField(folder.name, strings.t("tabs.folderName")) { name ->
                        onNaming(null)
                        if (name != null && name != folder.name) browser.renameFolder(folder.id, name)
                    }
                } else {
                    FolderRow(browser, strings, folder, inside.size, isOpen(folder.id, inside), drag, drop,
                        onToggle = { toggles[folder.id] = !isOpen(folder.id, inside) },
                        onRename = { onNaming(FolderNaming.Rename(folder.id)) },
                        onPreview = {
                            toggles[folder.id] = isOpen(folder.id, inside)
                            onPreview(folder)
                        },
                    )
                }
            }
            if (isOpen(folder.id, inside)) inside.forEach { pinRow(it, indent = true) }
        }
        if (naming == FolderNaming.New) {
            FolderNameField("", strings.t("tabs.folderName")) { name ->
                onNaming(null)
                if (name != null) browser.newFolder(name)
            }
        }
    }
}

/**
 * A pinned folder: a row that opens to show the pinned rows in it, as the desktop's Pinned folders do. Held and moved,
 * it lifts and lands before or after the folder it's let go on; held and let go where it was, its preview opens.
 */
@Composable
private fun FolderRow(browser: BrowserModel, strings: Strings, folder: BrowserFolder, count: Int, open: Boolean, drag: PinDrag, drop: TabDrop, onToggle: () -> Unit, onRename: () -> Unit, onPreview: () -> Unit) {
    val app = browser.app
    val view = LocalView.current
    val colors = Theme.colors
    val key = "folder:${folder.id}"
    val lifted = drag.folder == folder.id
    val index = app.folders.indexOfFirst { it.id == folder.id }
    Box(
        Modifier.zIndex(if (lifted) 1f else 0f).graphicsLayer {
            translationY = if (lifted) drag.offset else 0f
            shadowElevation = if (lifted) 12.dp.toPx() else 0f
            shape = RoundedCornerShape(Radius.control)
        },
    ) {
        Row(
            Modifier.fillMaxWidth().testTag("tab-folder-${folder.id}").landing(drop, Landing.Folder(folder.id))
                .onGloballyPositioned { if (!lifted) drag.frames[key] = it.boundsInWindow() }
                .semantics(mergeDescendants = true) {
                    role = Role.Button
                    val action = strings.t(if (open) "tabGroup.collapse" else "tabGroup.expand", mapOf("name" to folder.name))
                    onClick(action) { onToggle(); true }
                    customActions = listOfNotNull(
                        CustomAccessibilityAction(strings.t("folder.preview")) { onPreview(); true },
                        CustomAccessibilityAction(strings.t("tabs.renameFolder")) { onRename(); true },
                        CustomAccessibilityAction(strings.t("tabs.deleteFolder")) { browser.deleteFolder(folder.id); true },
                        app.folders.getOrNull(index - 1)?.let { up -> CustomAccessibilityAction(strings.t("tabs.folderUp")) { browser.moveFolder(folder.id, up.id, false); true } },
                        app.folders.getOrNull(index + 1)?.let { down -> CustomAccessibilityAction(strings.t("tabs.folderDown")) { browser.moveFolder(folder.id, down.id, true); true } },
                    )
                }
                .pointerInput(folder.id) {
                    awaitEachGesture {
                        val down = awaitFirstDown()
                        var cancelled = false
                        val up = withTimeoutOrNull(viewConfiguration.longPressTimeoutMillis) {
                            waitForUpOrCancellation().also { if (it == null) cancelled = true }
                        }
                        when {
                            up != null -> {
                                up.consume()
                                onToggle()
                            }
                            cancelled -> {}
                            else -> {
                                Haptics.hold(view)
                                val start = (drag.frames[key]?.topLeft ?: Offset.Zero) + down.position
                                var moved = 0f
                                val ended = drag(down.id) { change ->
                                    val dy = change.positionChange().y
                                    change.consume()
                                    moved += kotlin.math.abs(dy)
                                    if (drag.folder == null && moved > 8.dp.toPx()) {
                                        drag.folder = folder.id
                                        drag.offset = 0f
                                    }
                                    if (drag.folder != folder.id) return@drag
                                    drag.offset += dy
                                    val y = start.y + drag.offset
                                    val over = drag.frames.entries.firstOrNull { it.key.startsWith("folder:") && it.key != key && y >= it.value.top && y < it.value.bottom }?.key
                                    if (over != drag.target) {
                                        drag.target = over
                                        if (over != null) Haptics.select(view)
                                    }
                                }
                                // Not a tap on what's behind it, too.
                                currentEvent.changes.forEach { it.consume() }
                                val target = drag.target?.removePrefix("folder:")
                                val carried = drag.folder == folder.id
                                drag.folder = null
                                drag.offset = 0f
                                drag.target = null
                                if (!ended) return@awaitEachGesture
                                if (!carried) onPreview()
                                else if (target != null) {
                                    val folders = app.folders
                                    val from = folders.indexOfFirst { it.id == folder.id }
                                    val to = folders.indexOfFirst { it.id == target }
                                    if (from >= 0 && to >= 0) browser.moveFolder(folder.id, target, from < to)
                                }
                            }
                        }
                    }
                }
                .background(
                    when {
                        drag.target == key -> colors.accent.copy(alpha = 0.25f)
                        // Solid while it's carried, so the row it passes over doesn't show through.
                        lifted -> colors.surface
                        else -> Color.Transparent
                    },
                    RoundedCornerShape(Radius.control),
                )
                .heightIn(min = BarSize.target).padding(horizontal = Space.sm),
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BayIconView(BayIcon.FOLDER, size = IconSize.small)
            BayText(folder.name, Modifier.weight(1f), variant = TextVariant.CALLOUT, maxLines = 1)
            if (count > 0) BayText("$count", variant = TextVariant.FOOTNOTE, color = colors.overWallpaper)
            BayIconView(BayIcon.CHEVRON, Modifier.graphicsLayer { rotationZ = if (open) 90f else 0f }, size = IconSize.inline, color = colors.muted)
        }
    }
}

/**
 * A pinned row: its site's icon and name. A tap opens its tab; held, it lifts and follows the finger and lands where
 * it's let go; held and let go without moving, its menu opens (into or out of a folder, Unpin).
 */
@Composable
private fun PinRow(browser: BrowserModel, strings: Strings, row: PinnedSite, active: Boolean, indent: Boolean, drop: TabDrop, onFolderOpened: (String) -> Unit) {
    val app = browser.app
    val colors = Theme.colors
    var menu by remember { mutableStateOf(false) }
    val badge = app.pinBadges[row.id]
    val title = (badge?.title ?: row.title).ifEmpty { displayUrl(row.url) }
    Box {
        Row(
            Modifier.fillMaxWidth().testTag("tab-pinned-${row.id}")
                .clearAndSetSemantics {
                    contentDescription = badge.spoken(title, strings)
                    role = Role.Button
                    selected = active
                    onClick { browser.openPin(row); true }
                    customActions = listOfNotNull(
                        CustomAccessibilityAction(strings.t("tabGroup.menu")) { menu = true; true },
                        if (browser.awayFromHome(row)) CustomAccessibilityAction(strings.t("tabGroup.home")) { browser.returnPinHome(row); true } else null,
                        CustomAccessibilityAction(badge.toggleLabel(strings)) { browser.toggleBadge(row); true },
                        CustomAccessibilityAction(strings.t("pin.unpin")) { browser.unpin(row); true },
                    )
                }
                .carry(drop, Landing.Pin(row.id, false), tap = { browser.openPin(row) }, hold = { menu = true })
                .background(if (active) colors.fill else Color.Transparent, RoundedCornerShape(Radius.control))
                .heightIn(min = BarSize.target).padding(start = if (indent) Space.xl + Space.sm else Space.sm, end = Space.sm),
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SiteIcon(app, row.url, 20.dp)
            BayText(title, Modifier.weight(1f), variant = TextVariant.CALLOUT, weight = if (active) FontWeight.SemiBold else null, maxLines = 1)
            PinUnread(badge)
        }
        if (menu) {
            HoldMenu(onDismiss = { menu = false }) {
                PinHomeChoice(browser, row, strings) { menu = false }
                PinPositionChoices(browser, row, strings) { menu = false }
                app.folders.firstOrNull { it.id == row.folderId }?.let { folder ->
                    MenuChoice(strings.t("pin.takeOut", mapOf("folder" to folder.name))) { menu = false; browser.movePin(row, PinKind.ROW, null) }
                }
                app.folders.filter { it.id != row.folderId }.forEach { folder ->
                    MenuChoice(strings.t("pin.moveTo", mapOf("folder" to folder.name))) {
                        menu = false
                        browser.movePin(row, PinKind.ROW, folder.id)
                        onFolderOpened(folder.id)
                    }
                }
                MenuChoice(badge.toggleLabel(strings)) { menu = false; browser.toggleBadge(row) }
                MenuChoice(strings.t("pin.unpin"), destructive = true) { menu = false; browser.unpin(row) }
            }
        }
    }
}

/** The same ordering and kind changes as dragging across the row and essential grids. */
@Composable
internal fun PinPositionChoices(browser: BrowserModel, pin: PinnedSite, strings: Strings, dismiss: () -> Unit) {
    val peers = browser.app.pins.filter { it.kind == pin.kind && it.folderId == pin.folderId }
    val here = peers.indexOfFirst { it.id == pin.id }
    if (here < 0) return
    peers.getOrNull(here - 1)?.let { previous ->
        MenuChoice(strings.t("pin.earlier")) {
            dismiss()
            browser.movePin(pin, pin.kind, pin.folderId, previous.id)
        }
    }
    peers.getOrNull(here + 1)?.let { next ->
        MenuChoice(strings.t("pin.later")) {
            dismiss()
            browser.movePin(pin, pin.kind, pin.folderId, next.id, after = true)
        }
    }
    val essential = pin.kind == PinKind.ESSENTIAL
    MenuChoice(strings.t(if (essential) "pin.makeRow" else "pin.essentialShort")) {
        dismiss()
        browser.movePin(pin, if (essential) PinKind.ROW else PinKind.ESSENTIAL, null)
    }
}

@Composable
internal fun PinHomeChoice(browser: BrowserModel, pin: PinnedSite, strings: Strings, dismiss: () -> Unit) {
    if (browser.awayFromHome(pin)) {
        bay.design.ActionRow(strings.t("tabGroup.home"), "pin-home-${pin.id}", BayIcon.RELOAD) {
            dismiss()
            browser.returnPinHome(pin)
        }
    }
}

/** The small menu a held row opens beside itself, as the bookmarks drawer's rows do. */
@OptIn(androidx.compose.ui.ExperimentalComposeUiApi::class)
@Composable
fun HoldMenu(width: Dp = 220.dp, onDismiss: () -> Unit, content: @Composable () -> Unit) {
    Popup(alignment = Alignment.TopEnd, onDismissRequest = onDismiss, properties = PopupProperties(focusable = true)) {
        Column(
            Modifier.width(width).heightIn(max = 560.dp).background(Theme.colors.surface, RoundedCornerShape(12.dp))
                .verticalScroll(rememberScrollState()).padding(vertical = Space.xs)
                // A popup is a window of its own, which the screen's setting for ids doesn't reach.
                .semantics { testTagsAsResourceId = true }.testTag("hold-menu"),
        ) { content() }
    }
}

/** A folder's name typed where the folder sits: Done or leaving the field keeps it; left empty, nothing changes (null). */
@Composable
fun FolderNameField(name: String, placeholder: String, onDone: (String?) -> Unit) {
    val colors = Theme.colors
    val focus = remember { FocusRequester() }
    // The cursor starts after the name, to add to it or delete back from it.
    var text by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(name, androidx.compose.ui.text.TextRange(name.length))) }
    var done by remember { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    fun finish() {
        if (done) return
        done = true
        onDone(text.text.trim().ifEmpty { null })
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Row(
        Modifier.fillMaxWidth().heightIn(min = BarSize.target).background(colors.fill, RoundedCornerShape(Radius.control)).padding(horizontal = Space.sm),
        horizontalArrangement = Arrangement.spacedBy(Space.md),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BayIconView(BayIcon.FOLDER, size = IconSize.small, color = colors.muted)
        Box(Modifier.weight(1f)) {
            if (text.text.isEmpty()) BayText(placeholder, variant = TextVariant.CALLOUT, color = colors.muted, maxLines = 1)
            BasicTextField(
                text,
                { text = it },
                Modifier.fillMaxWidth().focusRequester(focus).testTag("tab-folder-name")
                    .onFocusChanged {
                        if (focused && !it.isFocused) finish()
                        focused = it.isFocused
                    }
                    .semantics { contentDescription = placeholder },
                singleLine = true,
                textStyle = TextVariant.CALLOUT.style(color = colors.foreground),
                cursorBrush = SolidColor(colors.accent),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { finish() }),
            )
        }
    }
}

internal fun PinBadge?.spoken(name: String, strings: Strings): String {
    val count = this?.label ?: return name
    return if (count.isEmpty()) strings.t("pin.new", mapOf("name" to name))
    else strings.t("pin.count", mapOf("name" to name, "count" to count))
}

internal fun PinBadge?.toggleLabel(strings: Strings) =
    strings.t(if (this?.hidden == true) "pin.showUnread" else "pin.hideUnread")

internal fun BrowserModel.toggleBadge(pin: PinnedSite) {
    changeSiteSetting(pin) { it.copy(hideUnread = !it.hideUnread) }
}

@Composable
internal fun PinUnread(badge: PinBadge?, modifier: Modifier = Modifier) {
    val label = badge?.label ?: return
    val colors = Theme.colors
    val shape = modifier.clearAndSetSemantics {}.background(colors.accentFill, CircleShape)
    if (label.isEmpty()) {
        Box(shape.size(10.dp))
    } else {
        Box(shape.sizeIn(minWidth = 19.dp, minHeight = 19.dp).padding(horizontal = 5.dp), contentAlignment = Alignment.Center) {
            BayText(label, variant = TextVariant.CAPTION, weight = FontWeight.Bold, color = colors.accentForeground, maxLines = 1)
        }
    }
}
