package cc.hafa.scenic

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.RectF
import android.location.Location
import android.view.Gravity
import android.view.View
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import cc.hafa.scenic.core.Bounds
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.metersBetween
import org.maplibre.android.camera.CameraPosition
import org.maplibre.android.camera.CameraUpdateFactory
import org.maplibre.android.geometry.LatLng
import org.maplibre.android.geometry.LatLngBounds
import org.maplibre.android.gestures.MoveGestureDetector
import org.maplibre.android.location.LocationComponentActivationOptions
import org.maplibre.android.location.modes.CameraMode
import org.maplibre.android.maps.MapLibreMap
import org.maplibre.android.maps.MapView
import org.maplibre.android.style.sources.GeoJsonSource

/**
 * A camera move, in tile zoom: to [zoom], or to at least [minZoom] keeping a closer zoom, cut
 * ([durationMs] 0) or eased; a new [serial] moves it again.
 */
internal data class CameraMove(
    val point: GeoPoint,
    val zoom: Double?,
    val serial: Int,
    val minZoom: Double? = null,
    val durationMs: Int = 0,
)

/**
 * What the map hears back: taps, a card's line or badge tapped, marker drops, a drag of the map,
 * and where the camera settled (its center, the region in view and its tile zoom).
 */
internal class MapHooks(
    val onTap: (GeoPoint) -> Boolean,
    val onCard: (Int) -> Unit,
    val onDrop: (MarkerKind, GeoPoint) -> Unit,
    val onDrag: () -> Unit,
    val onIdle: (GeoPoint, Bounds, Double) -> Unit,
)

/**
 * What the map draws over its style: the location puck, the trip's markers and its routes (the
 * `route` source's GeoJSON); the fit asked for the first route; the sheet's lift in px; and
 * how much of the map's end a side panel covers, in px.
 */
internal data class MapMarks(
    val fix: () -> Location?,
    val markers: TripMarkerState,
    val lift: Int,
    val covered: Int = 0,
    val route: String? = null,
    val frame: FrameRequest? = null,
)

// The web's framing padding (route-layer.svelte), in dp, over the safe area.
private const val FRAME_SIDE_DP = 64
private const val FRAME_TOP_DP = 96
private const val FRAME_BOTTOM_DP = 96

// A fit farther than this cuts instead of easing, as an animated crossing draws the route over water.
private const val CROSS_CITY_METERS = 120_000.0

// How near a tap must land to a badge or a faint line to choose its card, in dp.
private const val CARD_TAP_DP = 12f

// Where the attribution button stands from the screen's side and over the sheet, and the room for taps around it.
private val ATTRIBUTION_START = 12.dp
private val ATTRIBUTION_LIFT = 8.dp
private val ATTRIBUTION_ROOM = 12.dp

// MapView's own tag on it.
private const val ATTRIBUTION_TAG = "attrView"

private const val ROUTE_SOURCE = "route"
private const val EMPTY_FEATURES = """{"type":"FeatureCollection","features":[]}"""

/** What the map was last told, so each change is applied once. */
private class Applied {
    var camera = -1
    var hooked = false
    var markers: TripMarkers? = null
    var fix: Location? = null
    var frame = 0
    var route: String? = null

    /** Fills the style's `route` source with [features] (none when null). */
    fun route(map: MapLibreMap, features: String?) {
        route = features
        val style = map.style?.takeIf { it.isFullyLoaded } ?: return
        style.getSourceAs<GeoJsonSource>(ROUTE_SOURCE)?.setGeoJson(features ?: EMPTY_FEATURES)
    }

    /**
     * Fits [frame]'s bounds once per serial, clear of the top inset ([top] px) and the side panel ([covered] px). As
     * on the web, the padding leaves a bottom sheet out: the bounds fit the whole map.
     */
    fun fit(map: MapLibreMap, frame: FrameRequest, density: Float, top: Int, covered: Int) {
        if (this.frame == frame.serial) return
        this.frame = frame.serial
        val bounds = frame.bounds
        val box = LatLngBounds.from(bounds.north, bounds.east, bounds.south, bounds.west)
        val side = (FRAME_SIDE_DP * density).toInt()
        val update = CameraUpdateFactory.newLatLngBounds(
            box,
            side,
            top + (FRAME_TOP_DP * density).toInt(),
            side + covered,
            (FRAME_BOTTOM_DP * density).toInt(),
        )
        val middle = GeoPoint((bounds.south + bounds.north) / 2, (bounds.west + bounds.east) / 2)
        val center = map.cameraPosition.target?.let { GeoPoint(it.latitude, it.longitude) } ?: middle
        if (metersBetween(middle, center) > CROSS_CITY_METERS) map.moveCamera(update) else map.animateCamera(update)
    }

    /** Shows the puck at [fix]: the platform's own, fed by the app rather than its own engine. */
    @SuppressLint("MissingPermission") // a fix exists only once permitted, or is the debug launch's
    fun locate(context: Context, map: MapLibreMap, fix: Location?) {
        val style = map.style?.takeIf { it.isFullyLoaded } ?: return
        if (fix == null || fix === this.fix) return
        this.fix = fix
        val location = map.locationComponent
        if (!location.isLocationComponentActivated) {
            val options = LocationComponentActivationOptions.builder(context, style).useDefaultLocationEngine(false)
            location.activateLocationComponent(options.build())
            location.isLocationComponentEnabled = true
            location.cameraMode = CameraMode.NONE
        }
        location.forceLocationUpdate(fix)
    }

    /** Moves the camera once per [CameraMove.serial], to the middle of what a side panel ([covered] px) leaves. */
    fun move(map: MapLibreMap, camera: CameraMove, covered: Int) {
        if (this.camera == camera.serial) return
        this.camera = camera.serial
        val zoomNow = map.cameraPosition.zoom
        val zoom = camera.zoom ?: maxOf(zoomNow, camera.minZoom ?: zoomNow)
        val target = LatLng(camera.point.lat, camera.point.lng)
        val update = if (covered == 0) {
            CameraUpdateFactory.newLatLngZoom(target, zoom)
        } else {
            val place = CameraPosition.Builder(map.cameraPosition).target(target).zoom(zoom)
            CameraUpdateFactory.newCameraPosition(place.padding(0.0, 0.0, covered.toDouble(), 0.0).build())
        }
        if (camera.durationMs > 0) map.animateCamera(update, camera.durationMs) else map.moveCamera(update)
    }
}

/** The MapLibre view: the style and overlays of [state], the camera, the puck and markers, and the hooks. */
@Composable
internal fun Map(app: ScenicApplication, state: MapState, camera: CameraMove, marks: MapMarks, hooks: MapHooks) {
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val applied = remember { Applied() }
    val latestHooks by rememberUpdatedState(hooks)
    val view = remember {
        MapView(context).apply {
            onCreate(null)
            getMapAsync { it.uiSettings.isLogoEnabled = false }
        }
    }
    var overlays by remember { mutableStateOf<MapOverlays?>(null) }
    val latestMarks by rememberUpdatedState(marks)
    DisposableEffect(lifecycle) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> view.onStart()
                Lifecycle.Event.ON_RESUME -> view.onResume()
                Lifecycle.Event.ON_PAUSE -> view.onPause()
                Lifecycle.Event.ON_STOP -> view.onStop()
                Lifecycle.Event.ON_DESTROY -> view.onDestroy()
                else -> Unit
            }
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            overlays?.close()
        }
    }
    AndroidView(factory = { view }, modifier = Modifier.fillMaxSize())
    AttributionEffect(view, marks.lift)
    // Each in its own effect, so a fix each second or the sheet's drag does not redo the overlays.
    fun withMap(apply: (MapLibreMap, MapOverlays) -> Unit) {
        view.getMapAsync { map ->
            if (!applied.hooked) {
                applied.hooked = true
                hook(view, map, applied) { latestHooks }
            }
            val shown = overlays ?: MapOverlays(view, map, app) {
                map.style?.let { style -> applied.markers?.attach(style) }
                applied.route(map, applied.route)
                applied.locate(context, map, latestMarks.fix())
            }.also { overlays = it }
            apply(map, shown)
        }
    }
    // The camera first, so the style's first tiles are the ones in view.
    LaunchedEffect(camera) { withMap { map, _ -> applied.move(map, camera, marks.covered) } }
    LaunchedEffect(state) { withMap { _, shown -> shown.show(state) } }
    LaunchedEffect(marks.markers) { withMap { _, _ -> applied.markers?.show(marks.markers) } }
    LaunchedEffect(Unit) {
        snapshotFlow { latestMarks.fix() }.collect { fix -> withMap { map, _ -> applied.locate(context, map, fix) } }
    }
    LaunchedEffect(marks.route) { withMap { map, _ -> applied.route(map, marks.route) } }
    FrameEffect(marks.frame) { frame, density, top ->
        withMap { map, _ -> applied.fit(map, frame, density, top, marks.covered) }
    }
}

// The attribution "i" in the bottom corner, just over the sheet, in the sheet's gray, with room around it for a tap.
@Composable
private fun AttributionEffect(view: MapView, lift: Int) {
    val density = LocalDensity.current
    val start = WindowInsets.safeDrawing.getLeft(density, LocalLayoutDirection.current)
    val tint = MaterialTheme.colorScheme.onSurfaceVariant.toArgb()
    LaunchedEffect(lift, start, tint, density) {
        val room = with(density) { ATTRIBUTION_ROOM.roundToPx() }
        val left = start + with(density) { ATTRIBUTION_START.roundToPx() } - room
        val bottom = lift + with(density) { ATTRIBUTION_LIFT.roundToPx() } - room
        view.getMapAsync { map ->
            // The button is only there once the map is.
            view.findViewWithTag<View>(ATTRIBUTION_TAG)?.setPadding(room, room, room, room)
            with(map.uiSettings) {
                attributionGravity = Gravity.BOTTOM or Gravity.START
                setAttributionMargins(left, 0, 0, bottom.coerceAtLeast(0))
                setAttributionTintColor(tint)
            }
        }
    }
}

// Each new fit, with the screen's density and its top inset in px.
@Composable
private fun FrameEffect(frame: FrameRequest?, fit: (FrameRequest, Float, Int) -> Unit) {
    val density = LocalDensity.current
    val top = WindowInsets.safeDrawing.getTop(density)
    LaunchedEffect(frame) { frame?.let { fit(it, density.density, top) } }
}

// The map's listeners, once: taps, marker drags, a pan that stops following, and the settled camera.
@SuppressLint("ClickableViewAccessibility") // marker drags; taps still reach the map's own listener
private fun hook(view: MapView, map: MapLibreMap, applied: Applied, hooks: () -> MapHooks) {
    val markers = TripMarkers(view, map) { kind, point -> hooks().onDrop(kind, point) }
    applied.markers = markers
    view.setOnTouchListener { _, event -> markers.touch(event) }
    map.addOnMapClickListener { at ->
        hooks().onTap(GeoPoint(at.latitude, at.longitude)) || tapCard(view, map, at, hooks().onCard)
    }
    map.addOnMoveListener(object : MapLibreMap.OnMoveListener {
        override fun onMoveBegin(detector: MoveGestureDetector) = hooks().onDrag()

        override fun onMove(detector: MoveGestureDetector) = Unit

        override fun onMoveEnd(detector: MoveGestureDetector) = Unit
    })
    map.addOnCameraIdleListener {
        val center = map.cameraPosition.target ?: return@addOnCameraIdleListener
        val bounds = map.projection.visibleRegion.latLngBounds
        hooks().onIdle(
            GeoPoint(center.latitude, center.longitude),
            Bounds(bounds.latitudeSouth, bounds.longitudeWest, bounds.latitudeNorth, bounds.longitudeEast),
            map.cameraPosition.zoom + 1,
        )
    }
}

// A tap on a badge or a faint line chooses its card; true when one was hit.
private fun tapCard(view: MapView, map: MapLibreMap, at: LatLng, onCard: (Int) -> Unit): Boolean {
    val point = map.projection.toScreenLocation(at)
    val reach = CARD_TAP_DP * view.resources.displayMetrics.density
    val box = RectF(point.x - reach, point.y - reach, point.x + reach, point.y + reach)
    @Suppress("SpreadOperator") // three layer ids, copied once per tap
    val hit = map.queryRenderedFeatures(box, *CARD_TAP_LAYERS).firstNotNullOfOrNull { feature ->
        if (feature.hasProperty("index")) {
            feature.getNumberProperty("index")?.toInt()
        } else {
            feature.getStringProperty("label")?.toIntOrNull()?.minus(1)
        }
    }
    hit?.let(onCard)
    return hit != null
}
