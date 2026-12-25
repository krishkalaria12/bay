package bay.app.browser

import bay.app.BlockerStatus
import bay.core.TipId
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

internal fun BrowserModel.showToast(text: String, actionLabel: String? = null, action: (() -> Unit)? = null) = show(ToastMessage(System.nanoTime(), text, actionLabel, action))

/** A notice at the top of the screen for a moment; one with an action stays a little longer. */
internal fun BrowserModel.showTopNote(note: TopNote) {
    topNote = note
    topNoteTimer?.cancel()
    topNoteTimer = scope.launch {
        delay(if (note.action == null) 1_400 else 3_000)
        if (topNote?.id == note.id) topNote = null
    }
}

internal fun BrowserModel.dismissTopNote() {
    topNote = null
}

/** A reading tool's notice: what Inspect, Reader or the element picker did, or why it couldn't. */
internal fun BrowserModel.showNotice(text: String) = show(ToastMessage(System.nanoTime(), text, notice = true))

internal fun BrowserModel.show(message: ToastMessage) {
    toast = message
    toastTimer?.cancel()
    toastTimer = scope.launch {
        delay(context.messageTime(message.action != null))
        if (toast?.id == message.id) toast = null
    }
}

internal fun BrowserModel.dismissToast() {
    toast = null
}

/**
 * The first-run tip showing, if any, one at a time and never while anything else is up: what blocking did, over the
 * first page that finishes loading with it on, then the bar's swipe once two pages are open.
 */
internal val BrowserModel.tip: TipId?
    get() {
        if (overlay != Overlay.NONE || panel != null || locked || covered || link != null || find != null) return null
        val seen = app.preferences.tipsSeen
        if (TipId.BLOCKING !in seen && hasPage && !activeNavigation.isLoading && blocking == PageBlocking.ON && app.blockerStatus is BlockerStatus.Ready) {
            return TipId.BLOCKING
        }
        if (TipId.BAR in seen) return null
        return if (app.tabs.count { it.url.isNotEmpty() && !it.private } > 1) TipId.BAR else null
    }
