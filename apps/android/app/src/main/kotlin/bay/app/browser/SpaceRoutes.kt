package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant

/** The link menu offers a one-off destination. Site settings edits the rule without opening a page. */
@Composable
internal fun SpaceRoutes(
    app: AppModel,
    strings: Strings,
    domain: String,
    visible: Boolean,
    back: () -> Unit,
    close: () -> Unit,
    open: ((String) -> Unit)? = null,
) {
    val title = strings.t(if (open == null) "routes.title" else "routes.once")
    var persist by remember(domain) { mutableStateOf(false) }
    var saved by remember(domain) { mutableStateOf(app.store.spaceRoutes()) }
    val exact = saved.firstOrNull { it.domain == domain }
    val inherited = saved.filter { domain.endsWith("." + it.domain) }.maxByOrNull { it.domain.length }
    PanelSheet(visible, title, "space-routes", strings.sheetWords(title), close, onBack = back) {
        Column(verticalArrangement = Arrangement.spacedBy(Space.md)) {
            BayText(
                strings.t(if (open == null) "routes.hint" else "routes.reload", mapOf("domain" to domain)),
                Modifier.padding(horizontal = Space.lg), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED,
            )
            if (open != null) {
                RowGroup {
                    ActionRow(strings.t("routes.remember", mapOf("domain" to domain)), "route-remember", toggle = persist) {
                        persist = !persist
                    }
                }
            }
            RowGroup {
                if (open == null) {
                    val label = inherited?.let { strings.t("routes.inherit", mapOf("domain" to it.domain)) } ?: strings.t("routes.current")
                    ActionRow(label, "route-current", selected = exact == null) {
                        app.store.setSpaceRoute(domain, null)
                        back()
                    }
                }
                app.spaces.forEachIndexed { index, space ->
                    if (open == null || index != 0) RowDivider(afterIcon = false)
                    val name = spaceName(space, strings)
                    ActionRow(name, "route-space-${space.id}", selected = exact?.spaceId == space.id,
                        leading = { SpaceGlyph(space, name, 24.dp) }) {
                        if (open == null || persist) app.store.setSpaceRoute(domain, space.id)
                        if (open == null) back() else open(space.id)
                    }
                }
            }
            if (open == null && saved.isNotEmpty()) {
                RowGroup(strings.t("routes.saved")) {
                    saved.forEachIndexed { index, rule ->
                        if (index > 0) RowDivider(afterIcon = false)
                        ActionRow(
                            strings.t("routes.remove", mapOf("domain" to rule.domain)), "route-remove-${rule.domain}",
                            icon = BayIcon.DELETE, detail = app.spaces.firstOrNull { it.id == rule.spaceId }?.let { spaceName(it, strings) },
                        ) {
                            app.store.setSpaceRoute(rule.domain, null)
                            saved = app.store.spaceRoutes()
                        }
                    }
                }
            }
        }
    }
}
