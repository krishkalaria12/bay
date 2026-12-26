package bay.app.browser

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import bay.app.AppModel
import bay.app.Strings
import bay.core.Action
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.PinKind
import bay.core.SpaceColor
import bay.core.TabGroup
import java.util.UUID

internal enum class TabTool { ACTIONS, GROUP, EDIT, PIN, MOVE, CONFIRM }

internal data class TabTask(
    val ids: List<String>,
    val tool: TabTool,
    val groupId: String? = null,
    val destination: BrowserSpace? = null,
)

internal val BrowserTab.organizable: Boolean get() = !private && url.isNotEmpty()

/** Whether its card can be picked. Private's can, to be closed together; nothing else is done with them. */
internal val BrowserTab.pickable: Boolean get() = private || organizable

/** Keep IDs across rotation and layout changes. Read live cards in visual order just before each command. */
internal class TabOrganizer(private val browser: BrowserModel, private val strings: Strings) {
    private val app get() = browser.app
    var picked by mutableStateOf<Set<String>?>(null)
        private set
    var task by mutableStateOf<TabTask?>(null)
        private set
    val selecting get() = picked != null
    val eligible get() = browser.switcherTabs.filter { it.pickable }
    val selection get() = eligible.filter { picked?.contains(it.id) == true }.map { it.id }

    fun begin(ids: List<String> = emptyList()) {
        picked = ids.toSet()
    }

    fun toggle(ids: List<String>) {
        val before = picked ?: return
        picked = if (before.containsAll(ids)) before - ids.toSet() else before + ids
    }

    fun cancel() {
        picked = null
        task = null
    }

    fun present(next: TabTask?) {
        task = next
    }

    fun commands(ids: List<String>, groupId: String? = null) {
        if (ids.isNotEmpty()) task = TabTask(ids, TabTool.ACTIONS, groupId)
    }

    fun current(ids: List<String>): List<BrowserTab> {
        val wanted = ids.toHashSet()
        return eligible.filter { it.id in wanted }
    }

    private fun edit(ids: List<String>, action: Action, text: String, event: BrowserAction): Boolean {
        if (ids.isEmpty() || current(ids).size != ids.size) return false
        if (!browser.editTabs(action, text)) {
            if (task != null) present(null)
            return false
        }
        cancel()
        browser.refreshMounted()
        app.telemetry.browserAction(event, AppModel.now())
        return true
    }

    fun archive(cards: List<BrowserTab>) {
        if (cards.isEmpty() || cards.any { !it.organizable }) return
        cancel()
        browser.archiveCards(cards)
        app.telemetry.browserAction(BrowserAction.TAB_BATCH_EDIT, AppModel.now())
    }

    fun pin(
        ids: List<String>,
        kind: PinKind = PinKind.ROW,
        folder: String? = null,
        beside: String? = null,
        after: Boolean = false,
        drop: Boolean = false,
    ): Boolean {
        val count = current(ids).distinctBy { it.url }.size
        val pinned = edit(
            ids, Action.PinTabs(ids, ids.map { UUID.randomUUID().toString() }, kind, folder, beside, after),
            if (count == 1) strings.t("toast.pinned") else strings.t("tabGroup.pinned", mapOf("count" to "$count")),
            if (drop) BrowserAction.PIN_DROP else BrowserAction.TAB_BATCH_EDIT,
        )
        if (pinned && folder != null) browser.pinFolderToggles[folder] = true
        return pinned
    }

    fun group(ids: List<String>, group: TabGroup?, title: String, color: SpaceColor, collapsed: Boolean): Boolean {
        val key = group?.id ?: UUID.randomUUID().toString()
        return edit(
            ids, Action.GroupTabs(ids, key, title, color, collapsed),
            strings.t("tabGroup.updated"), BrowserAction.TAB_GROUP_EDIT,
        )
    }

    fun add(ids: List<String>, group: TabGroup) =
        this.group(ids, group, group.title, group.color, group.collapsed)

    fun fold(group: TabGroup) {
        // Disclosure is navigation. It mustn't replace the previous edit's Undo.
        app.dispatch(Action.GroupTabs(group.tabIds, group.id, group.title, group.color, !group.collapsed))
    }

    fun ungroup(ids: List<String>) =
        edit(ids, Action.UngroupTabs(ids), strings.t("tabGroup.removed"), BrowserAction.TAB_GROUP_EDIT)

    fun move(ids: List<String>, space: BrowserSpace) {
        if (space.id == app.activeSpaceId || app.spaces.none { it.id == space.id }) return
        edit(
            ids, Action.MoveTabs(ids, space.id),
            strings.t("tabs.movedTo", mapOf("space" to spaceName(space, strings))), BrowserAction.TAB_BATCH_EDIT,
        )
    }
}
