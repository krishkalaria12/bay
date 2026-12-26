package bay.design

import androidx.compose.foundation.focusGroup
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex

/** For what another layer stands over while [covered]: a screen reader doesn't read it, and a keyboard's focus stays out. */
fun Modifier.outOfReach(covered: Boolean): Modifier =
    focusProperties { onEnter = { if (covered) cancelFocusChange() } }.focusGroup()
        .then(if (covered) Modifier.clearAndSetSemantics {} else Modifier)

/**
 * A screen, sheet or panel of its own. A screen reader says its [title] as it opens, starts in it, and goes back to
 * where it was once it closes.
 */
fun Modifier.pane(title: String): Modifier = semantics {
    paneTitle = title
    isTraversalGroup = true
    traversalIndex = -1f
}

/** Read as one part, in the [place] it has among the others beside it rather than where it's drawn. */
fun Modifier.readAt(place: Float): Modifier = semantics {
    isTraversalGroup = true
    traversalIndex = place
}
