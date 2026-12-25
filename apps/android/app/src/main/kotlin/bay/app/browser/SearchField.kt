package bay.app.browser

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.Strings
import bay.core.SearchScope
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.style

/** A site's chip colours: its own colour, and black or white on it, whichever reads. */
private class ScopeColors(val fill: Color) {
    /** A light colour (Wikipedia's white) needs an edge to show on a light sheet; past 0.4 black text reads better. */
    val light = fill.luminance() > 0.4f
    val ink = if (light) Color.Black else Color.White

    companion object {
        fun of(hex: String?): ScopeColors? {
            if (hex == null || hex.length != 7 || !hex.startsWith("#")) return null
            val value = hex.drop(1).toLongOrNull(16) ?: return null
            return ScopeColors(Color(0xFF000000 or value))
        }
    }
}

/** How strong a site's colour is in the field: in full as its chip arrives, then a light wash of it. */
private const val SITE_FLASH = 0.85f
private const val SITE_WASH = 0.2f

/**
 * Search's field: the chip of the site it searches or an icon, the words with their completion, and at its end clear,
 * voice and the glasses.
 */
@Composable
internal fun SearchField(state: SearchState, strings: Strings, paint: BarPaint, completion: String, onDismiss: () -> Unit, modifier: Modifier) {
    val app = state.browser.app
    val site = state.site
    val colors = ScopeColors.of(site?.color)
    val fill by animateColorAsState(
        colors?.fill?.copy(alpha = if (state.flash) SITE_FLASH else SITE_WASH) ?: paint.fill,
        tween(if (state.flash) 0 else 600, delayMillis = if (state.flash) 0 else 250),
        label = "field",
    )
    Row(modifier.fillMaxWidth().height(BarSize.button).background(fill, CircleShape), verticalAlignment = Alignment.CenterVertically) {
        AnimatedVisibility(site != null, enter = scaleIn(initialScale = 0.6f) + fadeIn(), exit = scaleOut(targetScale = 0.6f) + fadeOut()) {
            site?.let { Chip(app, strings, it, colors, paint, state::leaveSite) }
        }
        // Where the bar's address has it, so the pill's icon stays in place as it grows.
        if (site == null) Box(Modifier.padding(start = Space.md).size(IconSize.row), contentAlignment = Alignment.Center) { FieldIcon(state, paint) }
        FieldInput(state, strings, paint, completion, onDismiss, Modifier.weight(1f).padding(start = Space.sm))
        // Clears the words first, then the chip.
        if (state.text.isNotEmpty() || site != null) {
            FieldButton("clear-address", strings.t("search.clear"), BayIcon.CLOSE, paint.muted, IconSize.row) {
                if (state.text.isEmpty()) state.leaveSite() else state.fill("")
            }
        }
        FieldButton(
            "voice-search", strings.t(if (state.listening) "search.listening" else "search.voice"), BayIcon.MIC,
            if (state.listening) paint.ink else paint.muted, IconSize.control, onClick = state::listen,
        )
        FieldButton(
            "private-toggle", strings.t("search.private"), BayIcon.PRIVATE, if (state.privately) paint.ink else paint.muted, IconSize.control,
            selected = state.privately, onClick = state::togglePrivate,
        )
    }
}

/** The page's own icon while its address is untouched, as the bar shows it; then what a search has. */
@Composable
private fun FieldIcon(state: SearchState, paint: BarPaint) {
    val url = state.session.address
    if (!state.untouched) return BayIconView(BayIcon.SEARCH, size = IconSize.row, color = paint.muted)
    val app = state.browser.app
    AddressIcon(app, rememberBarAddress(app, url, state.privately), url, paint)
}

/** Where going somewhere from here ends up: this tab, a new one, or a private one. */
private fun placeholder(state: SearchState, strings: Strings): String {
    val site = state.site
    return when {
        site != null -> strings.t("search.withEngine", mapOf("engine" to site.name))
        state.session.address.isNotEmpty() -> strings.t("search.placeholder")
        state.privately -> strings.t("search.inPrivateTab")
        state.session.inNewTab -> strings.t("search.inNewTab")
        else -> strings.t("search.placeholder")
    }
}

@Composable
private fun FieldInput(state: SearchState, strings: Strings, paint: BarPaint, completion: String, onDismiss: () -> Unit, modifier: Modifier) {
    val style = TextVariant.HEADLINE.style(FontWeight.Normal, paint.ink)
    val hint = placeholder(state, strings)
    val completed = Theme.colors.accent.copy(alpha = 0.22f)
    BasicTextField(
        state = state.field,
        lineLimits = TextFieldLineLimits.SingleLine,
        textStyle = style,
        cursorBrush = SolidColor(Theme.colors.accent),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
        onKeyboardAction = { state.go() },
        modifier = modifier.focusRequester(state.focus).testTag("address-input").onPreviewKeyEvent { state.key(it, onDismiss) }.semantics { contentDescription = hint },
        decorator = { inner ->
            Box(contentAlignment = Alignment.CenterStart) {
                if (state.text.isEmpty()) BayText(hint, variant = TextVariant.HEADLINE, weight = FontWeight.Normal, color = paint.muted, maxLines = 1)
                if (completion.isNotEmpty()) {
                    val words = buildAnnotatedString {
                        withStyle(SpanStyle(color = Color.Transparent)) { append(state.text) }
                        withStyle(SpanStyle(background = completed)) { append(completion) }
                    }
                    BasicText(words, Modifier.testTag("address-completion"), style = style, maxLines = 1)
                }
                inner()
            }
        },
    )
}

/** The arrows go over the lines, Escape closes search, and a backspace in an empty field gives the chip back. */
private fun SearchState.key(event: KeyEvent, onDismiss: () -> Unit): Boolean {
    if (event.type != KeyEventType.KeyDown) return false
    when (event.key) {
        Key.DirectionUp -> pick(up = true)
        Key.DirectionDown -> pick(up = false)
        Key.Escape -> onDismiss()
        Key.Backspace -> if (site != null && text.isEmpty()) leaveSite() else return false
        else -> return false
    }
    return true
}

/** The site's chip at the field's start; tapping it goes back to searching everything. */
@Composable
private fun Chip(app: AppModel, strings: Strings, site: SearchScope, colors: ScopeColors?, paint: BarPaint, leave: () -> Unit) {
    Row(
        Modifier.padding(start = Space.sm)
            .height(32.dp)
            .background(colors?.fill ?: paint.surface, CircleShape)
            .border(1.dp, Color.Black.copy(alpha = if (colors?.light != false) 0.1f else 0f), CircleShape)
            .testTag("scope-chip")
            .semantics(mergeDescendants = true) { contentDescription = strings.t("search.leaveSite", mapOf("name" to site.name)); role = Role.Button }
            .clickable(remember { MutableInteractionSource() }, null, onClick = leave)
            .padding(start = Space.sm, end = Space.md),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        SiteIcon(app, site.home, size = IconSize.small, bare = true)
        BayText(site.name, variant = TextVariant.SUBHEAD, weight = FontWeight.SemiBold, color = colors?.ink ?: paint.ink, maxLines = 1)
    }
}

/** A button in the field or a row, as big as Android's smallest touch target whatever its icon. */
@Composable
internal fun FieldButton(id: String, label: String, icon: BayIcon, color: Color, size: Dp, selected: Boolean = false, onClick: () -> Unit) {
    Box(
        Modifier.size(BarSize.target).testTag(id)
            .semantics { contentDescription = label; this.selected = selected }
            .clickable(remember { MutableInteractionSource() }, null, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) { BayIconView(icon, size = size, color = color) }
}
