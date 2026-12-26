package bay.app.browser

import bay.app.AppModel
import bay.core.Action
import bay.core.BrowserAction
import bay.core.BrowserSpace
import bay.core.BrowserTab
import bay.core.SpaceColor
import bay.engine.Engine
import java.util.UUID
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Switches space and says so at the top: for switching from a page, where nothing else shows which space it is. */
internal fun BrowserModel.switchSpace(id: String, announce: Boolean = true) {
    if (id == app.activeSpaceId && !inPrivate) return
    val space = app.spaces.firstOrNull { it.id == id } ?: return
    selectSpace(id)
    // Not where the screen already shows the space (the bookmarks drawer).
    if (announce) showTopNote(TopNote(System.nanoTime(), spaceName(space, strings), space))
}

internal val BrowserModel.activeSpace: BrowserSpace? get() = app.spaces.firstOrNull { it.id == app.activeSpaceId }

internal fun BrowserModel.renameSpace(id: String, name: String) = app.dispatch(Action.RenameSpace(id, name))

internal fun BrowserModel.setSpaceIcon(id: String, icon: String) = app.dispatch(Action.SetSpaceIcon(id, icon))

internal fun BrowserModel.setSpaceColor(id: String, color: SpaceColor) = app.dispatch(Action.SetSpaceColor(id, color))

/** Moves a space one place along the bar. */
internal fun BrowserModel.moveSpace(id: String, step: Int) = reorderSpace(id, app.spaces.indexOfFirst { it.id == id } + step)

/** Moves a space to a place in their order. */
internal fun BrowserModel.reorderSpace(id: String, to: Int) {
    if (app.spaces.indexOfFirst { it.id == id } in listOf(-1, to)) return
    editTabs(Action.ReorderSpace(id, to.toLong()), strings.t("toast.spaceMoved"))
}

/** Deletes a space with what it kept, and a moment later its website data. */
internal fun BrowserModel.deleteSpace(id: String) {
    panel = null
    val fallback = app.store.spaces().firstOrNull { it.id != id }?.id ?: "personal"
    app.dispatch(Action.DeleteSpace(id, BrowserModel.blankTab(fallback)))
    refreshMounted()
    scope.launch {
        delay(1_000)
        runCatching { Engine.deleteProfile(context, id) }
    }
}

internal fun BrowserModel.showSpaceOverview() {
    panel = Panel.SPACE_OVERVIEW
    if (activeTab?.private == false) app.telemetry.browserAction(BrowserAction.SPACE_OVERVIEW, AppModel.now())
}

internal fun BrowserModel.moveFromOverview(tab: BrowserTab, space: BrowserSpace) {
    if (tab.private || tab.spaceId == space.id || app.spaces.none { it.id == space.id } ||
        app.allTabs.none { it.id == tab.id && !it.private && it.spaceId == tab.spaceId }) return
    if (!editTabs(Action.MoveTabs(listOf(tab.id), space.id), strings.t("tabs.movedTo", mapOf("space" to spaceName(space, strings))))) return
    refreshMounted()
    if (activeTab?.private == false) app.telemetry.browserAction(BrowserAction.SPACE_MOVE, AppModel.now())
}

/** Switches to a space, out of Private too: the tab it was last on (or a fresh one) becomes current. */
internal fun BrowserModel.selectSpace(id: String) {
    if (id == app.activeSpaceId && !inPrivate) return
    // The page left keeps its latest picture, for the switcher and for coming back to it.
    if (hasPage) capture(app.activeTabId)
    val hasTab = app.allTabs.any { it.spaceId == id }
    app.dispatch(Action.SelectSpace(id, if (hasTab) null else BrowserModel.blankTab(id)))
    refreshMounted()
    coverPage()
}

/** A new space, on its start page. */
internal fun BrowserModel.createSpace(space: BrowserSpace) {
    if (hasPage) capture(app.activeTabId)
    if (!app.dispatch(Action.CreateSpace(space, BrowserModel.blankTab(space.id)))) return
    panel = null
    organizer.cancel()
    didSelectTab()
    tabSwipe.reset()
}

/** A space to start from, with a look no other has. */
internal fun BrowserModel.suggestSpace(): BrowserSpace = app.store.suggestSpace(UUID.randomUUID().toString(), strings.locale)

internal fun BrowserModel.newSpace() {
    panel = Panel.SPACE_NEW
}
