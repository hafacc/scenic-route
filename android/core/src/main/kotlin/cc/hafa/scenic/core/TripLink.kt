package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.LatLng
import cc.hafa.scenic.core.ffi.LinkCamera
import cc.hafa.scenic.core.ffi.LinkState
import cc.hafa.scenic.core.ffi.decodeLink
import cc.hafa.scenic.core.ffi.encodeLink
import cc.hafa.scenic.core.ffi.Hills as LinkHills
import cc.hafa.scenic.core.ffi.Sun as LinkSun

/** The site whose links the app reads and writes. */
const val SHARE_ORIGIN = "https://scenic.hafa.cc/"

/**
 * What a shared link carries, read by the core's `decode_link`: the camera ([at], [atZoom] in
 * tile zoom), the region, the search pin, the ends, the lens, the chosen card, the switches the
 * link names, the pollen trees it switches off, and shared text to look up.
 */
data class TripLink(
    /** The camera's center. */
    val at: GeoPoint? = null,
    /** The camera's tile zoom, with [at]. */
    val atZoom: Double? = null,
    /** The region id `city=` names. */
    val city: String? = null,
    /** A found place. */
    val pin: GeoPoint? = null,
    /** The start. */
    val from: GeoPoint? = null,
    /** The destination. */
    val to: GeoPoint? = null,
    /** The lens id. */
    val lens: String? = null,
    /** The chosen card's index. */
    val alt: Int? = null,
    /** The sun switch, when named. */
    val sun: Sun? = null,
    /** The hills switch, when named. */
    val hills: Hills? = null,
    /** Whether ferries count, when named. */
    val ferries: Boolean? = null,
    /** The pollen trees switched off, when named. */
    val pollenOff: Set<String>? = null,
    /** Shared text to look up (`q=`). */
    val query: String? = null,
) {
    /**
     * The region the link opens in (`shell-logic.ts:frameLink`): `city=`, else the destination's
     * nearest, else the pin's; null leaves it to the first fix.
     */
    fun region(regions: Regions): Region? =
        city?.let(regions::region) ?: to?.let(regions::nearest) ?: pin?.let(regions::nearest)

    /** Whether the link shows a place, so the first fix must not pull the map off it. */
    val placesTheMap: Boolean get() = to != null || at != null || pin != null

    /** The destination its own camera already frames, so the route landing there is not framed again. */
    val preframedDest: GeoPoint? get() = if (at != null) to else null

    /** The switches the link names over [stored], for this session only. */
    fun toggles(stored: Toggles): Toggles =
        stored.copy(sun = sun ?: stored.sun, hills = hills ?: stored.hills, ferries = ferries ?: stored.ferries)

    /** Whether the link names any switch. */
    val namesToggles: Boolean get() = sun != null || hills != null || ferries != null

    /** Reads links. */
    companion object {
        /** The state a `https://scenic.hafa.cc/…#…` link (or a bare `#…` hash) carries; null for any other text. */
        fun parse(url: String): TripLink? {
            val text = url.trim()
            return decodeLink(if (text.startsWith("#")) SHARE_ORIGIN + text else text)?.let(::of)
        }

        private fun of(state: LinkState) =
            TripLink(
                at = state.camera?.let { GeoPoint(it.lat, it.lng) },
                atZoom = state.camera?.tileZoom,
                city = state.region,
                pin = state.pin?.point(),
                from = state.start?.point(),
                to = state.dest?.point(),
                lens = state.lens,
                alt = state.alt?.toInt(),
                sun = state.sun?.let { Sun.valueOf(it.name) },
                hills = state.hills?.let { Hills.valueOf(it.name) },
                ferries = state.ferries,
                pollenOff = state.pollenOff?.toSet(),
                query = state.query,
            )
    }
}

/** What a share link writes: the places, the lens and its switches, the chosen card and the camera. */
data class ShareState(
    /** The named or pinned start. */
    val from: GeoPoint?,
    /** The destination. */
    val to: GeoPoint?,
    /** The found place. */
    val pin: GeoPoint?,
    /** The lens id. */
    val lens: String,
    /** The chosen card's index. */
    val alt: Int?,
    /** The switches. */
    val toggles: Toggles,
    /** The camera's center. */
    val at: GeoPoint,
    /** The camera's tile zoom. */
    val atZoom: Double,
    /** The active region's id. */
    val region: String,
    /** The pollen trees switched off. */
    val pollenOff: Set<String>,
)

/** The link for [state], byte for byte the web's (`encode_link`); [pricesPollen] adds the trees switched off. */
fun shareLink(state: ShareState, pricesPollen: Boolean): String =
    encodeLink(
        LinkState(
            start = state.from?.latLng(),
            dest = state.to?.latLng(),
            pin = state.pin?.latLng(),
            lens = state.lens,
            alt = state.alt?.toUInt(),
            sun = LinkSun.valueOf(state.toggles.sun.name),
            hills = LinkHills.valueOf(state.toggles.hills.name),
            ferries = state.toggles.ferries,
            camera = LinkCamera(state.at.lat, state.at.lng, state.atZoom),
            region = state.region,
            pollenOff = state.pollenOff.toList(),
            query = null,
        ),
        pricesPollen,
    )

private fun LatLng.point() = GeoPoint(lat, lng)

private fun GeoPoint.latLng() = LatLng(lat, lng)
