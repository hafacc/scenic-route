package cc.hafa.scenic

import android.annotation.SuppressLint
import android.app.ForegroundServiceStartNotAllowedException
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.location.Location
import android.location.LocationManager
import android.location.LocationRequest
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import androidx.core.content.ContextCompat
import cc.hafa.scenic.core.Movement
import cc.hafa.scenic.core.StartPlace
import cc.hafa.scenic.core.WalkRecording
import cc.hafa.scenic.core.startPlace
import com.google.android.gms.location.ActivityRecognition
import com.google.android.gms.location.ActivityTransition
import com.google.android.gms.location.ActivityTransitionRequest
import com.google.android.gms.location.ActivityTransitionResult
import com.google.android.gms.location.DetectedActivity

private const val NANOS_PER_MS = 1_000_000L
// How long a walk's start waits for a current fix when the last known place is stale.
private const val CURRENT_FIX_MS = 30_000L
private const val ACTION_TRANSITION = "cc.hafa.scenic.action.WALK_TRANSITION"

// The movements that start or end a walk remembered in the background, as the phone senses them.
private val MOVEMENTS = mapOf(
    DetectedActivity.WALKING to Movement.WALKING,
    DetectedActivity.RUNNING to Movement.RUNNING,
    DetectedActivity.STILL to Movement.STILL,
    DetectedActivity.IN_VEHICLE to Movement.VEHICLE,
    DetectedActivity.ON_BICYCLE to Movement.BICYCLE,
)

private fun ScenicApplication.inRegions(location: Location) = regions.cities.any { it.contains(location.point()) }

private fun onFoot(movement: Movement) = movement == Movement.WALKING || movement == Movement.RUNNING

/**
 * Remembers walks with the app closed, by [WalkRecording]'s rules: a walking or running event,
 * with the phone inside a region (by its last known place, or one current fix when that is older
 * than ten minutes or missing) and the app not in front, starts [WalkService] for
 * the walk, whose fixes come back here to be queued; the walk ends on a
 * vehicle or bicycle, three minutes sensed still with the fixes not moving, a fix outside every
 * region, the switch going off or the notification's Stop, and then the service matches what it
 * queued and lets the walk go.
 * Every call may come from any thread; the rules run on the main thread.
 */
class WalkRecorder(private val app: ScenicApplication) {
    private val main = Handler(Looper.getMainLooper())
    private var state = WalkRecording()
    private val ending = Runnable { update(state.at(SystemClock.elapsedRealtime())) }

    // The phone's last movement event, which says whether a walk is under way when the app leaves the front.
    private var sensed: Movement? = null

    /**
     * The phone sensed [movement] at [atMs], in [SystemClock.elapsedRealtime]'s clock. With the app
     * in front its own feed remembers the walk, so none starts here.
     */
    fun moved(movement: Movement, atMs: Long) {
        main.post {
            walkLog("sensed $movement")
            sensed = movement
            if (state.recording) {
                update(state.moved(movement, atMs, app.walkMemory.inBackground(), inRegion = true))
            } else if (onFoot(movement) && app.walkMemory.inBackground() && !app.walkMemory.inFront) {
                whereThen { inside -> start(movement, atMs, inside) }
            }
        }
    }

    /** The app is leaving the front: a walk the phone still senses goes on here, at once on the main thread. */
    fun resume() {
        now {
            val movement = sensed
            if (movement != null && onFoot(movement) && app.walkMemory.inBackground()) {
                val atMs = SystemClock.elapsedRealtime()
                whereThen { inside -> start(movement, atMs, inside) }
            }
        }
    }

    /** A fix taken for the walk: queued, then checked against the regions. */
    fun fix(location: Location) {
        app.walkMemory.log(location, settle = false)
        val point = location.point()
        val inside = app.regions.cities.any { it.contains(point) }
        val at = location.elapsedRealtimeNanos / NANOS_PER_MS
        val accuracy = if (location.hasAccuracy()) location.accuracy.toDouble() else Double.POSITIVE_INFINITY
        main.post {
            update(state.fixed(point, accuracy, inside, at).at(SystemClock.elapsedRealtime()))
        }
    }

    /** Ends the walk, as the switch going off or the notification's Stop does. */
    fun stop() {
        main.post { update(WalkRecording()) }
    }

    /** The walk's service could not start, so no walk is remembered until the next walking event. */
    fun refused() {
        main.post {
            main.removeCallbacks(ending)
            state = WalkRecording()
        }
    }

    // Runs [block] on the main thread, at once when already there.
    private fun now(block: () -> Unit) {
        if (Looper.myLooper() == main.looper) block() else main.post(block)
    }

    // On the main thread, once the place is known; the app may have come to the front meanwhile.
    private fun start(movement: Movement, atMs: Long, inside: Boolean) {
        if (!state.recording && !app.walkMemory.inFront) {
            update(state.moved(movement, atMs, app.walkMemory.inBackground(), inside))
        }
    }

    // Whether the phone is inside a region, from its last known place or, stale or missing, one current fix.
    @SuppressLint("MissingPermission")
    private fun whereThen(then: (Boolean) -> Unit) {
        val manager = app.getSystemService(LocationManager::class.java)
        try {
            val last = manager.getLastKnownLocation(LocationManager.FUSED_PROVIDER)
            val age = last?.let { SystemClock.elapsedRealtime() - it.elapsedRealtimeNanos / NANOS_PER_MS }
            when (startPlace(age, last?.let(app::inRegions) == true)) {
                StartPlace.INSIDE -> then(true)
                StartPlace.OUTSIDE -> then(false)
                StartPlace.ASK -> {
                    val request = LocationRequest.Builder(0)
                        .setQuality(LocationRequest.QUALITY_BALANCED_POWER_ACCURACY)
                        .setDurationMillis(CURRENT_FIX_MS)
                        .build()
                    manager.getCurrentLocation(LocationManager.FUSED_PROVIDER, request, null, main::post) { fix ->
                        walkLog("current fix for a start: ${fix != null}")
                        then(fix != null && app.inRegions(fix))
                    }
                }
            }
        } catch (refused: SecurityException) {
            walkLog("no place for a start: ${refused.message}")
            then(false)
        }
    }

    private fun update(next: WalkRecording) {
        val was = state
        state = next
        main.removeCallbacks(ending)
        next.endsAt?.let { main.postDelayed(ending, (it - SystemClock.elapsedRealtime()).coerceAtLeast(0)) }
        if (next.recording && !was.recording) {
            begin()
        } else if (!next.recording && was.recording && !WalkService.send(app, WalkService.ACTION_END_RECORD)) {
            walkLog("the walk's end could not reach its service")
        }
    }

    // From the background, which a walking event allows for a foreground service.
    private fun begin() {
        val start = Intent(app, WalkService::class.java).setAction(WalkService.ACTION_RECORD)
        try {
            ContextCompat.startForegroundService(app, start)
        } catch (refused: ForegroundServiceStartNotAllowedException) {
            walkLog("walk service refused: ${refused.message}")
            state = WalkRecording()
        } catch (refused: IllegalStateException) {
            walkLog("walk service refused: ${refused.message}")
            state = WalkRecording()
        }
    }
}

/** Asks Google Play services for the phone's walking and other movement events, or stops asking. */
internal object WalkTransitions {
    private val request = ActivityTransitionRequest(
        MOVEMENTS.keys.map { activity ->
            ActivityTransition.Builder()
                .setActivityType(activity)
                .setActivityTransition(ActivityTransition.ACTIVITY_TRANSITION_ENTER)
                .build()
        },
    )

    // Mutable: Play services adds the events to it.
    private fun events(context: Context): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            0,
            Intent(context, WalkTransitionReceiver::class.java).setAction(ACTION_TRANSITION),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )

    /** Listens for the events while [wanted], which holds only with the activity permission. */
    @SuppressLint("MissingPermission")
    fun update(context: Context, wanted: Boolean) {
        val client = ActivityRecognition.getClient(context)
        try {
            val task = if (wanted) {
                client.requestActivityTransitionUpdates(request, events(context))
            } else {
                client.removeActivityTransitionUpdates(events(context))
            }
            task.addOnFailureListener { Log.w(WALKS_TAG, "walking events (wanted $wanted): ${it.message}") }
        } catch (refused: SecurityException) {
            // Removing needs the activity permission too; without it nothing is listening.
            Log.d(WALKS_TAG, "walking events: ${refused.message}")
        }
    }
}

/** Hears the phone's movement events from Google Play services and hands them to [WalkRecorder]. */
class WalkTransitionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val recorder = (context.applicationContext as ScenicApplication).walkRecorder
        val events = ActivityTransitionResult.extractResult(intent)?.transitionEvents.orEmpty()
        for (event in events) {
            val movement = MOVEMENTS[event.activityType]
            if (movement != null && event.transitionType == ActivityTransition.ACTIVITY_TRANSITION_ENTER) {
                recorder.moved(movement, event.elapsedRealTimeNanos / NANOS_PER_MS)
            }
        }
    }
}

/** Listens for walking again after the phone restarts or the app is updated, both of which drop the listening. */
class WalkBootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_BOOT_COMPLETED || intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
            (context.applicationContext as ScenicApplication).walkMemory.sync()
        }
    }
}
