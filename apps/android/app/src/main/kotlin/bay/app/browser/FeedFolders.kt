package bay.app.browser

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.repeatOnLifecycle
import bay.app.AppModel
import bay.app.Strings
import bay.core.FeedFolder
import bay.core.FeedRequest
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.IconSize
import bay.design.Radius
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme
import bay.design.overWallpaper
import bay.design.pressFeedback
import bay.design.style
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.CookieHandler
import java.net.URL
import javax.net.ssl.HttpsURLConnection
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.runtime.saveable.rememberSaveable
import bay.design.BarSize

// Use a fresh, uncredentialed connection, separate from Chromium's profiles.
// Never follow a redirect or buffer a response past the limit, including gzip.
private suspend fun fetchFeed(request: FeedRequest): ByteArray? = withContext(Dispatchers.IO) {
    if (CookieHandler.getDefault() != null) return@withContext null
    try {
        val connection = URL(request.url).openConnection() as? HttpsURLConnection ?: return@withContext null
        suspendCancellableCoroutine { continuation ->
            continuation.invokeOnCancellation { connection.disconnect() }
            try {
                connection.instanceFollowRedirects = false
                connection.useCaches = false
                connection.connectTimeout = 10_000
                connection.readTimeout = 10_000
                connection.setRequestProperty("Accept", "application/rss+xml, application/atom+xml, application/xml, text/xml")
                val limit = request.maxBytes.toInt()
                val data = if (continuation.isActive && connection.responseCode == 200 && connection.contentLengthLong <= limit) {
                    connection.inputStream.use { stream ->
                        val buffer = ByteArray(8192)
                        val out = ByteArrayOutputStream()
                        while (continuation.isActive) {
                            val n = stream.read(buffer)
                            if (n < 0) return@use out.toByteArray()
                            if (n > limit - out.size()) break
                            out.write(buffer, 0, n)
                        }
                        null
                    }
                } else null
                continuation.resume(data)
            } finally {
                connection.disconnect()
            }
        }
    } catch (_: IOException) {
        null
    }
}

/** A space's live folders, and whether another is being added. */
internal class FeedList(private val app: AppModel, private val space: String) {
    var folders by mutableStateOf(app.store.feedFolders(space))
        private set
    var adding by mutableStateOf(false)
    val shown get() = adding || folders.isNotEmpty()

    fun reload() {
        folders = app.store.feedFolders(space)
    }

    /** Whether there was a feed to follow at `address`. */
    fun subscribe(address: String): Boolean {
        if (app.store.subscribeFeed(space, address, AppModel.now()) == null) return false
        app.telemetry.feedSubscribed(AppModel.now())
        adding = false
        reload()
        return true
    }
}

/** The space's live folders, under their name with a + for another. It's there only once there is one, or one is being added. */
@Composable
internal fun FeedFolders(browser: BrowserModel, strings: Strings, feeds: FeedList) {
    val colors = Theme.colors
    var address by remember(feeds.adding) { mutableStateOf("") }
    var invalid by remember(feeds.adding) { mutableStateOf(false) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(feeds.adding) { if (feeds.adding) focus.requestFocus() }
    fun subscribe() {
        invalid = !feeds.subscribe(address)
    }

    Column(verticalArrangement = Arrangement.spacedBy(Space.xs)) {
        Row(
            Modifier.fillMaxWidth().heightIn(min = BarSize.target).testTag("feeds-add-here")
                .pressFeedback { feeds.adding = !feeds.adding }
                .clearAndSetSemantics { role = Role.Button; contentDescription = strings.t(if (feeds.adding) "tabs.cancel" else "feeds.subscribe") }
                .padding(horizontal = Space.sm),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BayText(strings.t("feeds.title"), Modifier.weight(1f), variant = TextVariant.FOOTNOTE, weight = FontWeight.Medium, color = colors.overWallpaper)
            BayIconView(if (feeds.adding) BayIcon.CLOSE else BayIcon.ADD, size = IconSize.inline, color = colors.muted)
        }
        if (feeds.adding) {
            Box(
                Modifier.fillMaxWidth().heightIn(min = 44.dp).background(colors.fill, RoundedCornerShape(Radius.control))
                    .padding(horizontal = Space.sm),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (address.isEmpty()) BayText(strings.t("feeds.address"), variant = TextVariant.CALLOUT, color = colors.muted)
                BasicTextField(
                    address, { address = it },
                    Modifier.fillMaxWidth().focusRequester(focus).testTag("feeds-address").semantics { contentDescription = strings.t("feeds.address") },
                    textStyle = TextVariant.CALLOUT.style(color = colors.foreground),
                    cursorBrush = SolidColor(colors.accent), singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { subscribe() }),
                )
            }
            if (invalid) BayText(strings.t("feeds.invalid"), variant = TextVariant.FOOTNOTE, color = colors.danger)
            BayText(strings.t("feeds.subscribe"), Modifier.testTag("feeds-subscribe").pressFeedback { subscribe() }.padding(Space.md), variant = TextVariant.CALLOUT, color = colors.accent)
        }
        feeds.folders.forEach { folder -> key(folder.id) { FeedRow(browser, strings, folder, feeds::reload) } }
    }
}

@Composable
private fun FeedRow(browser: BrowserModel, strings: Strings, folder: FeedFolder, reload: () -> Unit) {
    val app = browser.app
    val id = folder.id
    val colors = Theme.colors
    var expanded by rememberSaveable { mutableStateOf(false) }
    var menu by remember { mutableStateOf(false) }
    var refreshing by remember { mutableStateOf(false) }
    var retry by remember { mutableIntStateOf(0) }
    var handled by remember { mutableIntStateOf(0) }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    LaunchedEffect(lifecycle, folder.paused, retry) {
        if (folder.paused) return@LaunchedEffect
        lifecycle.repeatOnLifecycle(Lifecycle.State.RESUMED) {
            while (isActive) {
                val request = app.store.startFeed(id, AppModel.now(), retry != handled)
                handled = retry
                if (request != null) {
                    refreshing = true
                    var data: ByteArray? = null
                    try {
                        data = withTimeoutOrNull(20_000) { fetchFeed(request) }
                    } finally {
                        withContext(NonCancellable + Dispatchers.IO) {
                            app.store.finishFeed(request, data, AppModel.now())
                        }
                        refreshing = false
                    }
                    reload()
                }
                delay(30_000)
            }
        }
    }

    val unread = folder.entries.count { it.unread }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Row(
            Modifier.weight(1f).heightIn(min = 44.dp).testTag("feed-$id")
                .pressFeedback { expanded = !expanded }
                .clearAndSetSemantics {
                    role = Role.Button
                    contentDescription = strings.t("pin.count", mapOf("name" to folder.name, "count" to unread.toString()))
                },
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.sm),
        ) {
            BayIconView(BayIcon.FOLDER, size = IconSize.small)
            BayText(folder.name, Modifier.weight(1f), variant = TextVariant.CALLOUT, weight = FontWeight.Medium, maxLines = 2)
            if (unread > 0) BayText(unread.toString(), variant = TextVariant.CAPTION, color = colors.accent)
            BayIconView(BayIcon.CHEVRON, Modifier.graphicsLayer { rotationZ = if (expanded) 90f else 0f }, size = IconSize.inline)
        }
        Box(
            Modifier.size(44.dp).testTag("feed-menu-$id").pressFeedback { menu = true }
                .clearAndSetSemantics { role = Role.Button; contentDescription = strings.t("bar.more") },
            contentAlignment = Alignment.Center,
        ) {
            BayIconView(BayIcon.MORE, size = IconSize.small)
            if (menu) HoldMenu(onDismiss = { menu = false }) {
                if (!folder.paused && !refreshing) FeedChoice(strings.t("pageMenu.reload"), "feed-refresh-$id") {
                    menu = false
                    retry++
                }
                FeedChoice(strings.t(if (folder.paused) "settings.paused.resume" else "player.pause"), "feed-pause-$id") {
                    menu = false
                    app.store.setFeedPaused(id, !folder.paused)
                    reload()
                }
                FeedChoice(strings.t("feeds.remove"), "feed-remove-$id", destructive = true) {
                    menu = false
                    app.store.removeFeed(id)
                    reload()
                }
            }
        }
    }
    val status = when {
        folder.paused -> "player.paused"
        refreshing -> "tabLife.loading"
        folder.failed -> "feeds.failed"
        expanded && folder.entries.isEmpty() -> "folder.empty"
        else -> null
    }
    if (status != null) BayText(strings.t(status), variant = TextVariant.FOOTNOTE, color = colors.overWallpaper)
    if (expanded) folder.entries.forEach { entry ->
        val saved = app.pins.any { it.url == entry.url }
        Row(Modifier.padding(start = Space.lg), verticalAlignment = Alignment.CenterVertically) {
            BayText(
                entry.title, Modifier.weight(1f).testTag("feed-open-$id-${entry.id}").pressFeedback {
                    app.store.readFeedEntry(id, entry.id)
                    browser.openListed(entry.url)
                }.padding(vertical = Space.md),
                variant = TextVariant.CALLOUT, weight = if (entry.unread) FontWeight.SemiBold else FontWeight.Normal, maxLines = 3,
            )
            Box(
                Modifier.size(44.dp).testTag("feed-save-$id-${entry.id}")
                    .pressFeedback(enabled = !saved) { app.store.pinFeedEntry(id, entry.id) }
                    .clearAndSetSemantics { role = Role.Button; contentDescription = strings.t(if (saved) "pin.pinned" else "pin.pinAs") },
                contentAlignment = Alignment.Center,
            ) { BayIconView(if (saved) BayIcon.CHECK else BayIcon.PIN, size = IconSize.small) }
        }
    }
}

@Composable
private fun FeedChoice(label: String, tag: String, destructive: Boolean = false, action: () -> Unit) {
    BayText(
        label, Modifier.fillMaxWidth().heightIn(min = 44.dp).testTag(tag).pressFeedback(onClick = action)
            .padding(horizontal = Space.lg, vertical = Space.md),
        color = if (destructive) Theme.colors.danger else Theme.colors.foreground,
    )
}
