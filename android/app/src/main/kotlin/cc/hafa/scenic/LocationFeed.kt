package cc.hafa.scenic

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.location.LocationRequest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Tracking
import cc.hafa.scenic.core.TrackingInputs
import cc.hafa.scenic.core.servesWalk
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

// How often a precise fix is asked for, and the least move that sends one.
private const val PRECISE_EVERY_MS = 1000L
private const val PRECISE_MIN_METERS = 5f

// How often a fix is asked for while the map sits idle.
private const val IDLE_EVERY_MS = 5000L

/** Why there is no fix: the permission was refused, or location is off on the phone. */
enum class LocationProblem {
    /** The permission was refused. */
    DENIED,

    /** Location is off on the phone. */
    UNAVAILABLE,
}

/**
 * The phone's location from the fused provider, as closely as [Tracking] asks: precise while the
 * map follows, directions are open or walks are remembered, at low power while the map sits idle,
 * nothing while it is out of sight, except through open directions, which [WalkService] carries
 * into the background. While walks are remembered each fix is also queued for them. For a debug
 * launch, one fixed point that never asks for the permission.
 *
 * It reads the platform's fused provider through [LocationManager] rather than Google Play
 * services, which the app uses only to sense walking ([WalkRecorder]).
 */
class LocationFeed(private val context: Context, private val fake: GeoPoint?) : AutoCloseable {
    private val manager = context.getSystemService(LocationManager::class.java)
    private val fixes = MutableStateFlow(fake?.let(::locationAt))
    private val problems = MutableStateFlow<LocationProblem?>(null)
    private var inputs = TrackingInputs(permitted = false, shown = false, following = false, walking = false)
    private var inFront = false
    private var covered = false
    private var tracking = Tracking.OFF
    private var serving = false
    // Whether start() was called, so the location is wanted once the phone's is on again.
    private var started = false
    // Whether `switched` hears the phone's location switched on and off.
    private var watching = false
        set(on) {
            if (on && !field) {
                ContextCompat.registerReceiver(
                    context,
                    switched,
                    IntentFilter(LocationManager.PROVIDERS_CHANGED_ACTION),
                    ContextCompat.RECEIVER_NOT_EXPORTED,
                )
            } else if (!on && field) {
                context.unregisterReceiver(switched)
            }
            field = on
        }

    // The phone's location switched on or off, from quick settings too, which leave the app in front.
    private val switched = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (started && permitted) {
                if (manager.isLocationEnabled) {
                    start()
                } else {
                    problems.value = LocationProblem.UNAVAILABLE
                    update(inputs.copy(permitted = false))
                }
            }
        }
    }

    private val listener = object : LocationListener {
        override fun onLocationChanged(location: Location) {
            fixes.value = location
            if (inputs.remembering) app.walkMemory.log(location, settle = inFront)
        }

        override fun onProviderDisabled(provider: String) {
            problems.value = LocationProblem.UNAVAILABLE
            update(inputs.copy(permitted = false))
        }
    }

    /** The last fix, null before the first. */
    val fix: StateFlow<Location?> = fixes

    /** Why there is no fix, when one was asked for and none can come. */
    val problem: StateFlow<LocationProblem?> = problems

    /** Called when the notification's Stop ends the walk, to close the directions. */
    var onWalkStopped: () -> Unit = {}

    private val app = context.applicationContext as ScenicApplication

    /** Whether the app may read the location, precise or approximate. */
    val permitted: Boolean
        get() = fake != null ||
            LOCATION_PERMISSIONS.any {
                ContextCompat.checkSelfPermission(context, it) == PackageManager.PERMISSION_GRANTED
            }

    /** Starts tracking once permitted; says why not when the permission or the phone's location is off. */
    fun start() {
        if (fake != null) return
        started = true
        if (!permitted) {
            problems.value = LocationProblem.DENIED
        } else if (!manager.isLocationEnabled) {
            problems.value = LocationProblem.UNAVAILABLE
        } else {
            problems.value = null
            update(inputs.copy(permitted = true))
        }
    }

    /** Records that the permission was refused. */
    fun denied() {
        problems.value = LocationProblem.DENIED
        update(inputs.copy(permitted = false))
    }

    /** The activity came to the front or left it. */
    fun front(inFront: Boolean) {
        this.inFront = inFront
        if (inFront) app.walkFeed = this
        watching = inFront && fake == null
        update(inputs.copy(shown = inFront && !covered))
    }

    /**
     * What the screen shows: a screen over the map, whether the map follows, open directions, and
     * whether walks are remembered.
     */
    fun track(covered: Boolean, following: Boolean, walking: Boolean, remembering: Boolean) {
        this.covered = covered
        val shown = inFront && !covered
        update(inputs.copy(shown = shown, following = following, walking = walking, remembering = remembering))
    }

    /** The notification's Stop: the walk ends and its directions close. */
    fun stopWalk() {
        update(inputs.copy(walking = false))
        onWalkStopped()
    }

    /** The walk's service could not reach the foreground; the next return to the front starts it again. */
    fun serviceRefused() {
        serving = false
    }

    /** Notifications were allowed: a walk's service started before then posts its notification again. */
    fun notificationsAllowed() {
        if (serving) startService()
    }

    /** Stops every update and the walk's service, as when the session ends. */
    override fun close() {
        watching = false
        update(inputs.copy(permitted = false))
        if (app.walkFeed === this) app.walkFeed = null
    }

    @SuppressLint("MissingPermission") // `permitted` is checked before it is true
    private fun update(next: TrackingInputs) {
        inputs = next
        val wanted = if (fake == null) next.tracking else Tracking.OFF
        if (wanted != tracking) {
            if (tracking == Tracking.OFF) {
                manager.getLastKnownLocation(PROVIDER)?.let { fixes.value = it }
            } else {
                manager.removeUpdates(listener)
            }
            if (wanted != Tracking.OFF) {
                manager.requestLocationUpdates(PROVIDER, request(wanted), context.mainExecutor, listener)
            }
            tracking = wanted
        }
        val serve = servesWalk(tracking, inFront, serving)
        if (serve && !serving) {
            serving = startService()
        } else if (!serve && serving) {
            // The service may stay on for a walk remembered.
            WalkService.send(context, WalkService.ACTION_END_DIRECTIONS)
            serving = false
        }
    }

    // True when the walk's service started. A plain start, which the app in front may make: the
    // service then goes to the foreground itself, with no deadline a busy main thread could miss.
    private fun startService(): Boolean = WalkService.send(context, null)
}

private const val PROVIDER = LocationManager.FUSED_PROVIDER

private fun request(tracking: Tracking): LocationRequest =
    if (tracking == Tracking.IDLE) {
        LocationRequest.Builder(IDLE_EVERY_MS).setQuality(LocationRequest.QUALITY_BALANCED_POWER_ACCURACY).build()
    } else {
        LocationRequest.Builder(PRECISE_EVERY_MS)
            .setQuality(LocationRequest.QUALITY_HIGH_ACCURACY)
            .setMinUpdateDistanceMeters(PRECISE_MIN_METERS)
            .build()
    }

// Both, so Android 12 and later offer "Approximate" too; either grant is enough.
private val LOCATION_PERMISSIONS = arrayOf(
    Manifest.permission.ACCESS_FINE_LOCATION,
    Manifest.permission.ACCESS_COARSE_LOCATION,
)

private fun locationAt(point: GeoPoint): Location =
    Location(LocationManager.FUSED_PROVIDER).apply {
        latitude = point.lat
        longitude = point.lng
        accuracy = 5f
        time = System.currentTimeMillis()
    }

/** A fix's point. */
fun Location.point(): GeoPoint = GeoPoint(latitude, longitude)

/**
 * The location: the last fix, why there is none, how to ask again, and the feed itself. The fix is
 * read through a function, so only what reads it recomposes as it moves.
 */
internal class Located(
    val fix: () -> Location?,
    val problem: LocationProblem?,
    val ask: () -> Unit,
    val feed: LocationFeed,
)

// Asks for the permission at launch (unless the launch says not to), and tracks while the activity is in front.
@Composable
internal fun rememberLocation(launch: LaunchOptions): Located {
    val context = LocalContext.current.applicationContext
    val feed = retain("location") { LocationFeed(context, launch.fix) }
    val session = LocalSession.current
    val fixState = feed.fix.collectAsState()
    val fix = remember(fixState) { { fixState.value } }
    val problem by feed.problem.collectAsState()
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { grants ->
        if (grants.values.any { it }) feed.start() else feed.denied()
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val offered = launch.location && launch.fix == null
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> {
                    feed.front(true)
                    if (offered && feed.permitted) feed.start()
                }
                Lifecycle.Event.ON_STOP -> feed.front(false)
                else -> Unit
            }
        }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    // Once per session: a rotation must not ask again someone who just refused.
    LaunchedEffect(Unit) {
        if (session.once("ask-location") && offered && !feed.permitted) ask.launch(LOCATION_PERMISSIONS)
    }
    return Located(fix, problem, {
        if (offered) {
            if (feed.permitted) feed.start() else ask.launch(LOCATION_PERMISSIONS)
        }
    }, feed)
}

/**
 * Tells the feed what the screen shows and whether walks are remembered, asks once per session
 * to post the walk's notification when directions first open (tracking goes on if refused), and
 * lets that notification's Stop close the directions with [onStop].
 */
@Composable
internal fun TrackLocation(
    located: Located,
    covered: Boolean,
    following: Boolean,
    walking: Boolean,
    onStop: () -> Unit,
) {
    val feed = located.feed
    val remembering by (LocalContext.current.applicationContext as ScenicApplication).walkMemory.on.collectAsState()
    val session = LocalSession.current
    val context = LocalContext.current
    val notify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) feed.notificationsAllowed()
    }
    SideEffect {
        feed.onWalkStopped = onStop
        feed.track(covered, following, walking, remembering)
    }
    LaunchedEffect(walking) {
        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        val asks = walking && feed.permitted && !granted
        if (asks && session.once("ask-notifications")) notify.launch(Manifest.permission.POST_NOTIFICATIONS)
    }
}
