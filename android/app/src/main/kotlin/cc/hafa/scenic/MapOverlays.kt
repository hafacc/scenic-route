package cc.hafa.scenic

import android.os.Handler
import android.os.Looper
import android.util.Log
import cc.hafa.scenic.core.BasemapStyle
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.WALKS
import cc.hafa.scenic.core.WALKS_SETTLE_MS
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.overlaySources
import cc.hafa.scenic.core.ffi.plainTreeColor
import cc.hafa.scenic.core.ffi.windPoints
import cc.hafa.scenic.core.geoJsonUrl
import cc.hafa.scenic.core.styleValue
import cc.hafa.scenic.core.versioned
import org.maplibre.android.maps.MapLibreMap
import org.maplibre.android.maps.MapView
import org.maplibre.android.maps.Style
import org.maplibre.android.style.expressions.Expression
import org.maplibre.android.style.layers.CircleLayer
import org.maplibre.android.style.layers.Layer
import org.maplibre.android.style.layers.PaintPropertyValue
import org.maplibre.android.style.layers.Property
import org.maplibre.android.style.layers.PropertyFactory
import org.maplibre.android.style.sources.GeoJsonSource
import org.maplibre.android.style.sources.RasterSource
import org.maplibre.android.style.sources.TileSet
import org.maplibre.android.style.sources.VectorSource
import java.util.concurrent.Executors

private const val HOUR_MS = 60L * 60 * 1000
private const val TILE_JSON_VERSION = "2.1.0"

// The web's tree cover handoff (web/src/map/strokes.ts), in MapLibre zoom: the lines fade in
// over the half zoom below tile zoom 14 as the pyramid fades out.
private const val HANDOFF_START = 12.5
private const val HANDOFF_END = 13.0
private const val PAST_EVERY_ZOOM = 24f
private const val TREE_COVER_LINES = "tree-cover"
private const val TREE_COVER_PYRAMID = "tree-cover-pyramid"
private const val POLLEN = "pollen"
private const val GENUS = "genus"
private const val TREE_DOTS = "tree-dots"
private const val SHEDS = "sheds"

// The History layer's source, asked for again as the walks change.
private const val WALKS = "walks-heat"

// The sources drawn for the set time, asked for again when the hour turns.
private val TIMED_SOURCES = listOf(POLLEN, SHEDS)

/** What the map should show; [MapOverlays.show] makes it so. */
data class MapState(
    /** The region shown. */
    val region: Region,
    /** The overlays turned on, whether or not the region offers them. */
    val active: Set<String>,
    /** The dark theme rather than the light. */
    val dark: Boolean,
    /** The instant the time-dependent overlays are drawn at. */
    val epochMs: Long,
    /** The trees the legends switched off. */
    val trees: TreeChoice = TreeChoice(),
    /** The walks' version, which draws the History layer again once the walks settle. */
    val walksVersion: Long = 0,
)

/**
 * Keeps a MapLibre map's overlays in step with a [MapState]: each overlay's layers, the GeoJSON
 * sources' URLs, the tree cover's opacity, the station bullets, the hourly refetch,
 * the wind and the theme, which flips in place (paint values and tile URLs), never by a new style.
 */
class MapOverlays(
    private val view: MapView,
    private val map: MapLibreMap,
    private val app: ScenicApplication,
    private val onStyleLoaded: () -> Unit,
) {
    private val main = Handler(Looper.getMainLooper())
    private val background = Executors.newSingleThreadExecutor()
    private val overlays: Overlays = app.overlays
    private var style: Style? = null
    private var shown: MapState? = null
    private var themeDark: Boolean? = null
    private var hour = Long.MIN_VALUE
    private var region: String? = null
    private var linesDrawn = false
    private val wind = WindWatch(app, background, main) { bump(POLLEN) }
    private var bulletsFor: Pair<String, Boolean>? = null
    private var trees: TreeChoice? = null

    // The one color the tree dots are drawn in, null while they take their genus's.
    private var dotColor: String? = null
    private var walksVersion: Long? = null

    // Waits for the walks to settle, as the web's History layer does, so a walk is not redrawn per street.
    private val redrawWalks = Runnable { bump(WALKS) }

    // Each local source's version, added to its URL so a bump asks for every tile again.
    private val versions = mutableMapOf<String, Int>()

    // The URL each GeoJSON source was last pointed at.
    private val geoJsonUrls = mutableMapOf<String, String>()

    private val styleNow: BasemapStyle get() = app.styles.getValue(themeDark ?: false).style

    // The style while it is the map's own: one the map let go of (a new activity's, after a link) throws on use.
    private val liveStyle: Style? get() = style?.takeIf(Style::isFullyLoaded)

    init {
        map.addOnCameraIdleListener {
            val center = map.cameraPosition.target ?: return@addOnCameraIdleListener
            overlays.setViewCenter(center.latitude, center.longitude)
            wind.check()
        }
        view.addOnDidBecomeIdleListener {
            // Idle with the lines in view means their tiles have drawn: the pyramid hands its zooms to them.
            val state = shown?.takeIf { "treecover" in it.active && it.region.offers("treecover") }
            if (state != null && !linesDrawn && map.cameraPosition.zoom >= HANDOFF_END) {
                linesDrawn = true
                treeCover(state)
            }
            // What the screenshot scripts wait for.
            Log.d("ScenicMap", "idle")
        }
    }

    /** Shows `state`, loading the style the first time. */
    fun show(state: MapState) {
        val loaded = style
        if (loaded == null) {
            // Set first: the style can finish loading inside setStyle.
            shown = state
            if (themeDark == null) {
                themeDark = state.dark
                map.setStyle(Style.Builder().fromJson(app.styles.getValue(state.dark).json)) {
                    style = it
                    shown?.let(::apply)
                    onStyleLoaded()
                }
            }
        } else {
            shown = state
            apply(state)
        }
    }

    private fun apply(state: MapState) {
        val style = liveStyle ?: return
        if (themeDark != state.dark) flipTheme(style, state.dark)
        val newHour = state.epochMs / HOUR_MS
        overlays.setTime(state.epochMs)
        if (region != state.region.id) {
            region = state.region.id
            linesDrawn = false
            wind.request(state.region.id)
        }
        if (newHour != hour) {
            val first = hour == Long.MIN_VALUE
            hour = newHour
            if (!first) {
                TIMED_SOURCES.forEach(::bump)
                wind.request(state.region.id)
            }
            wind.check()
        }
        if (trees != state.trees) {
            val bumps = handTrees(overlays, style, trees, state.trees)
            trees = state.trees
            bumps.forEach(::bump)
        }
        val color = if (state.trees.collapsed) plainTreeColor(state.dark) else null
        if (dotColor != color) {
            dotColor = color
            colorDots(style, styleNow, color)
        }
        if (walksVersion != state.walksVersion) {
            if (walksVersion != null) {
                main.removeCallbacks(redrawWalks)
                main.postDelayed(redrawWalks, WALKS_SETTLE_MS)
            }
            walksVersion = state.walksVersion
        }
        layers(style, state)
        treeCover(state)
        if ("subway" in state.active && state.region.offers("subway")) bullets(state.region.id, state.dark)
    }

    // Each overlay's layers shown or hidden, the shown GeoJSON sources pointed at the region.
    private fun layers(style: Style, state: MapState) {
        for (overlay in app.lenses.layers) {
            // History is this device's, not the region's, so it is offered where it is active.
            val on = overlay in state.active && (state.region.offers(overlay) || overlay == WALKS)
            for (source in overlaySources(overlay)) {
                if (on && source in styleNow.geoJsonSources) pointGeoJson(style, state.region.id, source)
                val visibility = PropertyFactory.visibility(if (on) Property.VISIBLE else Property.NONE)
                styleNow.layersOf(source).forEach { style.getLayer(it)?.setProperties(visibility) }
            }
        }
    }

    private fun pointGeoJson(style: Style, region: String, source: String) {
        val url = geoJsonUrl(region, source, versions[source] ?: 0)
        if (geoJsonUrls[source] != url) {
            geoJsonUrls[source] = url
            style.getSourceAs<GeoJsonSource>(source)?.setUri(url)
        }
    }

    // Asks for every tile or feature of `source` again; a hidden GeoJSON source is re-pointed when shown.
    private fun bump(source: String) {
        val version = (versions[source] ?: 0) + 1
        versions[source] = version
        val style = liveStyle ?: return
        val state = shown ?: return
        if (source in styleNow.geoJsonSources) {
            if (geoJsonUrls.containsKey(source)) pointGeoJson(style, state.region.id, source)
        } else {
            repoint(style, source)
        }
    }

    /**
     * Replaces a tiled source with one at its current theme's URL and version: MapLibre Android
     * cannot change a source's tiles, so its layers come off, the source is swapped and the same
     * layers, with every property they had, go back where they were.
     */
    private fun repoint(style: Style, source: String) {
        val spec = styleNow.localTiled(source) ?: return
        val order = style.layers.map(Layer::getId)
        val layers = styleNow.layersOf(source).mapNotNull { id -> style.getLayer(id)?.let { order.indexOf(id) to it } }
        layers.forEach { (_, layer) -> style.removeLayer(layer) }
        style.removeSource(source)
        val tiles = TileSet(TILE_JSON_VERSION, versioned(spec.template, versions[source] ?: 0)).apply {
            minZoom = spec.minZoom
            maxZoom = spec.maxZoom
        }
        style.addSource(
            if (spec.type == "raster") RasterSource(source, tiles, spec.tileSize) else VectorSource(source, tiles),
        )
        layers.sortedBy { it.first }.forEach { (index, layer) -> style.addLayerAt(layer, index) }
    }

    private fun flipTheme(style: Style, dark: Boolean) {
        val from = styleNow
        themeDark = dark
        for ((layer, property, value) in from.paintChanges(styleNow)) {
            style.getLayer(layer)?.setProperties(PaintPropertyValue(property, styleValue(value)))
        }
        styleNow.localTiledSources.forEach { repoint(style, it) }
    }

    private fun treeCover(state: MapState) {
        val style = liveStyle ?: return
        val opacity = overlays.treeCoverOpacity(state.region.id, state.epochMs).toFloat()
        style.getLayer(TREE_COVER_LINES)?.setProperties(
            PaintPropertyValue("line-opacity", handoff(0f, opacity)),
        )
        style.getLayer(TREE_COVER_PYRAMID)?.let { pyramid ->
            pyramid.maxZoom = if (linesDrawn) HANDOFF_END.toFloat() else PAST_EVERY_ZOOM
            pyramid.setProperties(
                PaintPropertyValue<Any>("raster-opacity", if (linesDrawn) handoff(opacity, 0f) else opacity),
            )
        }
    }

    private fun bullets(region: String, dark: Boolean) {
        val wanted = region to dark
        if (bulletsFor == wanted) return
        bulletsFor = wanted
        val ratio = view.resources.displayMetrics.density
        background.execute {
            val images = try {
                overlays.stationBullets(region, dark).orEmpty()
            } catch (error: ScenicException) {
                Log.e("ScenicBullets", "station bullets for $region: ${error.message}")
                emptyList()
            }
            val bitmaps = HashMap(images.associate { it.id to drawBullets(it, ratio) })
            main.post {
                if (bulletsFor == wanted) liveStyle?.addImages(bitmaps)
            }
        }
    }

    /** Stops the background work and lets go of the style, so nothing posted before touches it. */
    fun close() {
        style = null
        main.removeCallbacksAndMessages(null)
        background.shutdown()
    }
}

// An opacity going from `start` to `end` over the tree cover handoff.
private fun handoff(start: Float, end: Float): Array<Any> =
    arrayOf("interpolate", arrayOf<Any>("linear"), arrayOf<Any>("zoom"), HANDOFF_START, start, HANDOFF_END, end)

/** Reads the wind for the region shown, and calls [onChange] when the wind the pollen leans on moves. */
private class WindWatch(
    private val app: ScenicApplication,
    private val background: java.util.concurrent.Executor,
    private val main: Handler,
    private val onChange: () -> Unit,
) {
    private var line: String? = null

    /** Reads the region's forecast points that are due, off the main thread. */
    fun request(region: String) {
        val points = windPoints(region)
        if (points.isNotEmpty()) {
            background.execute {
                if (app.wind.request(points)) main.post(::check)
            }
        }
    }

    /** Compares the wind at the map's point and time with the last, calling [onChange] when it moved. */
    fun check() {
        val now = app.overlays.windLine()
        if (now != line) {
            val first = line == null
            line = now
            if (!first) onChange()
        }
    }
}

// Hands the legends' choice to the washes and filters the dots by it; the sources to draw again, none the first time.
private fun handTrees(overlays: Overlays, style: Style, last: TreeChoice?, next: TreeChoice): List<String> {
    val bumps = mutableListOf<String>()
    if (last?.genera != next.genera || last.collapsed != next.collapsed) {
        overlays.setGenusEnabled(next.genera.toUShort())
        overlays.setGenusPlain(next.collapsed)
        bumps += GENUS
        val dots = if (next.collapsed) TreeChoice() else next
        val ids = dots.shownGenera().map<Int, Any> { it }.toTypedArray()
        style.getLayerAs<CircleLayer>(TREE_DOTS)
            ?.setFilter(Expression.`in`(Expression.get("genus"), Expression.literal(ids)))
    }
    if (last?.pollenOff != next.pollenOff) {
        overlays.setPollenOff(next.pollenOff.toList())
        bumps += POLLEN
    }
    return if (last == null) emptyList() else bumps
}

// Draws every tree dot in `color`, or each in its genus's as `basemap` has them.
private fun colorDots(style: Style, basemap: BasemapStyle, color: String?) {
    val value = color ?: styleValue(basemap.paint(TREE_DOTS, "circle-color"))
    style.getLayer(TREE_DOTS)?.setProperties(PaintPropertyValue("circle-color", value))
}
