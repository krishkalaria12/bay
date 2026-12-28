package bay.app.browser

import bay.app.AppModel
import bay.engine.PageRequest

/** A page may ask now: its tab is on screen, unlocked, with nothing over it, and it has something to ask. */
internal val BrowserModel.canAsk: Boolean
    get() = requests.asks(app.activeTabId) && overlay == Overlay.NONE && !holdMenu.open && !sheetOpen && !covered && !drawerOpen && !tabChoicesLocked

/** Brings up the question of the tab on screen. One whose tab went from under its sheet goes back to waiting. */
internal fun BrowserModel.presentRequest() {
    if (requests.shown?.let { it.tabId != app.activeTabId } == true) shelveRequest()
    if (canAsk && requests.show(app.activeTabId)) panel = Panel.REQUEST
}

internal fun BrowserModel.shelveRequest() {
    if (requests.shown == null) return
    requests.shelve()
    if (panelState == Panel.REQUEST) panelState = null
}

/** The tab's page no longer waits for an answer. */
internal fun BrowserModel.dropRequests(tabId: String) {
    if (requests.drop(tabId) && panelState == Panel.REQUEST) panelState = null
}

/**
 * Answers the page question on show, then shows the tab's next one, if any. `save` files the sign-in typed into the
 * server's HTTP sign-in, never from a private tab.
 */
internal fun BrowserModel.answerPageRequest(accepted: Boolean, value: String? = null, username: String? = null, password: String? = null, save: Boolean = false) {
    val (tabId, request) = requests.take() ?: return
    views[tabId]?.answerPageRequest(request.id, accepted, value, username, password)
    if (save && accepted && request.kind == "auth" && username != null && password != null && !isPrivate(tabId)) {
        if (!app.logins.save(request.url, username, password, AppModel.now())) {
            showToast(strings.t("passwords.unavailable"))
        }
    }
    if (panel == Panel.REQUEST && !requests.show(app.activeTabId)) panel = null
}

/**
 * Answers a sign-in with the login saved for its site; false when there's none, it just failed, or the tab is private
 * (its sign-ins stay in the private session).
 */
internal fun BrowserModel.signInSilently(tabId: String, request: PageRequest): Boolean {
    val key = "$tabId ${bay.core.originOf(request.url) ?: request.url}"
    if (signedInSilently.remove(key)) return false
    if (isPrivate(tabId)) return false
    val login = app.logins.find(request.url) ?: return false
    val view = views[tabId] ?: return false
    signedInSilently += key
    // Chromium asks while it's still making the sign-in, and an answer then fails its check
    // (`!creating_login_delegate_`): the answer goes on the next turn of the main loop, as a person's would.
    android.os.Handler(android.os.Looper.getMainLooper()).post {
        view.answerPageRequest(request.id, true, null, login.username, login.password)
    }
    return true
}
