package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.design.BayText
import bay.design.PanelSheet
import bay.design.PillButton
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.pressFeedback
import bay.design.style
import bay.engine.PageRequest

/**
 * A page's `alert`/`confirm`/`prompt`, the server's HTTP sign-in, a link to another app or a device permission, as one
 * sheet instead of Chromium's own dialogs. The page waits until this answers, so dismissing the sheet cancels the
 * dialog, as a dismissed browser dialog would.
 */
@Composable
fun PageRequestPanel(browser: BrowserModel, strings: Strings, visible: Boolean) {
    val current = browser.requests.shown?.request
    // The question stays written on the sheet while it slides away.
    var last by remember { mutableStateOf(current) }
    LaunchedEffect(current) { if (current != null) last = current }
    val request = current ?: last
    val host = request?.let { hostOf(it.url) }.orEmpty()
    val site = host.ifEmpty { strings.t("pageRequest.thisPage") }
    val asks = request?.kind == "permission"
    val title = if (asks) strings.t(permissionWish(request?.permission), mapOf("site" to site)) else site
    PanelSheet(
        visible && current != null, title, "page-request", strings.sheetWords(title), { browser.answerPageRequest(false) },
        // Who asks and what for is one sentence, which wraps rather than losing its end.
        header = if (!asks) null else ({
            BayText(title, Modifier.weight(1f).testTag("page-request-permission-message").semantics { heading() }, variant = TextVariant.HEADLINE)
        }),
    ) {
        if (request != null) androidx.compose.runtime.key(request.id) { RequestBody(browser, strings, request) }
    }
}

@Composable
private fun RequestBody(browser: BrowserModel, strings: Strings, request: PageRequest) {
    if (request.kind == "permission") {
        PermissionAnswers(strings) { browser.answerPageRequest(it) }
        return
    }
    var value by remember { mutableStateOf(request.defaultValue.orEmpty()) }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var save by remember { mutableStateOf(false) }
    val submit = {
        browser.answerPageRequest(
            true,
            value.takeIf { request.kind == "prompt" },
            username.takeIf { request.kind == "auth" },
            password.takeIf { request.kind == "auth" },
            save = request.kind == "auth" && save,
        )
    }
    Column(verticalArrangement = Arrangement.spacedBy(Space.sm)) {
        when (request.kind) {
            "auth" -> BayText(
                request.realm?.let { strings.t("pageRequest.auth.realm", mapOf("realm" to it)) } ?: strings.t("pageRequest.auth.site"),
                Modifier.testTag("page-request-realm"),
                variant = TextVariant.SUBHEAD,
                tone = TextTone.MUTED,
            )
            "external" -> {
                BayText(strings.t("pageRequest.external"), Modifier.testTag("page-request-external-message"))
                BayText(request.externalUrl.orEmpty(), Modifier.testTag("page-request-external"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, maxLines = 2)
            }
            else -> if (request.message.isNotEmpty()) BayText(request.message, Modifier.testTag("page-request-message"))
        }
        if (request.kind == "prompt") Field(value, { value = it }, strings.t("pageRequest.answer"), "page-request-input", onDone = submit)
        if (request.kind == "auth") {
            Field(username, { username = it }, strings.t("pageRequest.username"), "page-request-username", onDone = {})
            Field(password, { password = it }, strings.t("pageRequest.password"), "page-request-password", secret = true, onDone = submit)
            val host = hostOf(request.url).ifEmpty { strings.t("pageRequest.thisSite") }
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("page-request-save-password")
                    .toggleable(save, role = androidx.compose.ui.semantics.Role.Switch) { save = it },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Space.md),
            ) {
                BayText(strings.t("pageRequest.savePassword", mapOf("host" to host)), Modifier.weight(1f), variant = TextVariant.SUBHEAD)
                bay.design.BayToggle(save)
            }
        }
        Row(Modifier.fillMaxWidth().padding(top = Space.sm), horizontalArrangement = Arrangement.spacedBy(Space.sm, Alignment.End)) {
            if (request.kind != "alert") {
                PillButton(strings.t("pageRequest.cancel"), Modifier.testTag("page-request-cancel")) { browser.answerPageRequest(false) }
            }
            val ok = when (request.kind) {
                "auth" -> strings.t("pageRequest.signIn")
                "external" -> strings.t("pageRequest.open")
                else -> strings.t("pageRequest.ok")
            }
            val okLabel = if (request.kind == "external") strings.t("pageRequest.openElsewhere") else ok
            PillButton(ok, Modifier.testTag("page-request-ok").semantics { contentDescription = okLabel }, onClick = submit)
        }
        if (request.url.isNotEmpty()) {
            BayText(request.url, Modifier.padding(top = Space.xs).testTag("page-request-url"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED, maxLines = 1)
        }
    }
}

/** What a site asking for a device wants, in Bay's own words. */
internal fun permissionWish(permission: String?): String = when (permission) {
    "microphone" -> "pageRequest.wants.microphone"
    "location" -> "pageRequest.wants.location"
    "camera-microphone" -> "pageRequest.wants.cameraMicrophone"
    else -> "pageRequest.wants.camera"
}

/** From this text size on, the two answers no longer fit side by side. */
private const val STACKED_TEXT = 1.5f

/** Two answers of the same size and look, apart from each other, so that neither is picked by habit or by a slip. */
@Composable
private fun PermissionAnswers(strings: Strings, answer: (Boolean) -> Unit) {
    val refuse: @Composable (Modifier) -> Unit = { AnswerButton(strings.t("pageRequest.dontAllow"), "page-request-cancel", it) { answer(false) } }
    val allow: @Composable (Modifier) -> Unit = { AnswerButton(strings.t("pageRequest.allow"), "page-request-ok", it) { answer(true) } }
    if (LocalDensity.current.fontScale >= STACKED_TEXT) {
        Column(Modifier.padding(top = Space.sm), verticalArrangement = Arrangement.spacedBy(Space.md)) {
            allow(Modifier.fillMaxWidth())
            refuse(Modifier.fillMaxWidth())
        }
    } else {
        Row(Modifier.padding(top = Space.sm), horizontalArrangement = Arrangement.spacedBy(Space.md)) {
            refuse(Modifier.weight(1f))
            allow(Modifier.weight(1f))
        }
    }
}

@Composable
private fun AnswerButton(label: String, testID: String, modifier: Modifier, onClick: () -> Unit) {
    Box(
        modifier.testTag(testID).pressFeedback(onClick = onClick).heightIn(min = 52.dp)
            .background(Theme.colors.fill, CircleShape).padding(horizontal = Space.md, vertical = Space.sm),
        contentAlignment = Alignment.Center,
    ) { BayText(label, weight = FontWeight.SemiBold, textAlign = TextAlign.Center) }
}

@Composable
private fun Field(value: String, onChange: (String) -> Unit, label: String, testID: String, secret: Boolean = false, onDone: () -> Unit) {
    val colors = Theme.colors
    Box(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).background(colors.fill, CircleShape).padding(horizontal = Space.lg),
        contentAlignment = Alignment.CenterStart,
    ) {
        BasicTextField(
            value,
            onChange,
            Modifier.fillMaxWidth().testTag(testID).semantics { contentDescription = label },
            singleLine = true,
            textStyle = TextVariant.BODY.style(color = colors.foreground),
            cursorBrush = SolidColor(colors.accent),
            visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
            keyboardOptions = KeyboardOptions(
                autoCorrectEnabled = false,
                keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text,
                imeAction = ImeAction.Done,
            ),
            keyboardActions = KeyboardActions(onDone = { onDone() }),
            decorationBox = { inner ->
                Box {
                    if (value.isEmpty()) BayText(label, tone = TextTone.MUTED)
                    inner()
                }
            },
        )
    }
}
