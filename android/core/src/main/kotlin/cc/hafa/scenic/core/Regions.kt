package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.LatLng
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.RegionBounds
import cc.hafa.scenic.core.ffi.RegionInfo
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * A region's extent in degrees.
 * @property south The southern edge.
 * @property west The western edge.
 * @property north The northern edge.
 * @property east The eastern edge.
 */
data class Bounds(val south: Double, val west: Double, val north: Double, val east: Double) {
    /** Whether the two extents overlap, so a region half off the screen's edge is still in view. */
    fun overlaps(other: Bounds): Boolean =
        south <= other.north && north >= other.south && west <= other.east && east >= other.west
}

/**
 * A point in degrees.
 * @property lat The latitude.
 * @property lng The longitude.
 */
data class GeoPoint(val lat: Double, val lng: Double)

private const val METERS_PER_DEGREE_LAT = 111_320.0
private const val EARTH_RADIUS_METERS = 6_371_000.0

/** One region of the map, as `shared/fixtures/cities.json` describes it. */
data class Region(
    /** The id the web and the data use, such as `nyc`. */
    val id: String,
    /** The name the switcher shows. */
    val name: String,
    /** The region's extent. */
    val bounds: Bounds,
    /** Degrees north of the point the camera goes to when the region is picked. */
    val centerLat: Double,
    /** Degrees east of that point. */
    val centerLng: Double,
    /** The map layers the region offers. */
    val overlays: List<String>,
    /** Its IANA time zone, such as `America/New_York`. */
    val timeZone: String,
    /** Whether its trees keep their leaves all year. */
    val evergreen: Boolean,
    /** Its cap on a pier wait in seconds, when it sets one. */
    val maxFerryWaitSeconds: Double? = null,
    /** Its cap on a platform wait in seconds, when it sets one. */
    val maxTransitWaitSeconds: Double? = null,
) {
    /** Whether the region offers a layer. */
    fun offers(overlay: String): Boolean = overlay in overlays

    /** The region's center. */
    val center: GeoPoint get() = GeoPoint(centerLat, centerLng)

    /** The name inside a sentence: "the Bay Area", "New York City", as the web's `cityInSentence`. */
    val nameInSentence: String get() = if (id in ARTICLED) "the $name" else name

    /** Ground meters from the region's bounds to [point]; 0 inside. */
    fun metersFrom(point: GeoPoint): Double {
        val north = maxOf(0.0, bounds.south - point.lat, point.lat - bounds.north)
        val east = maxOf(0.0, bounds.west - point.lng, point.lng - bounds.east)
        return Math.hypot(
            north * METERS_PER_DEGREE_LAT,
            east * METERS_PER_DEGREE_LAT * Math.cos(Math.toRadians(point.lat)),
        )
    }

    /** Whether [point] is inside the region's bounds. */
    fun contains(point: GeoPoint): Boolean = metersFrom(point) == 0.0

    /** The region as the core's [Overlays] takes it. */
    fun info(): RegionInfo =
        RegionInfo(
            id = id,
            bounds = RegionBounds(bounds.south, bounds.west, bounds.north, bounds.east),
            overlays = overlays,
            timeZone = timeZone,
            evergreen = evergreen,
            center = LatLng(centerLat, centerLng),
            maxFerryWaitSeconds = maxFerryWaitSeconds,
            maxTransitWaitSeconds = maxTransitWaitSeconds,
        )
}

/**
 * The regions in switcher order, and the tile zoom (256 px tiles) one opens at.
 * @property cityZoom The tile zoom a region opens at.
 * @property cities The regions, in switcher order.
 */
data class Regions(val cityZoom: Double, val cities: List<Region>) {
    /** The region with an id, if there is one. */
    fun region(id: String): Region? = cities.firstOrNull { it.id == id }

    /** The region nearest [point], never none: a reader outside every region gets the closest. */
    fun nearest(point: GeoPoint): Region = cities.minBy { it.metersFrom(point) }

    /** The regions whose bounds overlap [view]. */
    fun inView(view: Bounds): List<Region> = cities.filter { it.bounds.overlaps(view) }

    /** Reads the region table. */
    companion object {
        /** Reads `cities.json`. */
        fun parse(text: String): Regions {
            val root = Json.parseToJsonElement(text).jsonObject
            return Regions(
                cityZoom = root.getValue("cityZoom").jsonPrimitive.double,
                cities = root.getValue("cities").jsonArray.map { parseRegion(it.jsonObject) },
            )
        }

        private fun parseRegion(city: JsonObject): Region {
            fun JsonObject.number(key: String) = getValue(key).jsonPrimitive.double
            val bounds = city.getValue("bounds").jsonObject
            val center = city.getValue("center").jsonObject
            return Region(
                id = city.getValue("id").jsonPrimitive.content,
                name = city.getValue("name").jsonPrimitive.content,
                bounds = Bounds(
                    bounds.number("south"),
                    bounds.number("west"),
                    bounds.number("north"),
                    bounds.number("east"),
                ),
                centerLat = center.number("lat"),
                centerLng = center.number("lng"),
                overlays = city.getValue("overlays").jsonArray.map { it.jsonPrimitive.content },
                timeZone = city.getValue("timeZone").jsonPrimitive.content,
                evergreen = city.getValue("evergreen").jsonPrimitive.boolean,
                maxFerryWaitSeconds = city["maxFerryWaitSeconds"]?.jsonPrimitive?.double,
                maxTransitWaitSeconds = city["maxTransitWaitSeconds"]?.jsonPrimitive?.double,
            )
        }
    }
}

// The regions whose names take "the" in a sentence.
private val ARTICLED = setOf("sf")

/** Great-circle meters between two points. */
fun metersBetween(from: GeoPoint, to: GeoPoint): Double {
    val lat1 = Math.toRadians(from.lat)
    val lat2 = Math.toRadians(to.lat)
    val sinLat = Math.sin((lat2 - lat1) / 2)
    val sinLng = Math.sin(Math.toRadians(to.lng - from.lng) / 2)
    val inner = sinLat * sinLat + Math.cos(lat1) * Math.cos(lat2) * sinLng * sinLng
    return 2 * EARTH_RADIUS_METERS * Math.asin(minOf(1.0, Math.sqrt(inner)))
}

/** MapLibre's zoom for a tile zoom (256 px tiles, as the web's `at=` and every constant use). */
fun mapZoom(tileZoom: Double): Double = tileZoom - 1
