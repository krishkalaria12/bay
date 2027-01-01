package bay.engine

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.net.Uri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import bay.core.DownloadEvent
import java.lang.ref.WeakReference
import kotlin.coroutines.resume
import kotlin.coroutines.resumeWithException
import kotlin.coroutines.suspendCoroutine
import org.chromium.base.ApkInfo

/**
 * What every page view shares: content blocking, private browsing, spaces' website data, downloads, media controls,
 * voice search and saved images. Call from the main thread.
 */
object Engine {
  private var hostRef: WeakReference<EngineHost>? = null
  private val flushSessions = LifecycleEventObserver { _, event ->
    if (event == Lifecycle.Event.ON_STOP) BayEngineTabStates.flush()
  }

  /** The activity the engine starts pickers, intents and permission requests from. The activity sets it in onCreate. */
  var host: EngineHost?
    get() = hostRef?.get()
    set(value) {
      (hostRef?.get()?.currentActivity as? LifecycleOwner)?.lifecycle?.removeObserver(flushSessions)
      hostRef = value?.let(::WeakReference)
      (value?.currentActivity as? LifecycleOwner)?.lifecycle?.addObserver(flushSessions)
    }

  /**
   * Tells the engine which Chromium it is. Since 158, Chromium on Android takes its version from the app's
   * versionName, as Chrome's is the same number: left alone, pages were told Bay is Chrome 1, and reCAPTCHA and others
   * turned it away as too old. Call it in the app's own process, from Application.attachBaseContext: ApkInfo reads
   * this once, and passes it on to the engine's other processes.
   */
  fun nameChromium(context: Context) {
    val bay = context.packageManager.getPackageInfo(context.packageName, 0)
    // A new one: the system hands every caller the same PackageInfo, and Bay's own version is read from it.
    ApkInfo.setBrowserPackageInfo(PackageInfo().apply {
      packageName = bay.packageName
      longVersionCode = bay.longVersionCode
      versionName = BuildConfig.CHROMIUM_VERSION
      applicationInfo = context.applicationInfo
    })
  }

  /** `downloads` hears each download's progress (for the store); `media` what the system's media controls asked for. */
  fun start(downloads: (DownloadEvent) -> Unit, media: (MediaControl) -> Unit) {
    BayDownloads.emit = downloads
    BayMedia.emit = { action -> MediaControl.entries.firstOrNull { it.action == action }?.let(media) }
  }

  /** Hands an activity result to the file chooser or voice search, whichever asked. */
  fun deliverActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    val payload = OnActivityResultPayload(requestCode, resultCode, data)
    if (!BayFileChooser.deliver(payload)) BayVoice.deliver(payload)
  }

  // Content blocking

  /**
   * Blocks with filter list files (`file://` URIs, EasyList syntax), or stops blocking with null. Each list's group
   * (`ads`, `trackers`, `cookies`, or `shared`) lets a site turn a group off. The engine reads the files itself.
   */
  suspend fun setContentBlocking(context: Context, lists: List<String>?, version: String, groups: List<String>? = null) {
    suspendCoroutine { continuation ->
      BayEngineBackend.setContentBlocking(lists, groups, version, context.applicationContext) { result ->
        result.fold({ continuation.resume(Unit) }, { continuation.resumeWithException(it) })
      }
    }
  }

  /** Sites (hosts, matching their subdomains) where blocking is paused. */
  fun setBlockingPausedHosts(hosts: List<String>) = BayEngineBackend.setBlockingPausedHosts(hosts)

  /** The groups each site turns off, as `{ host: [group] }` JSON. */
  fun setSiteBlocking(json: String) = BayEngineBackend.setSiteBlocking(json)

  /** The tracking-parameter table (`@bay/core`'s `TRACKING_PARAMS` as JSON) stripped from main-frame navigations. */
  fun setTrackingParameters(json: String) = BayEngineBackend.setTrackingParameters(json)

  // Sessions and data

  /** Whether the app has private tabs, mounted or not: the private session lasts while this is true. */
  fun setPrivateSessionActive(active: Boolean) = BayEngineBackend.setPrivateSessionActive(active)

  /** Clears cookies, storage, cache, snapshots and saved tab states in every space's profile. Close page views first. */
  suspend fun clearData(context: Context, profiles: List<String>) {
    suspendCoroutine { continuation ->
      BayEngineBackend.clearWebsiteData(context, profiles) { error ->
        if (error != null) {
          continuation.resumeWithException(EngineException(error.code, error.message, error.cause))
          return@clearWebsiteData
        }
        try {
          BayEngineSnapshots.clear(context)
          BayEngineTabStates.clear(context, continuation::resumeWith)
        } catch (failure: Exception) {
          continuation.resumeWithException(failure)
        }
      }
    }
  }

  /** Deletes a space's website data, as deleting the space does. */
  suspend fun deleteProfile(context: Context, profile: String) {
    suspendCoroutine { continuation -> BayEngineBackend.deleteProfile(context, profile) { continuation.resume(Unit) } }
  }

  /** Deletes snapshots that aren't in `keep` (file URIs). Recent files stay: their tab may not have been told yet. */
  fun pruneSnapshots(context: Context, keep: List<String>) {
    val names = keep.mapNotNullTo(HashSet()) { Uri.parse(it).lastPathSegment }
    val cutoff = System.currentTimeMillis() - 30_000
    BayEngineSnapshots.directory(context).listFiles()?.forEach { file ->
      if (file.name !in names && file.lastModified() < cutoff) file.delete()
    }
  }

  /** Deletes saved tab states whose tab ids aren't in `keep`. */
  fun pruneTabStates(context: Context, keep: List<String>) = BayEngineTabStates.prune(context, keep)

  /** A tab moved to another Space must open its URL in the new profile, even if it was asleep. */
  fun discardTabState(context: Context, key: String) = BayEngineTabStates.discard(context, key)

  // Downloads, images, media and voice

  /** Resolve a known GET before Chromium accepts the new target. */
  var checkDownload: ((String, String, Boolean, (Boolean) -> Unit) -> Unit)? = null

  /** Opens a finished download in the app that shows its type. */
  suspend fun openDownload(context: Context, reference: String) {
    answer<Any?> { BayDownloads.open(context, reference, it) }
  }

  fun cancelDownload(id: String) = BayDownloader.cancel(id)

  /** Saves a web image through the page on screen (with its cookies), shown by Bay's downloader. */
  suspend fun saveImage(context: Context, url: String, profile: String, isPrivate: Boolean) {
    answer<Any?> { BayEngineBackend.saveImage(context, url, profile, isPrivate, it) }
  }

  /** Posts what's playing to the media notification, or clears it with a null title. */
  fun setMediaSession(context: Context, title: String?, site: String, playing: Boolean) {
    if (title == null) BayMedia.clear() else BayMedia.update(context, title, site, playing)
  }

  /** Listens once through the system's recogniser and answers with what was said, or null. */
  suspend fun listen(): String? = answer<Any?> { BayVoice.listen(host?.currentActivity, it) } as? String

  private suspend fun <T> answer(call: (Promise) -> Unit): T = suspendCoroutine { call(it.asPromise()) }
}

/** What the system's media controls asked for. */
enum class MediaControl(val action: String) {
  TOGGLE("toggle"),
  STOP("stop"),
  SKIP_FORWARD("skip-forward"),
  SKIP_BACKWARD("skip-backward"),
}

class EngineException(val code: String, message: String, cause: Throwable? = null) : Exception(message, cause)
