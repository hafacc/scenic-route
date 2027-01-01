package cc.hafa.scenic

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.util.Log
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.core.content.edit
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.WalkAccess
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.WalkFix
import cc.hafa.scenic.core.ffi.Walks
import cc.hafa.scenic.core.ffi.WalksListener
import com.google.android.gms.common.ConnectionResult
import com.google.android.gms.common.GoogleApiAvailability
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/** The log tag of the walks' lines, which the device checks read. */
const val WALKS_TAG = "ScenicWalks"

/** Logs [message] about the walks in debug builds only, so a release's device log holds no walk's time. */
internal fun walkLog(message: String) {
    if (BuildConfig.DEBUG) Log.d(WALKS_TAG, message)
}

private const val ON = "remember"
private const val BLOCKED = "blocked"

/** The "walks" preference that says a notification ask was once answered or closed. */
internal const val NOTIFICATIONS_ANSWERED = "notifications-answered"

/**
 * What the phone allows "Remember where I walk", and the permissions Android no longer asks for,
 * which only the app's settings can grant.
 */
class WalkPermissions(private val context: Context) {
    private val preferences = context.getSharedPreferences("walks", Context.MODE_PRIVATE)

    /** What the phone allows now. */
    fun access(): WalkAccess =
        WalkAccess(
            location = granted(Manifest.permission.ACCESS_FINE_LOCATION),
            activity = granted(Manifest.permission.ACTIVITY_RECOGNITION),
            background = granted(Manifest.permission.ACCESS_BACKGROUND_LOCATION),
            playServices = GoogleApiAvailability.getInstance().isGooglePlayServicesAvailable(context) ==
                ConnectionResult.SUCCESS,
        )

    /** Whether Android no longer shows the dialog for [permission]; a grant since clears it. */
    fun blocked(permission: String): Boolean {
        val blocked = preferences.getStringSet(BLOCKED, null).orEmpty()
        if (permission in blocked && granted(permission)) {
            preferences.edit { putStringSet(BLOCKED, blocked - permission) }
        }
        return permission in blocked && !granted(permission)
    }

    /** Records that Android stopped showing the dialog for [permission]. */
    fun block(permission: String) {
        preferences.edit { putStringSet(BLOCKED, preferences.getStringSet(BLOCKED, null).orEmpty() + permission) }
    }

    /**
     * Whether a notification ask was ever answered, there or on the system's page, or closed after
     * the button's tap. Android tells of an answer only until the last refusal, so [activity] reads
     * it on each return to the front.
     */
    fun notificationsAnswered(activity: Activity): Boolean {
        val ask = Manifest.permission.POST_NOTIFICATIONS
        if (granted(ask) || activity.shouldShowRequestPermissionRationale(ask)) {
            answerNotifications()
        }
        return preferences.getBoolean(NOTIFICATIONS_ANSWERED, false)
    }

    /** Records that a notification ask was answered or closed. */
    fun answerNotifications() {
        preferences.edit { putBoolean(NOTIFICATIONS_ANSWERED, true) }
    }

    private fun granted(permission: String): Boolean =
        ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED
}

/**
 * This device's walks: the "Remember where I walk" switch, the walks file in the no-backup
 * folder (never backed up or moved to another phone), the count and version the screens follow,
 * and the matching of queued fixes, off the main thread and one at a time.
 */
// One call per thing the app does with its walks.
@Suppress("TooManyFunctions")
class WalkMemory(private val app: ScenicApplication) {
    private val preferences = app.getSharedPreferences("walks", Context.MODE_PRIVATE)

    // Every call into the walks file but the reads the screens make, in the order made.
    private val lane = Executors.newSingleThreadExecutor { Thread(it, "walks") }

    // A settle waits in the lane, so the fixes that come meanwhile ride on it.
    private val settleQueued = AtomicBoolean(false)

    private val switch = MutableStateFlow(preferences.getBoolean(ON, false))
    private val handed = MutableStateFlow(false)
    private val counts = MutableStateFlow(0)
    private val waits = MutableStateFlow(0)
    private val versions = MutableStateFlow(0L)

    private val listener = object : WalksListener {
        override fun changed() = reread()
    }

    /** Whether "Remember where I walk" is on. */
    val on: StateFlow<Boolean> = switch

    /** Whether the overlays have been handed the walks, so the History layer can draw them. */
    val drawable: StateFlow<Boolean> = handed

    /** Streets remembered, every region. */
    val count: StateFlow<Int> = counts

    /** Fixes not yet matched to streets. */
    val waiting: StateFlow<Int> = waits

    /** The region on screen, whose streets a settle may fetch; null before the map shows one. */
    @Volatile
    var shown: String? = null

    /** Whether the app is in front, where its own feed remembers the walk. */
    @Volatile
    var inFront: Boolean = false
        private set

    /** Changes with every change to the streets remembered. */
    val version: StateFlow<Long> = versions

    /** The walks file, null if it could not be opened. */
    val walks: Walks? by lazy {
        try {
            val path = File(app.noBackupFilesDir, "walks/walks.db").path
            Walks.open(path, app.regions.cities.map { it.info() }).also { opened ->
                opened.subscribe(listener)
                lane.execute(::reread)
            }
        } catch (error: ScenicException) {
            Log.e(WALKS_TAG, "walks failed to open: ${error.message}")
            null
        }
    }

    /** The walks for the overlays and the router: null while the switch is off. */
    val shared: Walks? get() = if (switch.value) walks else null

    /** Turns "Remember where I walk" on or off; the streets remembered stay, and off drops the unmatched fixes. */
    fun turn(on: Boolean) {
        preferences.edit { putBoolean(ON, on) }
        switch.value = on
        lane.execute {
            // After the store opens, which hands them over itself.
            synchronized(app) { if (app.dataStarted) attach() }
            if (on) settleNow(shown) else clearQueue()
        }
        sync()
    }

    /** Hands the walks to the overlays as the switch says; the store's opening calls it too. */
    fun attach() {
        app.overlays.setWalks(shared)
        handed.value = switch.value
    }

    /**
     * Queues [location] while the switch is on; with the app in front ([settle]), matches it too,
     * so the count and the History layer follow the walk.
     */
    fun log(location: Location, settle: Boolean) {
        if (!switch.value || !location.hasAccuracy()) return
        val fix = WalkFix(
            lat = location.latitude,
            lng = location.longitude,
            accuracy = location.accuracy.toDouble(),
            speed = if (location.hasSpeed()) location.speed.toDouble() else null,
            atMs = location.time,
        )
        lane.execute {
            walks?.let { opened ->
                opened.log(listOf(fix))
                waits.value = opened.waiting().toInt()
            }
        }
        if (settle) settle()
    }

    /** Matches the queued fixes, fetching only the [shown] region's streets; at most one waits. */
    fun settle() {
        if (settleQueued.compareAndSet(false, true)) {
            lane.execute {
                settleQueued.set(false)
                settleNow(shown)
            }
        }
    }

    /** Matches the queued fixes with what is on the phone, then calls [then] on the lane. */
    fun settleThen(then: () -> Unit) {
        lane.execute {
            settleNow(null)
            then()
        }
    }

    /**
     * The app came to the front: old fixes and streets go whatever the switch says, the walking
     * events follow the switch, and what was queued is matched.
     */
    fun front() {
        lane.execute {
            walks?.prune(System.currentTimeMillis())
            reread()
        }
        sync()
        if (switch.value) settle()
    }

    /**
     * The map came into view ([inFront]) or is leaving it, on the main thread. In view, a walk
     * remembered in the background ends and the app's own feed takes over; leaving, a walk still
     * under way goes on in the background, started while Android still lets the app start it.
     */
    fun seen(inFront: Boolean) {
        this.inFront = inFront
        if (inFront) app.walkRecorder.stop() else app.walkRecorder.resume()
    }

    /** Forgets every walk; [onFailed] hears, on the lane, when the file could not be emptied. */
    fun forget(onFailed: () -> Unit) {
        lane.execute {
            try {
                walks?.forget()
            } catch (error: ScenicException) {
                Log.w(WALKS_TAG, "forget failed: ${error.message}")
                onFailed()
            }
            reread()
        }
    }

    /** Whether some street in [region] is remembered while the switch is on (off the main thread). */
    fun here(region: String): Boolean = switch.value && walks?.here(region, System.currentTimeMillis()) == true

    /** Whether walks are remembered with the app closed now: the switch on and everything allowed. */
    fun inBackground(): Boolean = switch.value && app.walkPermissions.access().inBackground

    /** Listens for walking while walks are remembered in the background, and ends a walk that no longer may be. */
    fun sync() {
        val wanted = inBackground()
        WalkTransitions.update(app, wanted)
        if (!wanted) app.walkRecorder.stop()
    }

    private fun settleNow(shown: String?) {
        val walks = walks ?: return
        app.startData()
        val settled = walks.settle(app.store, app.overlays, shown, System.currentTimeMillis())
        waits.value = settled.waiting.toInt()
        if (settled.counted > 0u || settled.waiting > 0u) {
            walkLog("settled: counted ${settled.counted}, waiting ${settled.waiting}")
        }
    }

    private fun clearQueue() {
        try {
            walks?.clearQueue()
        } catch (error: ScenicException) {
            Log.w(WALKS_TAG, "the unmatched fixes stayed: ${error.message}")
        }
        reread()
    }

    private fun reread() {
        val walks = walks ?: return
        counts.value = walks.count().toInt()
        waits.value = walks.waiting().toInt()
        versions.value = walks.version().toLong()
    }
}

/**
 * Whether the switch is on, the overlays hold the walks, and some street in [region] is
 * remembered, read again as the walks change.
 */
@Composable
internal fun rememberWalksHere(memory: WalkMemory, region: Region): Boolean {
    val version by memory.version.collectAsState()
    val drawable by memory.drawable.collectAsState()
    // Kept over a resize: off for a moment, it would plan the trip again and close its directions.
    var here by retain("walks-here") { mutableStateOf(false) }
    LaunchedEffect(region.id, drawable, version) {
        here = drawable && withContext(Dispatchers.IO) { memory.here(region.id) }
    }
    return here
}
