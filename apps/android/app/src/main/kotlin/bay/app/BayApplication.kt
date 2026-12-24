package bay.app

import android.app.ActivityManager
import android.app.Application
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import bay.core.CrashLog
import bay.core.CrashReport
import bay.core.PhoneDiagnostic
import bay.core.PhoneFault
import bay.core.PhoneTelemetry
import bay.core.SettingsPlatform
import bay.engine.Engine
import org.bay.engine.BayEngineApplication

/**
 * Starts Bay's Chromium. The engine's renderer and GPU processes run this class too, and none of the app starts in
 * them: `appProcess` is false there.
 */
class BayApplication : Application() {
    private var appProcess = true

    /** The crashes Bay kept, for Settings › Report a problem: made on first use (by a crash or by the app). */
    val crashLog: CrashLog by lazy { CrashLog(filesDir.absolutePath) }

    val telemetry: PhoneTelemetry by lazy {
        PhoneTelemetry(
            filesDir.absolutePath, SettingsPlatform.ANDROID,
            packageManager.getPackageInfo(packageName, 0).versionName.orEmpty(),
            Build.VERSION.RELEASE, packageName == "in.krishkalaria.bay.mobile", System.currentTimeMillis(),
        )
    }

    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(base)
        appProcess = BayEngineApplication.attachBaseContext(this)
        if (appProcess) Engine.nameChromium(this)
    }

    override fun onCreate() {
        super.onCreate()
        if (!appProcess) return
        keepCrashes()
        BayEngineApplication.onCreate(this)
        if (Build.VERSION.SDK_INT >= 30 && telemetry.sharing()) {
            // This can query the system process. It must not block the first Activity.
            kotlin.concurrent.thread(name = "Bay exit reports") {
                val history = runCatching {
                    getSystemService(ActivityManager::class.java)?.getHistoricalProcessExitReasons(packageName, 0, 25)
                }.getOrNull() ?: return@thread
                val reports = history.mapNotNull { exit ->
                    if (exit.processName != packageName) return@mapNotNull null
                    val fault = when (exit.reason) {
                        ApplicationExitInfo.REASON_ANR -> PhoneFault.ANDROID_ANR
                        ApplicationExitInfo.REASON_LOW_MEMORY -> PhoneFault.ANDROID_LOW_MEMORY
                        ApplicationExitInfo.REASON_CRASH_NATIVE -> PhoneFault.ANDROID_NATIVE_CRASH
                        // Java exceptions already go through the uncaught handler.
                        else -> return@mapNotNull null
                    }
                    PhoneDiagnostic(fault, exit.timestamp, exit.timestamp, null)
                }
                telemetry.diagnostics(reports, System.currentTimeMillis())
            }
        }
    }

    /** Keeps a copy of what nothing caught, then lets the system's handler end the app as it would have. */
    private fun keepCrashes() {
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, throwable ->
            runCatching { crashLog.record(CrashReport(System.currentTimeMillis(), throwable.toString(), throwable.stackTraceToString())) }
            runCatching {
                val at = System.currentTimeMillis()
                telemetry.diagnostics(listOf(PhoneDiagnostic(PhoneFault.ANDROID_UNCAUGHT, at, at, null)), at)
            }
            previous?.uncaughtException(thread, throwable)
        }
    }
}
