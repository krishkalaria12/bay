package bay.app.settings

import android.os.SystemClock
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.app.browser.sheetWords
import bay.core.SettingsConfirm
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant

/** How long the button that goes ahead ignores taps: the second tap of a double tap on the row must not reach it. */
private const val CONFIRM_GUARD_MS = 500L

/** Whether a tap at [now] on the button of a sheet that asked at [askedAt] is an answer, rather than a slip. */
internal fun answersConfirm(askedAt: Long, now: Long): Boolean = now - askedAt >= CONFIRM_GUARD_MS

/** Asks before a row's action that can't be taken back: what is lost, the button that does it, and the way out. */
@Composable
internal fun ConfirmSheet(confirm: SettingsConfirm?, strings: Strings, onConfirm: () -> Unit, onCancel: () -> Unit) {
    // The question stays written on the sheet while it slides away.
    var asked by remember { mutableStateOf(confirm) }
    LaunchedEffect(confirm) { if (confirm != null) asked = confirm }
    val shown = confirm ?: asked ?: return
    val askedAt = remember(confirm) { SystemClock.uptimeMillis() }
    PanelSheet(
        confirm != null, shown.title, "${shown.id}-sheet", strings.sheetWords(shown.title), onClose = onCancel,
        // The whole question shows, however long it is in the app's language.
        header = {
            BayText(shown.title, Modifier.weight(1f).semantics { heading() }, variant = TextVariant.HEADLINE, weight = FontWeight.SemiBold)
        },
    ) {
        BayText(shown.detail, tone = TextTone.MUTED)
        Column(Modifier.padding(top = Space.xl), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
            PillButton(shown.action, Modifier.testTag("${shown.id}-confirm").fillMaxWidth().heightIn(min = 48.dp), danger = true) {
                if (confirm != null && answersConfirm(askedAt, SystemClock.uptimeMillis())) onConfirm()
            }
            PillButton(shown.cancel, Modifier.testTag("${shown.id}-cancel").fillMaxWidth().heightIn(min = 48.dp), onClick = onCancel)
        }
    }
}
