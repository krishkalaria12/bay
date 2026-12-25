package bay.app.browser

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import bay.app.Strings
import bay.core.SearchPin
import bay.design.BayIcon
import bay.design.BayText
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.pressFeedback

/** The space's pinned tabs over an empty field: one row that slides sideways, each a tap from the tab itself. */
@Composable
internal fun SearchPins(state: SearchState, strings: Strings, menu: HoldMenu, modifier: Modifier) {
    Column(modifier.fillMaxWidth().testTag("search-pins"), verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        BayText(strings.t("search.pins"), Modifier.padding(horizontal = Space.lg).semantics { heading() }, variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
        BoxWithConstraints {
            val width = SearchSheet.pinWidth(maxWidth - Space.md, state.pins.size)
            LazyRow(contentPadding = PaddingValues(horizontal = Space.md)) {
                itemsIndexed(state.pins, key = { _, pin -> pin.site.id }) { index, pin ->
                    PinTile(state, strings, menu, pin, Modifier.width(width).testTag("search-pin-$index"))
                }
            }
        }
    }
}

@Composable
private fun PinTile(state: SearchState, strings: Strings, menu: HoldMenu, pin: SearchPin, modifier: Modifier) {
    val offers = {
        listOfNotNull(
            // The pin's site in the tab showing, instead of going to its own.
            HoldItem("search-pin-here", strings.t("search.openHere"), BayIcon.LINK) { state.open(OpenTarget.Url(pin.site.url)) }.takeIf { state.opensHere },
            state.pinSites[pin.site.id]?.let { site -> HoldItem("search-pin-site", strings.t("search.thisSite"), BayIcon.SEARCH) { state.enter(site) } },
        )
    }
    Column(
        modifier.pressFeedback { state.browser.openSearchPin(pin.site) }.holdOffers(menu, offers)
            .clearAndSetSemantics {
                contentDescription = strings.t("search.pinnedTab", mapOf("name" to pin.name))
                role = Role.Button
                customActions = offers().asActions()
            },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        SiteIcon(state.browser.app, pin.site.url, SearchSheet.pinIcon)
        BayText(pin.name, Modifier.padding(horizontal = Space.xxs), variant = TextVariant.CAPTION, maxLines = 1)
    }
}
