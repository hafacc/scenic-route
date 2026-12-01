package cc.hafa.scenic

import android.location.Location
import android.util.Log
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import cc.hafa.scenic.core.Lens
import cc.hafa.scenic.core.LensChoice
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.SharedText
import cc.hafa.scenic.core.Toggles
import cc.hafa.scenic.core.cssColor
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.outsideError
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// The wait after a region shows before its place index is fetched, so the map's own tiles go first.
private const val PREFETCH_DELAY_MS = 2000L

/** A day in milliseconds. */
internal const val DAY_MS = 24L * 60 * 60 * 1000

/**
 * How the map looks: the theme in force, the instant drawn and the theme chosen.
 * @property dark Whether the dark theme is in force.
 * @property epochMs The instant drawn.
 * @property theme The theme chosen.
 */
data class MapLook(val dark: Boolean, val epochMs: Long, val theme: Theme)

/**
 * The full-screen map with the web's main page (lens mode): the panel with the lens row, the
 * search and the trip's fields; the lens's layers; the trip's markers; the location and its
 * follow button; the banners; and the menu (region, theme, Settings). While [covered] by Settings
 * or About, the location stops unless directions are open.
 */
@Suppress("LongMethod") // the screen's parts and their effects, gathered in one place
@Composable
fun MapScreen(
    app: ScenicApplication,
    launch: LaunchOptions,
    look: MapLook,
    actions: ScreenActions,
    covered: Boolean,
) {
    val session = LocalSession.current
    val (trip, model, screen) = rememberTripParts(app, launch)
    val region = screen.region
    val remembering by app.walkMemory.on.collectAsState()
    val walksVersion by app.walkMemory.version.collectAsState()
    val lensState = lensState(app, launch, region, look.epochMs, rememberWalksHere(app.walkMemory, region))
    val trees = rememberTrees(app, launch.link.pollenOff)
    val located = rememberLocation(launch)
    val fix = { located.fix()?.point() }
    val routable by remember(region, located.fix) { derivedStateOf { fix()?.let(region::contains) == true } }
    TripEffects(app, launch, trip, screen, located.fix)
    val lens = lensState.lens
    val accent = lens?.color?.let(::cssColor)?.let(::Color) ?: MaterialTheme.colorScheme.primary
    val outside = trip.endpoints.takeIf { it.routing }?.outsideError(region)
    LaunchedEffect(region.id) {
        app.walkMemory.shown = region.id
        model.enter(region)
    }
    LaunchedEffect(remembering) { model.shareWalks() }
    val plans = rememberPlans(app, launch, model, trip, lensState, trees.choice, look, screen, outside)
    val panel = rememberPanelState()
    val routes = routesView(model, plans, fix, look.dark, region, panel)
    val sheetState = TripSheetState(
        trip,
        hasFix = routable,
        accent = accent,
        dark = look.dark,
        error = outside ?: model.error.takeIf { trip.endpoints.routing },
        routes = routes.takeIf { trip.endpoints.routing },
    )
    val close = { trip.close().also { model.clear() } }
    val minimize = routes.onMinimize.takeIf { routes.chosen != null }
    val scaffold = SheetHolder(panel, model.factors, close, minimize)
    TripScaffold(app, lensState, sheetState, scaffold) { lift ->
        val active = lens?.let { app.lenses.shown(region, it, lensState.choice, lensState.walksHere) }
            .orEmpty().toSet()
        val mapState = MapState(region, active, look.dark, look.epochMs, trees.choice, walksVersion)
        val drawn = trip.markers(accent, plans.drawing)
        val marks = MapMarks(located.fix, drawn, lift, panel.covers, plans.drawing?.route, model.frame)
        Map(app, mapState, screen.camera, marks, screen.hooks(model))
        // Clear of the control column or the side panel at the end; the legends' tap room is the rest of the space at
        // the top.
        val end = panel.sideWidth?.let { it + SIDE_MARGIN + SIDE_GAP } ?: 80.dp
        val keys = Modifier.align(Alignment.TopStart).safeDrawingPadding()
        Column(keys.padding(start = 12.dp, top = 8.dp, end = end)) {
            Banners(app, located.problem)
            Keys(app, mapState, trees.change, lensState)
        }
        Controls(
            app = app,
            region = region,
            location = if (launch.location || launch.fix != null) screen.following && routable else null,
            theme = look.theme,
            actions = MapControls(
                onRegion = screen::pickRegion,
                onLocate = { screen.tapFollow(fix(), located.ask) },
                onShare = { actions.onShare(viewLink(app, shareState(trip, model, lensState, trees.choice, screen))) },
                onTheme = actions.onTheme,
                onSettings = actions.onSettings,
                onAbout = { actions.onAbout(region) },
            ),
            inRow = panel.sideWidth != null,
            modifier = Modifier.align(Alignment.TopEnd),
        )
    }
    val searchContext = SearchContext(region, { screen.searchCenter() }, routable, accent, look.dark)
    SearchView(app, trip, searchContext, actions.onLink) { field, place ->
        if (trip.pick(field, place)) screen.showFound(place.point)
    }
    DetentEffect(launch, model, panel)
    SideEffect { session.view = { viewLink(app, shareState(trip, model, lensState, trees.choice, screen)) } }
    TripBack(trip, model, plans, close)
    TrackLocation(located, covered, screen.following, trip.endpoints.routing && model.chosen != null, plans.back)
}

// The trip, its plans and the screen's camera, kept in the session; a new map starts where the last left off.
@Composable
private fun rememberTripParts(
    app: ScenicApplication,
    launch: LaunchOptions,
): Triple<TripState, TripModel, ScreenState> {
    val session = LocalSession.current
    val trip = retain("trip") { TripState(app.places, session.scope, app.regions.cities.first()) }
    val model = retain("model") { TripModel(app, session.scope, launch.link.preframedDest) }
    val screen = retain("screen") { ScreenState(app.regions, launch, trip) }
    remember(session) {
        session.once("screen").also { first ->
            if (!first) {
                screen.resume()
                model.resume()
            }
        }
    }
    return Triple(trip, model, screen)
}

// Back, innermost first: the search view (its own), a pick armed, a chosen card, an open trip, a found place.
@Composable
private fun TripBack(trip: TripState, model: TripModel, plans: Plans, close: () -> Unit) {
    BackHandler(enabled = trip.pin != null, onBack = { trip.clear(Field.SEARCH) })
    BackHandler(enabled = trip.endpoints.routing, onBack = close)
    BackHandler(enabled = trip.endpoints.routing && model.chosen != null, onBack = plans.back)
    BackHandler(enabled = trip.armed != null, onBack = trip::disarm)
}

// The ends and the found place in the lens color, with the plan's badges, station dots and change marks.
private fun TripState.markers(accent: Color, drawing: RouteDrawing?) =
    TripMarkerState(endpoints.manualStart?.point, endpoints.dest, pin, accent, drawing?.markers)

/** What the map screen asks of the activity: the theme, Settings, About, sharing and a link to open. */
class ScreenActions(
    /** Keeps a theme choice. */
    val onTheme: (Theme) -> Unit,
    /** Opens Settings. */
    val onSettings: () -> Unit,
    /** Opens About for the region in view. */
    val onAbout: (Region) -> Unit,
    /** Opens the system share sheet for a link. */
    val onShare: (String) -> Unit,
    /** Opens a scenic.hafa.cc link as if it had been tapped. */
    val onLink: (String) -> Unit,
)

// The trip follows the fix, the link and query open it, and the region's place index loads after its tiles.
@Composable
private fun TripEffects(
    app: ScenicApplication,
    launch: LaunchOptions,
    trip: TripState,
    screen: ScreenState,
    fix: () -> Location?,
) {
    LaunchedEffect(Unit) {
        snapshotFlow { fix()?.point() }.collect { point ->
            trip.live = point?.takeIf(screen.region::contains)
            point?.let(screen::onFix)
        }
    }
    val session = LocalSession.current
    LaunchedEffect(Unit) {
        if (!session.once("link")) return@LaunchedEffect
        val link = launch.link
        trip.applyLink(link.from, link.pin, link.to)
        launch.query?.let { trip.openSearch(Field.SEARCH, it) }
        (launch.shared ?: link.query?.let { SharedText(it, null) })?.let { shared ->
            trip.openShared(shared) { within -> screen.searchCenter(within) }
        }
    }
    LaunchedEffect(screen.region.id) {
        delay(PREFETCH_DELAY_MS)
        app.places.load(screen.region.id)
    }
}

// The lens's key and the tree legends, in the column down the left.
@Composable
private fun Keys(
    app: ScenicApplication,
    state: MapState,
    onTrees: (TreeChoice) -> Unit,
    lensState: LensState,
) {
    val lens = lensState.lens
    val key = lens?.let { layerKey(app, state, it, lensState) }
    if (key == null && !hasTreeLegend(state.region, state.active)) return
    LegendColumn {
        if (key != null) {
            val (own, extras) = key
            LayerKey(
                own,
                extras,
                onOwn = { lensState.choose(lensState.choice.toggleLayer(lens.id, it)) },
                onExtra = { lensState.choose(lensState.choice.toggleExtra(it)) },
            )
        }
        TreeLegends(app, state, onTrees)
    }
}

// The lens's own layers and its extras as key rows; a layer with no single color (genus, pollen) has none.
private fun layerKey(
    app: ScenicApplication,
    state: MapState,
    lens: Lens,
    lensState: LensState,
): Pair<List<LayerKeyRow>, List<LayerKeyRow>> {
    val region = state.region
    val choice = lensState.choice
    fun rows(ids: List<String>, on: (String) -> Boolean) = ids.mapNotNull { id ->
        val entry = app.layerKeys.entry(id)
        val color = entry?.swatch?.of(state.dark) ?: return@mapNotNull null
        // The swatch fades with its layer, as the web's key shows the strength the map draws at.
        val strength = if (id == "treecover") {
            app.overlays.treeCoverOpacity(region.id, state.epochMs).toFloat()
        } else {
            1f
        }
        LayerKeyRow(id, color, entry.label(region.id), strength, on(id))
    }
    return rows(lens.overlays) { it !in choice.hidden[lens.id].orEmpty() } to
        rows(app.lenses.extrasFor(region, lensState.walksHere)) { it in choice.extras }
}

/** The legends one above the other, all as wide as each other, over the map above the sheet. */
@Composable
internal fun LegendColumn(legends: @Composable () -> Unit) {
    val density = LocalDensity.current
    val window = LocalWindowInfo.current.containerSize.height
    // The foot of the last card stays above a sheet at half the screen, or the whole screen's foot beside a panel.
    val foot = if (sidePanelWidth() == null) window / 2 else window - WindowInsets.safeDrawing.getBottom(density)
    val room = with(density) { (foot - WindowInsets.safeDrawing.getTop(density)).toDp() } - 8.dp
    val scroll = rememberScrollState()
    Column(
        Modifier
            .widthIn(max = LEGEND_WIDTH)
            .fillMaxWidth()
            .heightIn(max = room)
            .fadedEnds(scroll, Orientation.Vertical)
            .verticalScroll(scroll)
            // Inside the scroll's clip, for a legend's taps past its card.
            .padding(vertical = LEGEND_TAP_ROOM),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        legends()
    }
}

/**
 * The region's lenses offered, the one shown, the reader's choice and switches, how to change
 * them, and whether walks are remembered here (the walked-streets switch and History).
 */
internal data class LensState(
    val region: Region,
    val lenses: List<Lens>,
    val lens: Lens?,
    val choice: LensChoice,
    val choose: (LensChoice) -> Unit,
    val toggles: Toggles,
    val setToggles: (Toggles) -> Unit,
    val walksHere: Boolean,
)

// The launch option's lens when given, else the one last chosen; each change is kept.
@Composable
private fun lensState(
    app: ScenicApplication,
    launch: LaunchOptions,
    region: Region,
    epochMs: Long,
    walksHere: Boolean,
): LensState {
    var choice by retain("lens-choice") {
        mutableStateOf(
            // A link's lens wins over the debug launch's, whose layers still apply.
            (
                launch.lens?.let { LensChoice(it.id, mapOf(it.id to it.hidden), it.extras) }
                    ?: app.lensStore.load()
                ).let { stored -> launch.link.lens?.let { stored.copy(lens = it) } ?: stored },
        )
    }
    // A link's switches hold for this session; the stored ones change only when the reader changes them. A
    // debug launch naming a lens starts from the default switches, as the web's screenshots do.
    var toggles by retain("toggles") {
        mutableStateOf(launch.link.toggles(if (launch.lens != null) Toggles() else app.lensStore.loadToggles()))
    }
    val lenses = offeredLenses(app, region, epochMs)
    return LensState(
        region,
        lenses,
        app.lenses.resolve(lenses, choice.lens),
        choice,
        { next ->
            // As the web's settings: a link's lens is kept only once the reader picks a lens.
            app.lensStore.save(next, lens = next.lens != choice.lens)
            choice = next
        },
        toggles,
        { next ->
            toggles = next
            app.lensStore.saveToggles(next)
        },
        walksHere,
    )
}

// The lenses the region offers on the day; the pollen season is read off the main thread, as it may fetch the feed.
@Composable
private fun offeredLenses(app: ScenicApplication, region: Region, epochMs: Long): List<Lens> {
    val day = epochMs / DAY_MS
    // Kept over a resize, which would otherwise leave the pollen lens for a moment and close the directions.
    var inSeason by retain("in-season") { mutableStateOf(false) }
    LaunchedEffect(region.id, day) {
        inSeason = withContext(Dispatchers.IO) {
            try {
                app.overlays.pollenInSeason(region.id, epochMs)
            } catch (error: ScenicException) {
                Log.w("ScenicLenses", "pollen season for ${region.id}: ${error.message}")
                false
            }
        }
    }
    return remember(region.id, inSeason) { app.lenses.forRegion(region) { inSeason } }
}
