package bay.engine

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.IBinder

/** A non-private page's media controls, with a foreground service when Android permits it. */
object BayMedia {
  var emit: ((String) -> Unit)? = null
  private var fallback: MediaControls? = null
  internal var title = ""
  internal var site = ""
  internal var playing = false
  internal var service: BayMediaService? = null

  fun update(context: Context, title: String, site: String, playing: Boolean) {
    this.title = title
    this.site = site
    this.playing = playing
    val running = service
    if (running != null) {
      running.refresh()
    } else if (fallback != null) {
      fallback?.notifyPlaying()
    } else if (playing) {
      start(context.applicationContext)
    }
  }

  private fun start(context: Context) {
    try {
      context.startForegroundService(Intent(context, BayMediaService::class.java))
    } catch (_: IllegalStateException) {
      // A playlist can resume while Bay is in the background. Keep the controls available
      // and try again from a user-initiated media session callback.
      if (fallback == null) fallback = MediaControls(context) { action ->
        if (action != ACTION_STOP) start(context)
        control(action)
      }
      fallback?.notifyPlaying()
    }
  }

  internal fun releaseFallback() {
    fallback?.dismiss()
    fallback = null
  }

  fun clear() {
    releaseFallback()
    service?.finish()
  }
}

class BayMediaService : Service() {
  private lateinit var controls: MediaControls

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    BayMedia.releaseFallback()
    BayMedia.service = this
    controls = MediaControls(this, ::control)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    // Foreground first: the system stops a service started in the foreground that doesn't say so in time.
    refresh()
    intent?.action?.let(::control)
    return START_NOT_STICKY
  }

  fun refresh() = startForeground(NOTIFICATION_ID, controls.notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)

  fun finish() {
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf()
  }

  override fun onDestroy() {
    if (BayMedia.service === this) BayMedia.service = null
    controls.release()
    super.onDestroy()
  }

  /** The app's own task is gone (swiped away): nothing is left to play. */
  override fun onTaskRemoved(rootIntent: Intent?) = finish()
}

private fun control(action: String) {
  when (action) {
    ACTION_TOGGLE -> BayMedia.emit?.invoke("toggle")
    ACTION_SKIP_FORWARD -> BayMedia.emit?.invoke("skip-forward")
    ACTION_SKIP_BACKWARD -> BayMedia.emit?.invoke("skip-backward")
    ACTION_STOP -> BayMedia.emit?.invoke("stop")
  }
}

private class MediaControls(context: Context, control: (String) -> Unit) {
  private val appContext = context.applicationContext
  private val session: MediaSession
  private val notifications = context.getSystemService(NotificationManager::class.java)

  init {
    notifications?.createNotificationChannel(
      NotificationChannel(CHANNEL, "Media playing", NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
    )
    session = MediaSession(context, "Bay").apply {
      setCallback(object : MediaSession.Callback() {
        override fun onPlay() = control(ACTION_TOGGLE)
        override fun onPause() = control(ACTION_TOGGLE)
        override fun onSkipToNext() = control(ACTION_SKIP_FORWARD)
        override fun onSkipToPrevious() = control(ACTION_SKIP_BACKWARD)
        override fun onStop() = control(ACTION_STOP)
      })
      isActive = true
    }
  }

  fun notifyPlaying() {
    notifications?.notify(NOTIFICATION_ID, notification())
  }

  fun dismiss() {
    notifications?.cancel(NOTIFICATION_ID)
    release()
  }

  fun release() = session.release()

  fun notification(): Notification {
    val playing = BayMedia.playing
    session.setMetadata(
      MediaMetadata.Builder()
        .putString(MediaMetadata.METADATA_KEY_TITLE, BayMedia.title)
        .putString(MediaMetadata.METADATA_KEY_ARTIST, BayMedia.site)
        .build(),
    )
    session.setPlaybackState(
      PlaybackState.Builder()
        .setActions(
          PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_STOP or PlaybackState.ACTION_SKIP_TO_NEXT or PlaybackState.ACTION_SKIP_TO_PREVIOUS,
        )
        .setState(if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED, PlaybackState.PLAYBACK_POSITION_UNKNOWN, 1f)
        .build(),
    )
    val open = appContext.packageManager.getLaunchIntentForPackage(appContext.packageName)?.let {
      PendingIntent.getActivity(appContext, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }
    return Notification.Builder(appContext, CHANNEL)
      .setSmallIcon(android.R.drawable.ic_media_play)
      .setContentTitle(BayMedia.title)
      .setContentText(BayMedia.site)
      .setContentIntent(open)
      .setOngoing(playing)
      .setVisibility(Notification.VISIBILITY_PUBLIC)
      // The mini player's skip (B17): ten seconds either way, answering next/previous. Compact view shows the
      // transport trio; stop stays in the expanded row.
      .addAction(Notification.Action.Builder(null as android.graphics.drawable.Icon?, "Back", action(ACTION_SKIP_BACKWARD)).build())
      .addAction(
        Notification.Action.Builder(
          null as android.graphics.drawable.Icon?,
          if (playing) "Pause" else "Play",
          action(ACTION_TOGGLE),
        ).build(),
      )
      .addAction(Notification.Action.Builder(null as android.graphics.drawable.Icon?, "Forward", action(ACTION_SKIP_FORWARD)).build())
      .addAction(Notification.Action.Builder(null as android.graphics.drawable.Icon?, "Stop", action(ACTION_STOP)).build())
      .setStyle(Notification.MediaStyle().setMediaSession(session.sessionToken).setShowActionsInCompactView(0, 1, 2))
      .build()
  }

  private fun action(name: String): PendingIntent =
    PendingIntent.getForegroundService(appContext, name.hashCode(), Intent(appContext, BayMediaService::class.java).setAction(name), PendingIntent.FLAG_IMMUTABLE)
}

private const val CHANNEL = "bay-media"
private const val NOTIFICATION_ID = 4107
private const val ACTION_TOGGLE = "bay.engine.media.TOGGLE"
private const val ACTION_SKIP_FORWARD = "bay.engine.media.SKIP_FORWARD"
private const val ACTION_SKIP_BACKWARD = "bay.engine.media.SKIP_BACKWARD"
private const val ACTION_STOP = "bay.engine.media.STOP"
