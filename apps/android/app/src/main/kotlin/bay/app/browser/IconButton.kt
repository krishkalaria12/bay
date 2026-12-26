package bay.app.browser

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.IconSize
import bay.design.Theme
import bay.design.pressFeedback

/** A 48 dp button at the foot of a full screen or the drawer: closing, going back, clearing the search. */
@Composable
internal fun IconButton(id: String, label: String, icon: BayIcon, onClick: () -> Unit) {
    Box(
        Modifier.size(BarSize.target).testTag(id)
            .pressFeedback(onClick = onClick)
            .clearAndSetSemantics { contentDescription = label; role = Role.Button },
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = IconSize.row, color = Theme.colors.muted) }
}
