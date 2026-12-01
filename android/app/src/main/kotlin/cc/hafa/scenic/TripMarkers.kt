package cc.hafa.scenic

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.PointF
import android.graphics.RectF
import android.graphics.Shader
import android.view.Choreographer
import android.view.MotionEvent
import android.view.ViewConfiguration
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.core.graphics.PathParser
import androidx.core.graphics.createBitmap
import androidx.core.graphics.toColorInt
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Place
import org.maplibre.android.geometry.LatLng
import org.maplibre.android.maps.MapLibreMap
import org.maplibre.android.maps.MapView
import org.maplibre.android.maps.Style
import org.maplibre.android.style.expressions.Expression
import org.maplibre.android.style.layers.CircleLayer
import org.maplibre.android.style.layers.Property
import org.maplibre.android.style.layers.PropertyFactory
import org.maplibre.android.style.layers.SymbolLayer
import org.maplibre.android.style.sources.GeoJsonSource
import org.maplibre.geojson.Feature
import org.maplibre.geojson.FeatureCollection
import org.maplibre.geojson.Point
import kotlin.math.hypot
import kotlin.math.roundToInt

private const val SOURCE = "trip-markers"
private const val START_LAYER = "trip-start"
private const val PIN_LAYER = "trip-dest"
private const val BADGE_LAYER = "trip-badges"
private const val BADGE_LABEL_LAYER = "trip-badge-labels"
private const val STATION_LAYER = "trip-stations"
private const val CHANGE_LAYER = "trip-changes"
private const val TOP_BADGE_LAYER = "trip-badge-top"
private const val TOP_BADGE_LABEL_LAYER = "trip-badge-top-label"
private const val KIND = "kind"
private const val ICON = "icon"
private const val COLOR = "color"
private const val LABEL = "label"
private const val OPACITY = "opacity"
private const val CHANGE_ICON = "change"

/** The layers a tap chooses a card on: the badges and the faint lines' hit bands. */
val CARD_TAP_LAYERS = arrayOf(TOP_BADGE_LAYER, BADGE_LAYER, "route-hit")

// The card number badges: 22 px circles with a white ring, 12 px white digits (route-layer.svelte).
private const val BADGE_RADIUS = 11f
private const val BADGE_TEXT_SIZE = 12f
private const val BADGE_FONT = "Noto Sans Medium"

// The station dots: white with a 2 px ring in the line's color; the change mark, 16 px slate.
private const val STATION_RADIUS = 4f
private const val CHANGE_SIZE = 16
private const val CHANGE_COLOR = "#334155"
private const val CHANGE_ARROWS = "M2 5h10M9 2l3 3-3 3M14 11H4M7 8l-3 3 3 3"
private const val CHANGE_STROKE = 1.8f
private const val CHANGE_ARROW_BOX = 16f
private const val CHANGE_ARROW_SIZE = 10f

// The web's start dot: emerald-500 with a white ring.
private const val START_COLOR = "#10b981"
private const val START_RADIUS = 6f
private const val RING_WIDTH = 2f

// The web's teardrop (map-icons.ts), in its own 30 x 40 px box, anchored a pixel above its tip.
private const val PIN_WIDTH = 30
private const val PIN_HEIGHT = 40
private const val PIN_PATH = "M15 1C7.82 1 2 6.82 2 14c0 9.5 13 24 13 24s13-14.5 13-24C28 6.82 22.18 1 15 1z"
private const val PIN_CENTER_X = 15f
private const val PIN_CENTER_Y = 14f
private const val PIN_DOT_RADIUS = 4.5f
private const val PIN_SHADE = 0.8

// How near a press must land to a marker to drag it, and the edge band that pans the map, in dp.
private const val GRAB_DP = 22f
private const val EDGE_DP = 80f
private const val EDGE_STEP_DP = 10f

/**
 * Which marker a drag moved.
 * @property id The `kind` property its feature carries.
 */
enum class MarkerKind(val id: String) {
    /** The start dot. */
    START("start"),

    /** The destination teardrop. */
    DEST("dest"),

    /** The found place's teardrop. */
    PIN("pin"),
}

/**
 * The markers to draw: the start, the destination and the found place, each optional, and the
 * trip's own badges, station dots and change marks as the core's GeoJSON ([trip]).
 */
data class TripMarkerState(
    /** The start. */
    val start: GeoPoint?,
    /** The destination. */
    val dest: Place?,
    /** The found place. */
    val pin: Place?,
    /** The lens color the teardrops take. */
    val color: Color,
    /** The plan's badges, station dots and change marks, as GeoJSON. */
    val trip: String? = null,
)

// A press on a marker: which, where the finger went down, and from the finger to the marker's point.
private class Press(val kind: MarkerKind, val at: PointF, val offset: PointF)

/**
 * The trip's markers as style layers over one GeoJSON source added above the route's lines, and
 * their dragging: a press on a marker moves it instead of the map, panning near the screen's
 * edges, and [onDrop] hears where it was let go.
 */
// Drawing and the drag's steps; split up they'd share every field.
@Suppress("TooManyFunctions")
class TripMarkers(
    private val view: MapView,
    private val map: MapLibreMap,
    private val onDrop: (MarkerKind, GeoPoint) -> Unit,
) {
    private val density = view.resources.displayMetrics.density
    private var style: Style? = null
    private var shown: TripMarkerState? = null
    private val pinImages = mutableSetOf<String>()
    private val touchSlop = ViewConfiguration.get(view.context).scaledTouchSlop
    private var pressed: Press? = null
    private var dragging: MarkerKind? = null
    private var dragAt: PointF? = null
    private var dragPoint: GeoPoint? = null
    private val edgePan = Choreographer.FrameCallback { panNearEdge() }

    /** Adds the source and its layers to a freshly loaded [style], then draws what was last shown. */
    fun attach(style: Style) {
        this.style = style
        style.addSource(GeoJsonSource(SOURCE))
        style.addImage(CHANGE_ICON, changeMark(density))
        // Bottom to top: the other badges, station dots, change marks, the highlighted badge, then the ends.
        addBadgeLayers(style, BADGE_LAYER, BADGE_LABEL_LAYER, Expression.lt(Expression.get(OPACITY), 1))
        style.addLayer(
            CircleLayer(STATION_LAYER, SOURCE).withProperties(
                PropertyFactory.circleRadius(STATION_RADIUS),
                PropertyFactory.circleColor("#ffffff"),
                PropertyFactory.circleStrokeWidth(RING_WIDTH),
                PropertyFactory.circleStrokeColor(Expression.get(COLOR)),
            ).withFilter(kindIs("station")),
        )
        style.addLayer(
            SymbolLayer(CHANGE_LAYER, SOURCE).withProperties(
                PropertyFactory.iconImage(CHANGE_ICON),
                PropertyFactory.iconAllowOverlap(true),
                PropertyFactory.iconIgnorePlacement(true),
            ).withFilter(kindIs("change")),
        )
        addBadgeLayers(style, TOP_BADGE_LAYER, TOP_BADGE_LABEL_LAYER, Expression.gte(Expression.get(OPACITY), 1))
        style.addLayer(
            CircleLayer(START_LAYER, SOURCE).withProperties(
                PropertyFactory.circleRadius(START_RADIUS),
                PropertyFactory.circleColor(START_COLOR),
                PropertyFactory.circleStrokeWidth(RING_WIDTH),
                PropertyFactory.circleStrokeColor("#ffffff"),
                PropertyFactory.circlePitchAlignment(Property.CIRCLE_PITCH_ALIGNMENT_MAP),
            ).withFilter(kindIs(MarkerKind.START.id)),
        )
        style.addLayer(
            SymbolLayer(PIN_LAYER, SOURCE).withProperties(
                PropertyFactory.iconImage(Expression.get(ICON)),
                PropertyFactory.iconAnchor(Property.ICON_ANCHOR_BOTTOM),
                PropertyFactory.iconOffset(arrayOf(0f, 1f)),
                PropertyFactory.iconAllowOverlap(true),
                PropertyFactory.iconIgnorePlacement(true),
            ).withFilter(
                Expression.any(
                    Expression.eq(Expression.get(KIND), MarkerKind.DEST.id),
                    Expression.eq(Expression.get(KIND), MarkerKind.PIN.id),
                ),
            ),
        )
        pinImages.clear()
        shown?.let(::draw)
    }

    private fun addBadgeLayers(style: Style, circles: String, labels: String, which: Expression) {
        val filter = Expression.all(kindIs("badge"), which)
        style.addLayer(
            CircleLayer(circles, SOURCE).withProperties(
                PropertyFactory.circleRadius(BADGE_RADIUS),
                PropertyFactory.circleColor(Expression.get(COLOR)),
                PropertyFactory.circleOpacity(Expression.get(OPACITY)),
                PropertyFactory.circleStrokeWidth(RING_WIDTH),
                PropertyFactory.circleStrokeColor("#ffffff"),
                PropertyFactory.circleStrokeOpacity(Expression.get(OPACITY)),
            ).withFilter(filter),
        )
        style.addLayer(
            SymbolLayer(labels, SOURCE).withProperties(
                PropertyFactory.textField(Expression.get(LABEL)),
                PropertyFactory.textFont(arrayOf(BADGE_FONT)),
                PropertyFactory.textSize(BADGE_TEXT_SIZE),
                PropertyFactory.textColor("#ffffff"),
                PropertyFactory.textOpacity(Expression.get(OPACITY)),
                PropertyFactory.textAllowOverlap(true),
                PropertyFactory.textIgnorePlacement(true),
            ).withFilter(filter),
        )
    }

    /** Draws [state]; a marker being dragged keeps the finger's place. */
    fun show(state: TripMarkerState) {
        shown = state
        if (dragging == null) draw(state)
    }

    private fun draw(state: TripMarkerState) {
        // A style the map let go of throws on use.
        val style = style?.takeIf(Style::isFullyLoaded) ?: return
        val argb = state.color.toArgb()
        val icon = "dest-%06x".format(argb and 0xFFFFFF)
        if (icon !in pinImages) {
            pinImages += icon
            style.addImage(icon, teardrop(argb, density))
        }
        val features = state.trip?.let { FeatureCollection.fromJson(it).features() }.orEmpty() + listOfNotNull(
            state.start?.let { feature(MarkerKind.START, it, null) },
            state.pin?.let { feature(MarkerKind.PIN, it.point, icon) },
            state.dest?.let { feature(MarkerKind.DEST, it.point, icon) },
        )
        style.getSourceAs<GeoJsonSource>(SOURCE)?.setGeoJson(FeatureCollection.fromFeatures(features))
    }

    // The dragged marker sits under the finger, not where the trip has it until the drop.
    private fun feature(kind: MarkerKind, point: GeoPoint, icon: String?): Feature {
        val at = if (kind == dragging) dragPoint ?: point else point
        return Feature.fromGeometry(Point.fromLngLat(at.lng, at.lat)).apply {
            addStringProperty(KIND, kind.id)
            icon?.let { addStringProperty(ICON, it) }
        }
    }

    /**
     * Takes a touch on the map: true (consumed) from a press that lands on a marker until it is
     * let go, so the map does not pan under the finger. The marker moves only once the finger has
     * gone past the touch slop, and keeps its offset from the finger, as a dragged web marker does;
     * a plain tap on it moves nothing.
     */
    @SuppressLint("ClickableViewAccessibility") // a drag, not a click; taps still reach the map
    fun touch(event: MotionEvent): Boolean {
        val at = PointF(event.x, event.y)
        val press = pressed
        return when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                pressed = hit(at)?.let { press(it, at) }
                pressed != null
            }
            MotionEvent.ACTION_MOVE -> {
                if (press != null) drag(press, at)
                press != null
            }
            MotionEvent.ACTION_UP -> {
                val kind = dragging
                val marker = dragAt
                if (kind != null && marker != null) end(kind, map.pointAt(marker)) else end(null, null)
                press != null
            }
            MotionEvent.ACTION_CANCEL -> {
                end(null, null)
                press != null
            }
            else -> press != null
        }
    }

    // A press at `finger` on the marker of `kind`, with the offset to where the trip has that marker.
    private fun press(kind: MarkerKind, finger: PointF): Press? {
        val point = when (kind) {
            MarkerKind.START -> shown?.start
            MarkerKind.DEST -> shown?.dest?.point
            MarkerKind.PIN -> shown?.pin?.point
        }
        return point?.let {
            val screen = map.projection.toScreenLocation(LatLng(it.lat, it.lng))
            Press(kind, finger, PointF(screen.x - finger.x, screen.y - finger.y))
        }
    }

    private fun drag(press: Press, finger: PointF) {
        if (dragging == null) {
            if (hypot(finger.x - press.at.x, finger.y - press.at.y) < touchSlop) return
            dragging = press.kind
            Choreographer.getInstance().postFrameCallback(edgePan)
        }
        move(PointF(finger.x + press.offset.x, finger.y + press.offset.y))
    }

    // Where the markers are drawn, from their points: a rendered-feature query on every press waited on the
    // renderer, seconds at a time while tiles drew. A teardrop stands over the start dot, as it is drawn over it.
    private fun hit(at: PointF): MarkerKind? {
        val state = shown?.takeIf { style != null } ?: return null
        val grab = GRAB_DP * density
        val box = RectF(at.x - grab, at.y - grab, at.x + grab, at.y + grab)
        val marked = listOfNotNull(
            state.dest?.let { MarkerKind.DEST to it.point },
            state.pin?.let { MarkerKind.PIN to it.point },
            state.start?.let { MarkerKind.START to it },
        )
        return marked.firstOrNull { (kind, point) -> RectF.intersects(box, drawn(kind, point)) }?.first
    }

    // The box a marker covers on screen: the dot around its point, or the teardrop standing on it.
    private fun drawn(kind: MarkerKind, point: GeoPoint): RectF {
        val screen = map.projection.toScreenLocation(LatLng(point.lat, point.lng))
        return if (kind == MarkerKind.START) {
            val reach = (START_RADIUS + RING_WIDTH) * density
            RectF(screen.x - reach, screen.y - reach, screen.x + reach, screen.y + reach)
        } else {
            val half = PIN_WIDTH / 2f * density
            RectF(screen.x - half, screen.y - (PIN_HEIGHT - 1) * density, screen.x + half, screen.y + density)
        }
    }

    // The marker's point on screen is now `at`.
    private fun move(at: PointF) {
        dragAt = at
        dragPoint = map.pointAt(at)
        shown?.let(::draw)
    }

    // Let go at `point`, or cancelled (null): the marker goes back to the trip's place until the drop lands.
    private fun end(kind: MarkerKind?, point: GeoPoint?) {
        Choreographer.getInstance().removeFrameCallback(edgePan)
        pressed = null
        dragging = null
        dragAt = null
        dragPoint = null
        if (kind != null && point != null) onDrop(kind, point) else shown?.let(::draw)
    }

    // While the marker is within the edge band the map moves toward that edge each frame, as marker.svelte's auto-pan.
    private fun panNearEdge() {
        val at = dragAt ?: return
        val edge = EDGE_DP * density
        val step = EDGE_STEP_DP * density
        val dx = when {
            at.x < edge -> -step
            at.x > view.width - edge -> step
            else -> 0f
        }
        val dy = when {
            at.y < edge -> -step
            at.y > view.height - edge -> step
            else -> 0f
        }
        if (dx != 0f || dy != 0f) {
            map.scrollBy(-dx, -dy, 0)
            move(at)
        }
        Choreographer.getInstance().postFrameCallback(edgePan)
    }
}

private fun kindIs(kind: String): Expression = Expression.eq(Expression.get(KIND), kind)

// The web's change dot: slate with a white ring and two opposed white arrows.
private fun changeMark(density: Float): Bitmap {
    val bitmap = createBitmap((CHANGE_SIZE * density).roundToInt(), (CHANGE_SIZE * density).roundToInt())
    val canvas = Canvas(bitmap)
    canvas.scale(density, density)
    val half = CHANGE_SIZE / 2f
    val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = CHANGE_COLOR.toColorInt() }
    val white = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = android.graphics.Color.WHITE
        style = Paint.Style.STROKE
        strokeWidth = RING_WIDTH
    }
    canvas.drawCircle(half, half, half - RING_WIDTH / 2, fill)
    canvas.drawCircle(half, half, half - RING_WIDTH / 2, white)
    val scale = CHANGE_ARROW_SIZE / CHANGE_ARROW_BOX
    canvas.translate(half - CHANGE_ARROW_SIZE / 2, half - CHANGE_ARROW_SIZE / 2)
    canvas.scale(scale, scale)
    val arrows = Paint(white).apply {
        strokeWidth = CHANGE_STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    canvas.drawPath(PathParser.createPathFromPathData(CHANGE_ARROWS), arrows)
    return bitmap
}

private fun MapLibreMap.pointAt(at: PointF): GeoPoint {
    val latLng: LatLng = projection.fromScreenLocation(at)
    return GeoPoint(latLng.latitude, latLng.longitude)
}

/** The web's teardrop in [color] at [density]: a vertical gradient to the color darkened, a white ring and dot. */
fun teardrop(color: Int, density: Float): Bitmap {
    val bitmap = createBitmap((PIN_WIDTH * density).roundToInt(), (PIN_HEIGHT * density).roundToInt())
    val canvas = Canvas(bitmap)
    canvas.scale(density, density)
    val path = PathParser.createPathFromPathData(PIN_PATH)
    val top = color
    val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        shader = LinearGradient(0f, 0f, 0f, PIN_HEIGHT.toFloat(), top, shaded(top, PIN_SHADE), Shader.TileMode.CLAMP)
    }
    canvas.drawPath(path, fill)
    val ring = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = RING_WIDTH
        this.color = android.graphics.Color.WHITE
    }
    canvas.drawPath(path, ring)
    val dot = Paint(Paint.ANTI_ALIAS_FLAG).apply { this.color = android.graphics.Color.WHITE }
    canvas.drawCircle(PIN_CENTER_X, PIN_CENTER_Y, PIN_DOT_RADIUS, dot)
    return bitmap
}

// map-icons.ts's `shaded`: lightness scaled at the same saturation, as mixing toward black grays it.
private fun shaded(color: Int, scale: Double): Int {
    val channels = listOf(
        android.graphics.Color.red(color),
        android.graphics.Color.green(color),
        android.graphics.Color.blue(color),
    ).map { it / 255.0 }
    val lightness = (channels.max() + channels.min()) / 2
    val darker = lightness * scale
    val room = (1 - Math.abs(2 * darker - 1)) / (1 - Math.abs(2 * lightness - 1))
    val (red, green, blue) = channels.map { ((darker + (it - lightness) * room).coerceIn(0.0, 1.0) * 255).roundToInt() }
    return android.graphics.Color.rgb(red, green, blue)
}
