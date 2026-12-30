package cc.hafa.scenic

import android.util.Log
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.PlanAsk
import cc.hafa.scenic.core.PlanStep
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.ShareState
import cc.hafa.scenic.core.clearsChoice
import cc.hafa.scenic.core.planStep
import cc.hafa.scenic.core.recaptures
import cc.hafa.scenic.core.ffi.DirectionRow
import cc.hafa.scenic.core.ffi.RouteCard
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.TripProgress
import cc.hafa.scenic.core.shareLink
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import cc.hafa.scenic.core.ffi.LatLng as FfiLatLng

/** The routes the map draws: the `route` source's GeoJSON and the trip's own markers. */
class RouteDrawing(
    /** The `route` source's features. */
    val route: String,
    /** The badges, station dots and change marks. */
    val markers: String?,
)

/** The plans as the screen shows them: what the map draws, Back from a chosen card, and a plan again. */
internal class Plans(val drawing: RouteDrawing?, val back: () -> Unit, val retry: () -> Unit)

// Each change that re-plans asks again (design 2.6); the drawing follows the plan, card and theme.
@Suppress("LongParameterList") // the trip's state, gathered in one place
@Composable
internal fun rememberPlans(
    app: ScenicApplication,
    launch: LaunchOptions,
    model: TripModel,
    trip: TripState,
    lensState: LensState,
    trees: TreeChoice,
    look: MapLook,
    screen: ScreenState,
    outside: String?,
): Plans {
    val region = screen.region
    // A route framed lets go of the view, as the web's framing turns following off first.
    LaunchedEffect(model.frame) { if (model.frame != null) screen.following = false }
    val session = LocalSession.current
    var serial by retain("plan-serial") { mutableIntStateOf(0) }
    // Most forecasts are other points' or leave this route's winds as they were; only a change asks again.
    LaunchedEffect(model) { app.windGeneration.collect { model.windLanded() } }
    val ask = lensState.lens?.takeIf { outside == null }?.let {
        val toggles = lensState.toggles.priced(lensState.walksHere)
        val pollen = "pollen" in it.needs
        PlanAsk.of(trip.endpoints.pair, it.id, toggles, pollen, trees.pollenOff, model.windChanges, serial)
    }
    var lastAsk by retain("last-ask") { mutableStateOf<PlanAsk?>(null) }
    val hasDest = trip.endpoints.dest != null
    LaunchedEffect(ask, hasDest) {
        val previous = lastAsk
        // The activity made again after a rotation asks nothing new.
        when (planStep(previous, ask, hasDest)) {
            PlanStep.KEEP -> Unit
            PlanStep.CLEAR -> {
                lastAsk = null
                model.clear()
            }
            PlanStep.ASK -> {
                val next = checkNotNull(ask)
                lastAsk = next
                if (clearsChoice(previous, next)) model.unchoose()
                // A re-plan for the trees or the wind keeps the departure the cards were planned for.
                val held = model.plan.capturedAt?.takeUnless { recaptures(previous, next) }
                val now = held ?: if (launch.time != null) look.epochMs else System.currentTimeMillis()
                model.ask(next, region, now, look.dark)
            }
        }
    }
    LaunchedEffect(Unit) { if (session.once("link-card")) model.chooseFromLink(launch.link.alt) }
    val landed = model.plan.landed
    val preview = model.plan.preview
    val pending = model.plan.pending != null
    val chosen = model.chosen
    val drawing by produceState<RouteDrawing?>(null, landed, preview, chosen, pending, look.dark) {
        value = if (landed != null) {
            withContext(Dispatchers.Default) {
                val card = chosen?.toUInt()
                val highlighted = model.highlighted.toUInt()
                RouteDrawing(
                    landed.trip.trip.routeFeatures(card, highlighted, pending, look.dark).decodeToString(),
                    landed.trip.trip.markerFeatures(card, highlighted, look.dark).decodeToString(),
                )
            }
        } else {
            preview?.let { RouteDrawing(it.features, null) }
        }
    }
    return Plans(
        drawing,
        back = {
            model.unchoose()
            serial += 1
        },
        retry = { serial += 1 },
    )
}

// The routing sheet's view of the plan: cards or the ghost, and the chosen card's directions and progress.
@Suppress("LongParameterList") // what the sheet's routes are drawn from
@Composable
internal fun routesView(
    model: TripModel,
    plans: Plans,
    fix: () -> GeoPoint?,
    dark: Boolean,
    region: Region,
    panel: PanelState,
): RoutesView {
    val scope = rememberCoroutineScope()
    val trip = model.plan.landed?.trip?.trip
    // Read off the main thread; the last trip's stay up until they are, so a chosen card never blinks out.
    val cards by produceState(emptyList<RouteCard>(), trip, dark) {
        value = if (trip != null) withContext(Dispatchers.Default) { trip.cards(dark) } else emptyList()
    }
    val chosen = model.chosen?.takeIf { it in cards.indices }
    val directions by produceState(emptyList<DirectionRow>(), trip, chosen, dark) {
        value = if (trip != null && chosen != null) {
            withContext(Dispatchers.Default) { trip.directions(chosen.toUInt(), dark) }
        } else {
            emptyList()
        }
    }
    val googleUrl by produceState<String?>(null, trip, chosen) {
        value = null
        if (trip != null && chosen != null) {
            value = withContext(Dispatchers.IO) {
                try {
                    trip.googleMapsUrl(chosen.toUInt())
                } catch (failure: ScenicException) {
                    Log.w("ScenicTrip", "google link: ${failure.message}")
                    null
                }
            }
        }
    }
    // Off the main thread: it waits on the directions the card's rows are read from.
    val progress by produceState<TripProgress?>(null, trip, chosen) {
        snapshotFlow { fix() }.collect { at ->
            value = if (trip != null && chosen != null && at != null) {
                withContext(Dispatchers.Default) { trip.progress(chosen.toUInt(), FfiLatLng(at.lat, at.lng)) }
            } else {
                null
            }
        }
    }
    return RoutesView(
        cards = cards,
        ghost = model.plan.landed == null && model.plan.pending != null,
        ghostLine = model.plan.preview?.line,
        download = model.download,
        regionName = region.nameInSentence,
        replanning = model.plan.replanning,
        chosen = chosen?.let { ChosenCard(it, cards[it], googleUrl, plans.back) },
        directions = directions,
        progress = progress,
        collapsed = panel.minimized,
        subwayMissing = trip?.transitMissing() ?: false,
        onChoose = model::choose,
        onRetry = plans.retry,
        onMinimize = { scope.launch { if (panel.minimized) panel.raise() else panel.lower() } },
        onExpand = { scope.launch { panel.raise() } },
    )
}

// The debug launch's `detent peek`: the panel goes down once a card is chosen and its plan has landed.
@Composable
internal fun DetentEffect(launch: LaunchOptions, model: TripModel, panel: PanelState) {
    if (!launch.peek) return
    var done by retain("peeked") { mutableStateOf(false) }
    val ready = model.chosen != null && model.plan.landed != null && model.plan.pending == null
    LaunchedEffect(ready) {
        if (ready && !done) {
            // After the panel has come up for the trip.
            delay(PEEK_DELAY_MS)
            panel.lower()
            done = true
        }
    }
}

private const val PEEK_DELAY_MS = 1500L

// The view to share: the ends, the pin, the lens and switches, the chosen card, the camera and the trees off.
internal fun shareState(
    trip: TripState,
    model: TripModel,
    lensState: LensState,
    trees: TreeChoice,
    screen: ScreenState,
): ShareState {
    val camera = screen.lastCamera
    return ShareState(
        from = trip.endpoints.manualStart?.point,
        to = trip.endpoints.dest?.point,
        pin = trip.pin?.point,
        lens = lensState.lens?.id ?: lensState.choice.lens,
        alt = model.chosen,
        toggles = lensState.toggles,
        at = camera.first,
        atZoom = camera.second,
        region = screen.region.id,
        pollenOff = trees.pollenOff,
    )
}

// The link to the view in `state`, as the web writes it.
internal fun viewLink(app: ScenicApplication, state: ShareState): String {
    val lens = app.lenses.byId(state.lens)
    return shareLink(state, lens != null && "pollen" in lens.needs)
}
