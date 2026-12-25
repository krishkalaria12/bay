package bay.app.browser

import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import bay.app.Strings
import bay.core.pageErrorNotice
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.PillButton
import bay.design.Space
import bay.design.TextVariant
import bay.design.Theme

private val BUTTON_WIDTH = 220.dp

/** After this long a failure is an old one, from while another tab showed: the connection may have come back since. */
private const val STALE_MS = 5_000L

/** The phone's own connection, by its default route: whether there is one, and whether it was seen to reach the internet. */
private data class Connection(val connected: Boolean, val reaches: Boolean)

/**
 * A page that failed to load: what happened in one sentence, and Try again in the lower third where the thumb is. One
 * that failed for want of a connection loads by itself once there is one again, or once its Wi-Fi was signed in to.
 */
@Composable
internal fun PageError(failure: PageFailure, strings: Strings, retry: () -> Unit, modifier: Modifier, signIn: () -> Unit) {
    val portal = needsNetworkSignIn(failure)
    val connection = rememberConnection()
    val notice = remember(failure, connection.connected) { pageErrorNotice(failure.message, connection.connected) }
    // Both stay true for this failure: what was missing is what its return is judged by.
    var offline by remember(failure) { mutableStateOf(false) }
    var lost by remember(failure) { mutableStateOf(false) }
    if (notice.offline || portal) offline = true
    if (!connection.reaches) lost = true
    LaunchedEffect(failure, connection.reaches) {
        if (loadsAgain(offline, lost, connection.reaches, System.currentTimeMillis() - failure.at)) retry()
    }
    BoxWithConstraints(
        modifier.fillMaxSize().background(Theme.colors.background).testTag("page-error")
            .navigationBarsPadding().padding(bottom = BarSize.height + BarSize.bottom),
    ) {
        val room = constraints.maxHeight
        Layout(
            modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = Space.xl),
            content = {
                Column(verticalArrangement = Arrangement.spacedBy(Space.md), horizontalAlignment = Alignment.CenterHorizontally) {
                    BayIconView(if (notice.offline) BayIcon.OFFLINE else BayIcon.ERROR, size = 40.dp, color = Theme.colors.muted)
                    BayText(
                        strings.t(if (portal) "pageError.portal.sentence" else notice.message),
                        Modifier.testTag("page-error-message").semantics { heading(); liveRegion = LiveRegionMode.Polite },
                        variant = TextVariant.HEADLINE, textAlign = TextAlign.Center,
                    )
                }
                Column(verticalArrangement = Arrangement.spacedBy(Space.md), horizontalAlignment = Alignment.CenterHorizontally) {
                    val shape = Modifier.widthIn(min = BUTTON_WIDTH).heightIn(min = BarSize.button)
                    if (portal) PillButton(strings.t("pageError.portal.settings"), shape.testTag("page-error-sign-in"), onClick = signIn)
                    PillButton(strings.t("pageError.tryAgain"), shape.testTag("page-error-retry"), onClick = retry)
                }
            },
        ) { (words, buttons), constraints ->
            val loose = constraints.copy(minWidth = 0, minHeight = 0)
            val said = words.measure(loose)
            val actions = buttons.measure(loose)
            val places = errorPlaces(room, said.height, actions.height, Space.xl.roundToPx())
            layout(constraints.maxWidth, places.height) {
                said.place((constraints.maxWidth - said.width) / 2, places.words)
                actions.place((constraints.maxWidth - actions.width) / 2, places.actions)
            }
        }
    }
}

internal data class ErrorPlaces(val words: Int, val actions: Int, val height: Int)

/** The buttons start the lower third and the words are centred over them; with large text all of it is as tall as it needs. */
internal fun errorPlaces(room: Int, words: Int, actions: Int, gap: Int): ErrorPlaces {
    val height = maxOf(room, words + actions + gap * 3)
    val top = maxOf(minOf(height * 2 / 3, height - actions - gap), words + gap * 2)
    return ErrorPlaces((top - words) / 2, top, height)
}

/**
 * Whether the page is tried again without being asked: only one that failed for want of a connection, once the
 * internet can be reached. It must have been out of reach since, or the failure be old, so that a page which fails
 * the same way on a working connection isn't loaded over and over.
 */
internal fun loadsAgain(offline: Boolean, lost: Boolean, reaches: Boolean, age: Long): Boolean = offline && reaches && (lost || age > STALE_MS)

/** Watched only while the failed page is on screen. */
@Composable
private fun rememberConnection(): Connection {
    val context = LocalContext.current
    val manager = remember(context) { context.getSystemService(ConnectivityManager::class.java) }
    fun read(caps: NetworkCapabilities?) = Connection(
        connected = caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == true,
        reaches = caps?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true,
    )
    var connection by remember(manager) { mutableStateOf(read(manager?.getNetworkCapabilities(manager.activeNetwork))) }
    DisposableEffect(manager) {
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) { connection = read(caps) }
            override fun onLost(network: Network) { connection = Connection(connected = false, reaches = false) }
        }
        val registered = runCatching { manager?.registerDefaultNetworkCallback(callback) }.isSuccess
        onDispose { if (registered) runCatching { manager?.unregisterNetworkCallback(callback) } }
    }
    return connection
}
