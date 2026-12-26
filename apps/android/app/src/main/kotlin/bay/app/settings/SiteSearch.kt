package bay.app.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import bay.design.ActionRow
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.style

/** Local shortcuts for this space. Keep the actual destination visible alongside the publisher's label. */
@Composable
internal fun SiteSearchSettings(settings: SettingsModel) {
    val app = settings.app
    val strings = settings.strings
    var sites by remember(app.activeSpaceId) { mutableStateOf(app.store.discoveredSites()) }
    var editing by remember(app.activeSpaceId) { mutableStateOf<String?>(null) }
    var name by remember { mutableStateOf("") }
    var invalid by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf(false) }
    fun reload() {
        sites = app.store.discoveredSites()
        editing = null
    }
    val tiles = sites.map<_, @Composable (Int, Int) -> Unit> { site ->
        { index, count ->
            TileBox(index, count) {
                Column {
                    ActionRow(site.name, "settings-site-${site.host}", detail = site.host, choice = editing != site.host) {
                        editing = if (editing == site.host) null else site.host
                        name = site.name
                        invalid = false
                        removing = false
                    }
                    if (editing == site.host) {
                        BasicTextField(
                            name,
                            { name = it; invalid = false },
                            Modifier.fillMaxWidth().padding(horizontal = Space.lg).background(Theme.colors.fill, RoundedCornerShape(Radius.control)).padding(Space.md)
                                .testTag("settings-site-name").semantics { contentDescription = strings.t("siteSearch.name") },
                            singleLine = true,
                            textStyle = TextVariant.BODY.style(color = Theme.colors.foreground),
                            cursorBrush = SolidColor(Theme.colors.accent),
                        )
                        if (invalid) SmallPrint(strings.t("siteSearch.invalid"), tone = TextTone.DANGER)
                        ActionRow(strings.t("siteSearch.rename"), "settings-site-save", enabled = name != site.name) {
                            if (app.store.renameSite(site.host, name)) reload() else invalid = true
                        }
                        ActionRow(strings.t(if (removing) "siteSearch.confirm" else "siteSearch.remove"), "settings-site-remove", destructive = true) {
                            if (removing) {
                                app.store.removeSite(site.host)
                                reload()
                            } else {
                                removing = true
                            }
                        }
                        ActionRow(strings.t("siteSearch.cancel"), "settings-site-cancel") { editing = null }
                    }
                }
            }
        }
    }
    SettingsGroup(footer = strings.t("siteSearch.detail"), tiles = tiles)
}
