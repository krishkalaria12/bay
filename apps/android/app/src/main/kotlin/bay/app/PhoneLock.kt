package bay.app

import android.app.Activity
import android.app.KeyguardManager
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal

/**
 * Asks for the fingerprint, face or screen lock and calls [then] once it's given. [open] is for what a phone without
 * any lock can't keep behind one: it goes ahead there.
 */
fun askPhoneLock(activity: Activity, title: String, subtitle: String? = null, open: Boolean = false, then: () -> Unit) {
    if (open && !activity.getSystemService(KeyguardManager::class.java).isDeviceSecure) return then()
    val builder = BiometricPrompt.Builder(activity).setTitle(title)
    if (subtitle != null) builder.setSubtitle(subtitle)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        builder.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
    } else {
        @Suppress("DEPRECATION")
        builder.setDeviceCredentialAllowed(true)
    }
    builder.build().authenticate(CancellationSignal(), activity.mainExecutor, object : BiometricPrompt.AuthenticationCallback() {
        override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) = then()
    })
}
