package cc.hafa.scenic

import android.util.Log
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import cc.hafa.scenic.core.Bounds
import cc.hafa.scenic.core.DestFraming
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.NO_CONNECTION_MESSAGE
import cc.hafa.scenic.core.PlanAction
import cc.hafa.scenic.core.PlanAsk
import cc.hafa.scenic.core.PlanState
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.RegionHeld
import cc.hafa.scenic.core.RoutedWinds
import cc.hafa.scenic.core.clampSelection
import cc.hafa.scenic.core.ffi.CityRouter
import cc.hafa.scenic.core.ffi.LatLng
import cc.hafa.scenic.core.ffi.PlanListener
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.RegionBounds
import cc.hafa.scenic.core.ffi.RouteCard
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.Trip
import cc.hafa.scenic.core.ffi.TripRequest
import cc.hafa.scenic.core.planMinute
import cc.hafa.scenic.core.tripErrorMessage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicLong
import cc.hafa.scenic.core.ffi.Familiar as FfiFamiliar
import cc.hafa.scenic.core.ffi.Hills as FfiHills
import cc.hafa.scenic.core.ffi.Sun as FfiSun
import cc.hafa.scenic.core.ffi.Toggles as FfiToggles
import cc.hafa.scenic.core.ffi.Wind as FfiWind

private const val TAG = "ScenicTrip"

/** The full-weight route of a first sweep, shown alone until the cards land. */
class TripPreview(
    /** Its plain summary line, the ghost row's text. */
    val line: String,
    /** The `route` source's GeoJSON drawing it. */
    val features: String,
    /** Its bounding box. */
    val bounds: Bounds,
    /** The destination it answers. */
    val dest: GeoPoint,
)

/** A plan on screen: the core's trip and the destination it was asked for. */
class LandedTrip(
    /** The core's trip. */
    val trip: Trip,
    /** The destination asked for. */
    val dest: GeoPoint,
)

/**
 * The routing graph being fetched for a region: bytes so far and the file's size when known.
 * @property received The bytes so far.
 * @property total The file's size, when known.
 */
data class GraphDownload(val received: Long, val total: Long?)

/** A camera fit to a route's [bounds]; [serial] fits again. */
data class FrameRequest(val bounds: Bounds, val serial: Int)

/**
 * The plans of a trip, as the web's lens controls hold them: one router per region, opened over
 * the store on first need and closed when the region changes or the trip is closed; each ask
 * cancels the one running; the plan state (`plan-state.ts`), the chosen card, the error line, the
 * winds a pollen plan read and the framing of the first route to a new destination, except
 * [preframed], which the link's own camera frames.
 */
// One action per thing the reader or a plan does to the trip's plans.
@Suppress("TooManyFunctions")
@OptIn(ExperimentalCoroutinesApi::class)
@Stable
class TripModel(
    private val app: ScenicApplication,
    private val scope: CoroutineScope,
    preframed: GeoPoint?,
) : AutoCloseable {
    /** The plan on screen, the sweep in flight and its preview. */
    var plan by mutableStateOf(PlanState<LandedTrip, TripPreview>())
        private set

    /** The chosen card's index; from a link it waits for the plan to land. */
    var chosen by mutableStateOf<Int?>(null)
        private set

    /** The red line for the last failed plan. */
    var error by mutableStateOf<String?>(null)
        private set

    /** The region's graph while it downloads before the first plan. */
    var download by mutableStateOf<GraphDownload?>(null)
        private set

    /** The factor keys the open router answers, null until one is open. */
    var factors by mutableStateOf<List<String>?>(null)
        private set

    /** Counts the forecasts that changed the winds of the last pollen plan, each asking again. */
    var windChanges by mutableIntStateOf(0)
        private set

    /** The last fit asked of the camera. */
    var frame by mutableStateOf<FrameRequest?>(null)
        private set

    // Asks in order; a plan answers only while it is the newest.
    private val asked = AtomicLong(0)

    // Serial: the core's router holds one plan at a time, and a queued one would start late, uncancelled.
    private val planning = Dispatchers.IO.limitedParallelism(1)
    private val routers = RegionHeld<CityRouter>()
    private var router: Deferred<Result<CityRouter>>? = null

    // Each region's last open, so a quick return to a region still opening waits on that open.
    private val openings = HashMap<String, Deferred<Result<CityRouter>>>()
    private val framing = DestFraming(preframed)
    private val winds = RoutedWinds<List<FfiWind?>>()

    /** The card the map draws as selected: the chosen one, else the first. */
    val highlighted: Int get() = chosen ?: 0

    /** A new map for the same session (after a rotation): the fit it already made is not made again. */
    fun resume() {
        frame = null
    }

    /** Asks for [ask] in [region], departing at [epochMs]; the sweep running is cancelled. */
    fun ask(ask: PlanAsk, region: Region, epochMs: Long, dark: Boolean) {
        enter(region)
        routers.held?.cancelPlans()
        val id = asked.incrementAndGet()
        val start = LatLng(ask.start.lat, ask.start.lng)
        val departure = planMinute(epochMs)
        dispatch(PlanAction.Captured(epochMs))
        dispatch(PlanAction.Started(id))
        error = null
        val request = TripRequest(
            start = start,
            dest = LatLng(ask.dest.lat, ask.dest.lng),
            lens = ask.lens,
            toggles = FfiToggles(
                FfiSun.valueOf(ask.toggles.sun.name),
                FfiHills.valueOf(ask.toggles.hills.name),
                ask.toggles.ferries,
                FfiFamiliar.valueOf(ask.toggles.familiar.name),
            ),
            epochMs = departure,
            pollenOff = ask.pollenOff.sorted(),
            dark = dark,
        )
        val deferred = routerFor(region)
        scope.launch {
            val (trip, cards) = try {
                val router = awaitRouter(deferred, region, id)
                if (asked.get() != id) throw ScenicException.Cancelled()
                factors = router.factors()
                val trip = withContext(planning) {
                    if (asked.get() != id) throw ScenicException.Cancelled()
                    router.planTrip(request, previewListener(id, ask.dest))
                }
                trip to withContext(Dispatchers.Default) { trip.cards(false) }
            } catch (failure: ScenicException) {
                failed(id, failure, region)
                return@launch
            } catch (closed: IllegalStateException) {
                // The router was closed under the plan, as a region change or a new link does.
                Log.d(TAG, "plan $id: ${closed.message}")
                failed(id, ScenicException.Cancelled(), region)
                return@launch
            }
            landed(id, LandedTrip(trip, ask.dest), cards, departure)
        }
    }

    /** A wind forecast landed: [windChanges] counts it when the last pollen plan's winds changed. */
    fun windLanded() {
        if (winds.landed()) windChanges += 1
    }

    /** The trip closed or lost an end: the sweep stops and everything goes. */
    fun clear() {
        routers.held?.cancelPlans()
        asked.incrementAndGet()
        dispatch(PlanAction.Cleared)
        chosen = null
        error = null
        framing.clear()
        winds.forget()
    }

    /** The session ended: the sweep stops and the router's memory goes. */
    override fun close() {
        asked.incrementAndGet()
        routers.held?.cancelPlans()
        routers.close()
        router = null
        openings.clear()
    }

    /** Chooses card [index]. */
    fun choose(index: Int) {
        chosen = index
    }

    /** Clears the chosen card, as a lens, switch or end change does. */
    fun unchoose() {
        chosen = null
    }

    /** A link's chosen card, kept until the plan lands and dropped if it has no such card. */
    fun chooseFromLink(index: Int?) {
        chosen = index
    }

    /** Hands the open router this device's walks while the switch is on, or takes them away. */
    fun shareWalks() {
        val router = routers.held ?: return
        val walks = app.walkMemory.shared
        scope.launch(Dispatchers.IO) {
            try {
                router.setWalks(walks)
            } catch (_: IllegalStateException) {
                // Closed meanwhile by a region change; the next router is handed them as it opens.
            }
        }
    }

    /** An end let go at [point]: the router's cache goes, and a dropped destination is not framed again. */
    fun dropped(kind: MarkerKind, point: GeoPoint) {
        if (kind == MarkerKind.DEST) framing.hold(point)
        val router = routers.held ?: return
        scope.launch(Dispatchers.IO) {
            try {
                router.resetCache()
            } catch (_: IllegalStateException) {
                // Closed meanwhile by a region change, which drops its cache with it.
            }
        }
    }

    /**
     * Makes [region] the one routed in: another region's router is closed with its sweep, and
     * its graph's download, if one runs, is stopped.
     */
    fun enter(region: Region) {
        val left = routers.region
        if (region.id != left) {
            // Stopped first: a router closed under a running sweep frees nothing until it ends.
            routers.held?.cancelPlans()
            routers.enter(region.id)
            asked.incrementAndGet()
            left?.let(app.store::cancelDownloads)
            router = null
            factors = null
            download = null
        }
    }

    // An open waited on again after leaving its region lost its download then, so is tried again.
    private suspend fun awaitRouter(opening: Deferred<Result<CityRouter>>, region: Region, id: Long): CityRouter {
        val opened = opening.await()
        val retried = if (opened.exceptionOrNull() is ScenicException.Cancelled && asked.get() == id) {
            routerFor(region).await()
        } else {
            opened
        }
        return retried.getOrThrow()
    }

    // A failed open is tried again by the next ask.
    private fun routerFor(region: Region): Deferred<Result<CityRouter>> {
        val held = router ?: openings[region.id]?.takeUnless { it.isCompleted }
        return if (held != null && !(held.isCompleted && held.getCompleted().isFailure)) {
            held.also { router = it }
        } else {
            openRouter(region)
        }
    }

    private fun openRouter(region: Region): Deferred<Result<CityRouter>> {
        val listener = object : ProgressListener {
            override fun progress(path: String, received: ULong, total: ULong?) {
                scope.launch {
                    if (routers.region == region.id) download = GraphDownload(received.toLong(), total?.toLong())
                }
            }
        }
        return scope.async(Dispatchers.IO) {
            val started = System.nanoTime()
            val opening = try {
                CityRouter.open(app.store, app.overlays, region.info(), listener)
            } catch (failure: ScenicException) {
                return@async Result.failure(failure)
            }
            Log.i(TAG, "router ${region.id} open in ${(System.nanoTime() - started) / NANOS_PER_MS} ms")
            val handed = app.walkMemory.shared
            opening.setWalks(handed)
            // A router for a region left while it opened is not kept: its graph would sit in memory.
            val current = withContext(Dispatchers.Main) {
                routers.opened(region.id, opening).also { current ->
                    if (current) {
                        download = null
                        // The switch may have moved while it opened.
                        if (app.walkMemory.shared !== handed) shareWalks()
                    }
                }
            }
            if (current) {
                Result.success(opening)
            } else {
                Result.failure(ScenicException.Cancelled())
            }
        }.also {
            router = it
            openings[region.id] = it
        }
    }

    private fun previewListener(id: Long, dest: GeoPoint) = object : PlanListener {
        override fun preview(line: String, routeFeatures: ByteArray, bounds: RegionBounds) {
            val preview = TripPreview(line, routeFeatures.decodeToString(), bounds.toBounds(), dest)
            scope.launch {
                dispatch(PlanAction.Previewed(id, preview))
                if (plan.landed == null && plan.pending?.id == id) frameOnce(dest, preview.bounds)
            }
        }
    }

    private suspend fun landed(id: Long, landed: LandedTrip, cards: List<RouteCard>, departure: Long) {
        if (plan.pending?.id != id) return
        val trip = landed.trip
        val routed = trip.winds()
        // Read again where the plan read them: its start as snapped to the street, as the web does.
        val read = if (routed.isEmpty()) null else ({ app.overlays.routeWinds(trip.windPoint(), departure) })
        if (winds.planned(routed, read)) windChanges += 1
        val count = cards.size
        dispatch(PlanAction.Landed(id, landed))
        download = null
        if (count == 0) {
            error = NO_CONNECTION_MESSAGE
        } else {
            chosen = clampSelection(chosen, count)
            val card = highlighted.toUInt()
            val bounds = withContext(Dispatchers.Default) { landed.trip.bounds(card) }.toBounds()
            if (plan.landed?.id == id) frameOnce(landed.dest, bounds)
        }
        Log.i(TAG, "plan $id: $count routes")
        cards.forEachIndexed { index, card ->
            val chips = card.chips.joinToString { "${it.label} ${it.percent}${if (it.best) " best" else ""}" }
            Log.i(TAG, "card ${index + 1}: ${card.line} | $chips")
        }
    }

    private fun failed(id: Long, failure: ScenicException, region: Region) {
        if (plan.pending?.id != id) return
        dispatch(PlanAction.Failed(id))
        download = null
        val message = tripErrorMessage(failure, region)
        if (message != null) {
            Log.w(TAG, "plan $id: ${failure.message}")
            error = message
        }
    }

    // The first route to a new destination is framed once; a re-plan to it never moves the camera.
    private fun frameOnce(dest: GeoPoint, bounds: Bounds) {
        if (framing.frames(dest)) frame = FrameRequest(bounds, (frame?.serial ?: 0) + 1)
    }

    private fun dispatch(action: PlanAction<LandedTrip, TripPreview>) {
        plan = plan.reduce(action)
    }
}

private const val NANOS_PER_MS = 1_000_000

private fun RegionBounds.toBounds() = Bounds(south, west, north, east)
