package cc.hafa.scenic

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import cc.hafa.scenic.core.FirstFix
import cc.hafa.scenic.core.FollowTap
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.Regions
import cc.hafa.scenic.core.SEARCH_PIN_ZOOM
import cc.hafa.scenic.core.mapZoom
import cc.hafa.scenic.core.placeFirstFix
import cc.hafa.scenic.core.tapFollow

// The first fix's camera move and a found place's, and each followed fix's, as the web eases them.
private const val FLY_MS = 800
private const val FOLLOW_MS = 250

/**
 * The map screen's region, camera and following, with the web's rules for each: the first fix,
 * the follow button, the region the camera settles over, and a place found. A region change
 * closes the [trip] there.
 */
@Stable
internal class ScreenState(
    private val regions: Regions,
    private val launch: LaunchOptions,
    private val trip: TripState,
) {
    private val linkedRegion = launch.region?.let(regions::region) ?: launch.link.region(regions)
    private var firstFixSeen = false

    /** The active region. */
    var region by mutableStateOf(linkedRegion ?: regions.cities.first())
        private set

    /** The last camera move asked for. */
    var camera by mutableStateOf(initialCamera(launch, region, regions.cityZoom))
        private set

    /** Whether each fix moves the camera; off once a link or a launch placed the map. */
    var following by mutableStateOf(
        (launch.location || launch.fix != null) && !launch.link.placesTheMap && launch.camera == null,
    )

    /** The map's center when the camera last settled. */
    var lastCenter by mutableStateOf<GeoPoint?>(null)
        private set

    /** Where the camera last settled: its center and tile zoom, the share link's `at`. */
    var lastCamera: Pair<GeoPoint, Double> = camera.point to (camera.zoom?.plus(1) ?: regions.cityZoom)
        private set

    init {
        trip.region = region
    }

    /** A new map for the same session (after a rotation) starts where the last one's camera settled. */
    fun resume() {
        val (center, tileZoom) = lastCamera
        camera = CameraMove(center, mapZoom(tileZoom), camera.serial + 1)
    }

    /** Where searches in [within] rank from: the map's center inside it, else its center. */
    fun searchCenter(within: Region = region): GeoPoint = lastCenter?.takeIf(within::contains) ?: within.center

    private fun move(point: GeoPoint, tileZoom: Double?, minZoom: Double? = null, durationMs: Int = 0) {
        camera = CameraMove(point, tileZoom?.let(::mapZoom), camera.serial + 1, minZoom?.let(::mapZoom), durationMs)
    }

    /** Makes [next] the active region; a trip in the last one closes. */
    fun enter(next: Region) {
        if (next.id != region.id) {
            trip.leave(next)
            region = next
        }
    }

    /** The menu's region: a cut to its center, as the web's switcher does. */
    fun pickRegion(picked: Region) {
        following = false
        enter(picked)
        move(picked.center, regions.cityZoom)
    }

    /** A fix: the first places the map (`placeFirstFix`); later ones are eased to while following. */
    fun onFix(fix: GeoPoint) {
        if (!firstFixSeen) {
            firstFixSeen = true
            placeFirstFix(regions, fix, linkedRegion != null)?.let(::placeFirst)
        } else if (following && region.contains(fix)) {
            move(fix, null, durationMs = FOLLOW_MS)
        }
    }

    private fun placeFirst(first: FirstFix) {
        first.region?.let(::enter)
        first.target?.let { move(it, first.tileZoom, durationMs = FLY_MS) }
        following = first.follow
    }

    /** The follow button, with the fix if any; [ask] asks for the location again. */
    fun tapFollow(fix: GeoPoint?, ask: () -> Unit) {
        when (tapFollow(following, fix, fix?.let(region::contains) == true)) {
            FollowTap.LOCATE -> ask()
            FollowTap.RELEASE -> following = false
            FollowTap.ENGAGE -> fix?.let {
                following = true
                move(it, null, durationMs = FOLLOW_MS)
            }
            FollowTap.ENTER -> fix?.let {
                following = true
                enter(regions.nearest(it))
                move(it, null, durationMs = FLY_MS)
            }
        }
    }

    /** A place found: the camera goes to it, at tile zoom 16 or closer, and stops following. */
    fun showFound(point: GeoPoint) {
        following = false
        move(point, null, minZoom = SEARCH_PIN_ZOOM, durationMs = FLY_MS)
    }

    /**
     * The map's answers: taps for an armed pick, a card's line or badge, drops (which also drop
     * [model]'s route cache), a pan that stops following, the settled camera.
     */
    fun hooks(model: TripModel): MapHooks =
        MapHooks(
            onTap = trip::tap,
            onCard = { index -> if (!model.plan.replanning && model.chosen == null) model.choose(index) },
            onDrop = { kind, point ->
                following = false
                model.dropped(kind, point)
                trip.drop(kind, point)
            },
            onDrag = { following = false },
            onIdle = { center, view, tileZoom ->
                lastCenter = center
                lastCamera = center to tileZoom
                // Exactly one region in view is the one the reader is looking at.
                regions.inView(view).singleOrNull()?.let(::enter)
            },
        )
}

// The launch option's camera, the link's, the link's pin at its zoom, or the region whole.
private fun initialCamera(launch: LaunchOptions, region: Region, regionZoom: Double): CameraMove {
    val link = launch.link
    return launch.camera?.let { CameraMove(GeoPoint(it.lat, it.lng), mapZoom(it.tileZoom), 0) }
        ?: link.at?.let { CameraMove(it, mapZoom(link.atZoom ?: regionZoom), 0) }
        ?: link.pin?.let { CameraMove(it, mapZoom(SEARCH_PIN_ZOOM), 0) }
        ?: CameraMove(region.center, mapZoom(regionZoom), 0)
}
