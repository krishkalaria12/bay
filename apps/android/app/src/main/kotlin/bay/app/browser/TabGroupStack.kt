package bay.app.browser

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.toggleableState
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.TabGroup
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback

/** Draw only cached previews. A folded group doesn't mount its members or change the active tab. */
@Composable
internal fun GroupStack(browser: BrowserModel, strings: Strings, group: TabGroup, drop: TabDrop, modifier: Modifier) {
    val organizer = browser.organizer
    val app = browser.app
    val tint = spaceColor(group.color)
    val colors = Theme.colors
    val shape = RoundedCornerShape(Radius.tile)
    val picked = organizer.picked.orEmpty()
    val count = group.tabIds.size
    val marked = group.tabIds.count { it in picked }
    val allSelected = marked == count
    val partial = marked > 0 && !allSelected
    val label = strings.t(if (group.collapsed) "tabGroup.expand" else "tabGroup.collapse", mapOf("name" to group.title))
    val total = if (count == 1) strings.t("tabs.one") else strings.t("tabs.count", mapOf("count" to "$count"))
    val menu = strings.t("tabGroup.actions", mapOf("name" to group.title))
    Row(
        modifier.landing(drop, Landing.Stack(group.id)).background(colors.surface, shape)
            .background(tint.copy(alpha = 0.10f), shape)
            .border(if (app.activeTabId in group.tabIds || allSelected) 2.dp else 1.dp, tint.copy(alpha = 0.65f), shape)
            .padding(horizontal = Space.sm, vertical = Space.xs),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f).heightIn(min = 52.dp).testTag("tab-group-${group.id}")
                .clearAndSetSemantics {
                    contentDescription = "$label, $total"
                    role = Role.Button
                    onClick { organizer.fold(group); true }
                }.pressFeedback { organizer.fold(group) },
            horizontalArrangement = Arrangement.spacedBy(Space.md),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (group.collapsed) {
                val preview = group.tabIds.take(3).mapNotNull { id -> app.tabs.firstOrNull { it.id == id && !it.private } }
                Box(Modifier.size(66.dp, 72.dp), contentAlignment = Alignment.CenterStart) {
                    preview.indices.reversed().forEach { index ->
                        val tab = preview[index]
                        val thumb = rememberFileImage(tab.snapshot, with(LocalDensity.current) { 46.dp.roundToPx() })
                        val card = RoundedCornerShape(Radius.control)
                        Box(
                            Modifier.size(46.dp, 58.dp).graphicsLayer {
                                rotationZ = index * 5f
                                translationX = index * 8.dp.toPx()
                            }.clip(card).background(colors.surface).border(1.dp, tint, card),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (thumb == null) SiteIcon(app, tab.url, 20.dp)
                            else Image(thumb, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                        }
                    }
                }
            } else Box(Modifier.size(12.dp).background(tint, CircleShape))
            Column(Modifier.weight(1f)) {
                BayText(group.title, variant = TextVariant.CALLOUT, weight = FontWeight.SemiBold, maxLines = 1)
                BayText(total, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            }
            BayIconView(if (group.collapsed) BayIcon.CHEVRON else BayIcon.DOWN, size = IconSize.small, color = colors.muted)
        }
        if (organizer.selecting) {
            Box(
                Modifier.size(48.dp).testTag("tab-group-select-${group.id}").pressFeedback { organizer.toggle(group.tabIds) }
                    .clearAndSetSemantics {
                        contentDescription = strings.t(if (allSelected) "tabGroup.none" else "tabGroup.all") + ", " + group.title
                        role = Role.Checkbox
                        toggleableState = if (partial) ToggleableState.Indeterminate else ToggleableState(allSelected)
                        stateDescription = strings.t("tabGroup.selected", mapOf("count" to "$marked"))
                    },
                contentAlignment = Alignment.Center,
            ) { SelectionCheck(allSelected, partial = partial) }
        } else {
            Box(
                Modifier.size(48.dp).testTag("tab-group-menu-${group.id}")
                    .pressFeedback { organizer.commands(group.tabIds, group.id) }
                    .clearAndSetSemantics { contentDescription = menu; role = Role.Button },
                contentAlignment = Alignment.Center,
            ) { BayIconView(BayIcon.MORE, size = IconSize.control) }
        }
    }
}
