package cc.hafa.scenic

import android.annotation.SuppressLint
import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.location.LocationListener
import android.location.LocationManager
import android.location.LocationRequest
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.util.Log
import androidx.core.app.ServiceCompat

private const val CHANNEL = "walk"
private const val NOTIFICATION_ID = 1
private const val ACTION_STOP = "cc.hafa.scenic.action.STOP_WALK"

// A fix each second while a walk is remembered, with no least move, so stillness is heard too.
private const val RECORD_EVERY_MS = 1000L

/**
 * Keeps the location coming with the screen locked or the app in the background, for two
 * reasons: open directions, which [LocationFeed] starts from the front, and a walk remembered,
 * which [WalkRecorder] starts when the phone senses walking. A foreground service of the location
 * type with one ongoing notification, which follows the directions while they are open, else says
 * the walk is being remembered; its Stop ends both and its tap reopens the app. It stops when no
 * reason is left.
 */
class WalkService : Service() {
    private enum class Reason { DIRECTIONS, RECORD }

    private val reasons = mutableSetOf<Reason>()
    private val main = Handler(Looper.getMainLooper())
    private var recording = false

    // Counts the walks started, so a walk begun again while the last is matched keeps its reason.
    private var walks = 0
    private var ending = false
    private val app get() = application as ScenicApplication

    private val fixes = LocationListener { app.walkRecorder.fix(it) }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                // The feed ends its reason as the directions close; this covers a feed already gone.
                if (Reason.DIRECTIONS in reasons) app.walkFeed?.stopWalk()
                reasons -= Reason.DIRECTIONS
                if (Reason.RECORD in reasons) {
                    app.walkRecorder.stop()
                    endRecord()
                }
            }
            ACTION_END_DIRECTIONS -> reasons -= Reason.DIRECTIONS
            ACTION_RECORD -> add(Reason.RECORD)
            ACTION_END_RECORD -> endRecord()
            // The feed's start, which names no action.
            else -> add(Reason.DIRECTIONS)
        }
        follow()
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        stopRecording()
        main.removeCallbacksAndMessages(null)
        super.onDestroy()
    }

    private fun add(reason: Reason) {
        reasons += reason
        if (reason == Reason.RECORD) {
            walks += 1
            ending = false
        }
        try {
            ServiceCompat.startForeground(
                this,
                NOTIFICATION_ID,
                notification(),
                ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION,
            )
            if (reason == Reason.RECORD) startRecording()
        } catch (refused: SecurityException) {
            refuse(reason, refused)
        } catch (refused: ForegroundServiceStartNotAllowedException) {
            // The app left the front before the service came up.
            refuse(reason, refused)
        }
    }

    private fun refuse(reason: Reason, cause: Exception) {
        Log.w("ScenicLocation", "walk service refused for $reason: ${cause.message}")
        reasons -= reason
        if (reason == Reason.RECORD) app.walkRecorder.refused() else app.walkFeed?.serviceRefused()
    }

    // The walk's fixes stop at once; the service stays until they are matched with what is on the phone.
    private fun endRecord() {
        if (Reason.RECORD !in reasons || ending) return
        ending = true
        val walk = walks
        stopRecording()
        app.walkMemory.settleThen {
            main.post {
                if (walk == walks) {
                    reasons -= Reason.RECORD
                    ending = false
                }
                follow()
            }
        }
    }

    @SuppressLint("MissingPermission") // the recorder starts only with location all the time
    private fun startRecording() {
        if (recording) return
        val request = LocationRequest.Builder(RECORD_EVERY_MS).setQuality(LocationRequest.QUALITY_HIGH_ACCURACY).build()
        getSystemService(LocationManager::class.java)
            .requestLocationUpdates(LocationManager.FUSED_PROVIDER, request, mainExecutor, fixes)
        recording = true
    }

    private fun stopRecording() {
        if (recording) getSystemService(LocationManager::class.java).removeUpdates(fixes)
        recording = false
    }

    // Stops with no reason left, else posts the notification again, its words following the reasons.
    private fun follow() {
        if (reasons.isEmpty()) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            stopSelf()
        } else {
            getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification())
        }
    }

    private fun notification(): Notification {
        val notifications = getSystemService(NotificationManager::class.java)
        notifications.createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.walk_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java)
                .setAction(Intent.ACTION_MAIN)
                .addCategory(Intent.CATEGORY_LAUNCHER),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val stop = PendingIntent.getService(
            this,
            0,
            Intent(this, WalkService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val stopAction = Notification.Action.Builder(null, getString(R.string.walk_stop), stop).build()
        val directions = Reason.DIRECTIONS in reasons
        return Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_directions_walk)
            .setColor(NOTIFICATION_TEAL)
            .setShowWhen(false)
            .setContentTitle(getString(if (directions) R.string.walk_following else R.string.walk_remembering))
            .setContentText(getString(if (directions) R.string.walk_detail else R.string.walk_remembering_detail))
            .setContentIntent(open)
            .addAction(stopAction)
            .setOngoing(true)
            .setCategory(if (directions) Notification.CATEGORY_NAVIGATION else Notification.CATEGORY_SERVICE)
            .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            .build()
    }

    /** The intents that start the service for a reason or end one. */
    companion object {
        /** Starts remembering a walk; sent with a foreground-service start. */
        const val ACTION_RECORD = "cc.hafa.scenic.action.RECORD_WALK"

        /** Ends the walk remembered, once its fixes are matched. */
        const val ACTION_END_RECORD = "cc.hafa.scenic.action.END_RECORD_WALK"

        /** Ends the directions' reason. */
        const val ACTION_END_DIRECTIONS = "cc.hafa.scenic.action.END_DIRECTIONS"

        /**
         * Sends [action] with a plain start, which the app in front, or holding this service in
         * the foreground, may make; false when Android refused it.
         */
        fun send(context: Context, action: String?): Boolean =
            try {
                context.startService(Intent(context, WalkService::class.java).setAction(action))
                true
            } catch (refused: IllegalStateException) {
                Log.w("ScenicLocation", "walk service refused $action: ${refused.message}")
                false
            }
    }
}
