package bay.app.browser

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserAction
import bay.core.networkSignIn

/** Observe only while the failed page is visible. The default route matters, not a nearby
 * Wi-Fi network while browsing over cellular. Never request a network or a validation check. */
@Composable
internal fun needsNetworkSignIn(failure: PageFailure): Boolean {
    if (failure.code == "HTTP_511") return networkSignIn(failure.url, failure.code, false)
    if (!networkSignIn(failure.url, failure.code, true)) return false
    val context = LocalContext.current
    var captive by remember(failure) { mutableStateOf(false) }
    DisposableEffect(context, failure) {
        val manager = context.getSystemService(ConnectivityManager::class.java)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) { captive = false }
            override fun onLost(network: Network) { captive = false }
            override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
                captive = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) &&
                    caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL) &&
                    !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
            }
        }
        val registered = manager != null && runCatching { manager.registerDefaultNetworkCallback(callback) }.isSuccess
        onDispose {
            if (registered) runCatching { manager?.unregisterNetworkCallback(callback) }
        }
    }
    return captive
}

/** The sign-in intent requires a system-issued CaptivePortal token. Let Wi-Fi settings
 * launch it for the selected network. Never hand a failing address to another app. */
internal fun BrowserModel.openNetworkSettings(context: Context, strings: Strings) {
    val opened = listOf(Settings.ACTION_WIFI_SETTINGS, Settings.Panel.ACTION_INTERNET_CONNECTIVITY)
        .any { action -> runCatching { context.startActivity(Intent(action)) }.isSuccess }
    if (!opened) showToast(strings.t("pageError.portal.help"))
    else if (activeTab?.private == false) app.telemetry.browserAction(BrowserAction.NETWORK_SIGN_IN, AppModel.now())
}
