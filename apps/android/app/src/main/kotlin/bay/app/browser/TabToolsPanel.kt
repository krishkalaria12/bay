package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.PinKind
import bay.core.SpaceColor
import bay.core.TabGroup
import bay.core.spaceColors
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.Radius
import bay.design.RowGroup
import bay.design.SectionLabel
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback
import bay.design.style

/** Shares a single command sheet between a stack, a single tab and a selection of nonadjacent cards. */
@Composable
internal fun TabToolsPanel(browser: BrowserModel, strings: Strings) {
    val app = browser.app
    val organizer = browser.organizer
    val live = organizer.task
    var last by remember(app.activeSpaceId) { mutableStateOf<TabTask?>(null) }
    if (live != null) SideEffect { last = live }
    val task = live ?: last ?: return
    val cards = organizer.current(task.ids)
    val ids = cards.map { it.id }
    val group = app.tabGroups.firstOrNull { it.id == task.groupId }
    val invalid = ids.isEmpty() || ids.size != task.ids.size || (task.groupId != null && group == null)
    LaunchedEffect(live, invalid) {
        if (live != null && invalid) organizer.present(null)
    }
    val count = strings.t("tabGroup.selected", mapOf("count" to "${ids.size}"))
    val title = when (task.tool) {
        TabTool.EDIT -> strings.t(if (group == null) "tabGroup.create" else "tabGroup.edit")
        TabTool.GROUP -> strings.t("tabGroup.group")
        TabTool.PIN -> strings.t("pageMenu.pin")
        TabTool.MOVE, TabTool.CONFIRM -> strings.t("drawer.moveTitle")
        TabTool.ACTIONS -> group?.title ?: count
    }
    fun show(tool: TabTool) = organizer.present(task.copy(tool = tool, destination = null))
    val back: (() -> Unit)? = when {
        task.tool == TabTool.ACTIONS -> null
        task.tool == TabTool.CONFIRM -> { { show(TabTool.MOVE) } }
        task.tool == TabTool.EDIT && group == null -> { { show(TabTool.GROUP) } }
        else -> { { show(TabTool.ACTIONS) } }
    }
    val depth = when (task.tool) {
        TabTool.ACTIONS -> 0
        TabTool.CONFIRM -> 2
        TabTool.EDIT -> if (group == null) 2 else 1
        else -> 1
    }
    PanelSheet(
        live != null, title, "tab-tools", strings.sheetWords(title),
        onClose = { organizer.present(null) }, onBack = back, level = depth, key = "tab-tools/${task.tool}/${task.groupId}",
    ) {
        if (invalid) return@PanelSheet
        key(task.tool, task.groupId) {
            if (task.tool != TabTool.ACTIONS || group != null) {
                BayText(count, Modifier.padding(bottom = Space.sm), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            }
            when (task.tool) {
                TabTool.ACTIONS -> RowGroup {
                    if (ids.size == 2 && widePairs() && browser.canPair(ids[0], ids[1])) {
                        ActionRow(strings.t("tabPair.create"), "tab-pair-create", BayIcon.UNFOLD) {
                            browser.pairTabs(ids[0], ids[1])
                        }
                    }
                    if (ids.size == 1 && group == null) TabLifeActions(browser.lifecycle, strings, ids.single())
                    if (group == null) {
                        ActionRow(strings.t("tabGroup.group"), "tab-selection-group", BayIcon.TABS, chevron = true) { show(TabTool.GROUP) }
                    } else {
                        ActionRow(strings.t("tabGroup.edit"), "tab-group-edit", BayIcon.PALETTE, chevron = true) { show(TabTool.EDIT) }
                        ActionRow(strings.t("tabGroup.select"), "tab-group-select", BayIcon.CHECK) {
                            organizer.present(null)
                            organizer.begin(ids)
                        }
                    }
                    ActionRow(strings.t("tabGroup.move"), "tab-selection-move", BayIcon.FORWARD, chevron = true, enabled = app.spaces.size > 1) { show(TabTool.MOVE) }
                    ActionRow(strings.t("pageMenu.pin"), "tab-selection-pin", BayIcon.PIN, chevron = true) { show(TabTool.PIN) }
                    ActionRow(strings.t("pageMenu.share"), "tab-selection-share", BayIcon.SHARE) {
                        organizer.cancel()
                        browser.shareCards(ids)
                    }
                    if (group != null) {
                        ActionRow(strings.t("tabGroup.ungroup"), "tab-group-ungroup", BayIcon.UNFOLD) { organizer.ungroup(ids) }
                    }
                    ActionRow(strings.t("tabGroup.archive"), "tab-selection-archive", BayIcon.ARCHIVE, destructive = true) {
                        organizer.archive(cards)
                    }
                }
                TabTool.GROUP -> RowGroup {
                    if (ids.size >= 2) {
                        ActionRow(strings.t("tabGroup.create"), "tab-group-new", BayIcon.ADD) { show(TabTool.EDIT) }
                    }
                    app.tabGroups.filterNot { it.tabIds.containsAll(ids) }.forEach { existing ->
                        ActionRow(
                            strings.t("tabGroup.addTo", mapOf("name" to existing.title)), "tab-group-add-${existing.id}",
                            leading = { Box(Modifier.size(16.dp).background(spaceColor(existing.color), CircleShape)) },
                        ) { organizer.add(ids, existing) }
                    }
                    if (app.tabGroups.any { it.tabIds.any(ids::contains) }) {
                        ActionRow(strings.t("tabGroup.remove"), "tab-group-remove", BayIcon.UNFOLD) { organizer.ungroup(ids) }
                    }
                    if (ids.size == 1) {
                        ActionRow(strings.t("tabGroup.create"), "tab-group-pick", BayIcon.CHECK, detail = strings.t("tabGroup.select")) {
                            organizer.present(null)
                            organizer.begin(ids)
                        }
                    }
                }
                TabTool.EDIT -> GroupEditor(organizer, strings, ids, group, app.tabGroups.size + 1)
                TabTool.PIN -> {
                    val selectedUrls = cards.mapTo(HashSet()) { it.url }
                    val otherPins = app.pins.filterNot { it.url in selectedUrls }
                    val first = otherPins.firstOrNull { it.kind == PinKind.ROW && it.folderId == null }
                    RowGroup {
                        ActionRow(strings.t("pin.essentialShort"), "tab-pin-essential", BayIcon.PIN) { organizer.pin(ids, PinKind.ESSENTIAL) }
                        if (first != null) {
                            ActionRow(strings.t("tabGroup.first"), "tab-pin-first", BayIcon.UP) { organizer.pin(ids, beside = first.id) }
                        }
                        ActionRow(strings.t("tabGroup.last"), "tab-pin-end", BayIcon.DOWN) { organizer.pin(ids) }
                        app.folders.forEach { folder ->
                            ActionRow(folder.name, "tab-pin-folder-${folder.id}", BayIcon.FOLDER) { organizer.pin(ids, folder = folder.id) }
                        }
                    }
                    val positions = otherPins.filterNot { it.id == first?.id }
                    if (positions.isNotEmpty()) RowGroup(strings.t("tabs.pinned")) {
                        positions.forEach { pin ->
                            val name = pin.title.ifEmpty { displayUrl(pin.url) }
                            ActionRow(
                                strings.t("tabGroup.before", mapOf("name" to name)), "tab-pin-before-${pin.id}",
                                detail = app.folders.firstOrNull { it.id == pin.folderId }?.name,
                                leading = { SiteIcon(app, pin.url, 22.dp) },
                            ) { organizer.pin(ids, pin.kind, pin.folderId, pin.id) }
                        }
                    }
                }
                TabTool.MOVE -> RowGroup {
                    app.spaces.filter { it.id != app.activeSpaceId }.forEach { space ->
                        val name = spaceName(space, strings)
                        ActionRow(name, "tab-selection-space-${space.id}", leading = { SpaceGlyph(space, name, 30.dp) }, chevron = true) {
                            organizer.present(task.copy(tool = TabTool.CONFIRM, destination = space))
                        }
                    }
                }
                TabTool.CONFIRM -> task.destination?.let { space ->
                    val name = spaceName(space, strings)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.md)) {
                        SpaceGlyph(space, name, 34.dp)
                        BayText(name, variant = TextVariant.HEADLINE, weight = FontWeight.SemiBold)
                    }
                    BayText(strings.t("tabGroup.moveConfirm", mapOf("space" to name)), Modifier.padding(vertical = Space.lg))
                    PillButton(strings.t("tabGroup.moveHere"), Modifier.fillMaxWidth().testTag("tab-selection-confirm")) {
                        organizer.move(ids, space)
                    }
                }
            }
        }
    }
}

@Composable
private fun GroupEditor(organizer: TabOrganizer, strings: Strings, ids: List<String>, group: TabGroup?, index: Int) {
    var name by remember { mutableStateOf(group?.title.orEmpty()) }
    var color by remember { mutableStateOf(group?.color ?: SpaceColor.BLUE) }
    val fallback = strings.t("tabGroup.default", mapOf("index" to "$index"))
    fun save() {
        organizer.group(ids, group, name.trim().ifEmpty { fallback }, color, group?.collapsed ?: true)
    }
    val label = strings.t("tabGroup.name")
    BasicTextField(
        name, { name = it.take(40) }, Modifier.fillMaxWidth().testTag("tab-group-name").semantics { contentDescription = label },
        singleLine = true, textStyle = TextVariant.BODY.style(color = Theme.colors.foreground),
        cursorBrush = SolidColor(Theme.colors.accent), keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { save() }),
        decorationBox = { field ->
            Box(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).background(Theme.colors.fill, RoundedCornerShape(Radius.control))
                    .padding(horizontal = Space.lg, vertical = Space.md),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (name.isEmpty()) BayText(fallback, Modifier.clearAndSetSemantics {}, tone = TextTone.MUTED)
                field()
            }
        },
    )
    SectionLabel(strings.t("space.edit.color"))
    FlowRow(horizontalArrangement = Arrangement.spacedBy(Space.sm)) {
        spaceColors().forEach { choice ->
            val id = choice.name.lowercase()
            val tint = spaceColor(choice)
            Box(
                Modifier.size(48.dp).testTag("tab-group-color-$id")
                    .pressFeedback(role = Role.RadioButton) { color = choice }
                    .clearAndSetSemantics { contentDescription = strings.t("space.color.$id"); selected = color == choice }
                    .then(if (choice == color) Modifier.border(2.dp, tint, CircleShape) else Modifier),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(32.dp).background(tint, CircleShape), contentAlignment = Alignment.Center) {
                    if (choice == color) BayIconView(BayIcon.CHECK, size = IconSize.small, color = androidx.compose.ui.graphics.Color.White)
                }
            }
        }
    }
    PillButton(strings.t("save.done"), Modifier.fillMaxWidth().padding(top = Space.lg).testTag("tab-group-save"), enabled = group != null || ids.size >= 2) { save() }
}
