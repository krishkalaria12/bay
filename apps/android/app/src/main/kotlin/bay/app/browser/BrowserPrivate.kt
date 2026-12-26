package bay.app.browser

import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import kotlinx.coroutines.cancel

/** Private is on screen in place of a space: one of its tabs, or its tab view. It's a place of its own, not a space. */
internal val BrowserModel.inPrivate: Boolean get() = app.showingPrivate

/** How many private tabs are open; none are told of while they're locked. */
internal val BrowserModel.privateCount: Int get() = if (locked) 0 else app.privateTabCount

/** The glasses: into Private from a space, and back out. */
internal fun BrowserModel.togglePrivate() = if (inPrivate) leavePrivate() else enterPrivate()

/** From the tab view to Private's; from a page to the private tab last shown, or to the tab view when there is none. */
internal fun BrowserModel.enterPrivate() {
    if (hasPage && overlay == Overlay.NONE) capture(app.activeTabId)
    organizer.cancel()
    privateOver = overlay == Overlay.TABS
    if (!app.showPrivate()) return
    if (activeTab == null) overlay = Overlay.TABS
    refreshMounted()
}

/** Back to the space underneath, in the tab view if that is up. The private tabs stay open. */
internal fun BrowserModel.leavePrivate() {
    organizer.cancel()
    if (!app.leavePrivate()) return
    refreshMounted()
    coverPage()
}

/** Several private cards closed at once, or all of them. The message says how many, as nothing can bring them back. */
internal fun BrowserModel.closePrivateCards(ids: List<String>) {
    organizer.cancel()
    val count = closePrivate(ids)
    if (count > 0) showToast(if (count == 1) strings.t("tabs.oneClosed") else strings.t("tabs.closed", mapOf("count" to "$count")))
}

/** Bay left the foreground: private tabs lock, when the owner asked for that and there are any. */
internal fun BrowserModel.appLeft() {
    previewForeground = false
    if (panel == Panel.LINK) parkPreview()
    if (app.preferences.lockPrivateTabs && app.privateTabCount > 0) {
        if (panel == Panel.PIN && pinTab?.private == true) panel = null
        locked = true
    }
}

/** The fingerprint, face or screen lock unlocks the private tabs. */
internal fun BrowserModel.unlock(activity: android.app.Activity) {
    val builder = BiometricPrompt.Builder(activity).setTitle(strings.t("lock.prompt"))
    if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
        builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
    } else {
        @Suppress("DEPRECATION")
        builder.setDeviceCredentialAllowed(true)
    }
    builder.build().authenticate(CancellationSignal(), activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
            locked = false
        }
    })
}

/**
 * Something private is on screen: Private itself, or a private search over a space. Recents
 * gets no picture of Bay then (MainActivity).
 */
internal val BrowserModel.privateShowing: Boolean
    get() = inPrivate || (overlay == Overlay.SEARCH && searching?.privately == true)
