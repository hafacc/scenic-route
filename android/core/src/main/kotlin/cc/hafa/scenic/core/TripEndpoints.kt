package cc.hafa.scenic.core

/** How far a live start may drift before the route starts from the new fix, as the web's `RESNAP_METERS`. */
const val RESNAP_METERS = 25.0

/** The tile zoom the camera goes to on the first fix inside a region. */
const val LOCATED_ZOOM = 16.0

/** The tile zoom a found place is shown at, at least. */
const val SEARCH_PIN_ZOOM = 16.0

/** The tile zoom a region opens at, whole. */
const val REGION_ZOOM = 13.0

/** The name a tapped or dropped point has until the reverse lookup names it. */
const val DROPPED_PIN = "Dropped pin"

/**
 * A trip's end or the search pin: a point and its name (null when there is none yet).
 * @property point Where it is.
 * @property label Its name, null when there is none yet.
 */
data class Place(val point: GeoPoint, val label: String?)

/**
 * What the route starts from, and the fix a live start was taken at (null for a named start).
 * @property point What the route starts from.
 * @property basis The fix a live start was taken at.
 */
data class StartHold(val point: GeoPoint?, val basis: GeoPoint?)

/** No start at all. */
val NO_START = StartHold(null, null)

/**
 * A named start wins; a live one is chased only past [RESNAP_METERS], so the fix's jitter doesn't
 * plan again (`shell-logic.ts:resolveStart`). [live] is a fix inside the active region, or null.
 */
fun resolveStart(held: StartHold, manualStart: GeoPoint?, live: GeoPoint?): StartHold =
    if (manualStart != null) {
        val same = held.point == manualStart
        if (same && held.basis == null) held else StartHold(manualStart, null)
    } else if (live == null) {
        if (held.point == null) held else NO_START
    } else if (held.basis == null || metersBetween(held.basis, live) > RESNAP_METERS) {
        StartHold(live, live)
    } else {
        held
    }

/** The live fix to pin as the start: there is a destination and no named start (`liveStartToPin`). */
fun liveStartToPin(dest: GeoPoint?, manualStart: GeoPoint?, live: GeoPoint?): GeoPoint? =
    if (dest != null && manualStart == null) live else null

/**
 * A trip's endpoints in one region, as the web's `EndpointsKey`: strings, so a renamed end compares equal.
 * @property start The start, as text.
 * @property dest The destination, as text.
 */
data class EndpointsKey(val start: String?, val dest: String)

/**
 * Whether the endpoints moved from [previous] to [next], which clears a chosen card; a start
 * appearing is not a move, since the live fix is pinned as one (`selection.ts:endpointsMoved`).
 */
fun endpointsMoved(previous: EndpointsKey?, next: EndpointsKey?): Boolean =
    if (previous == null) {
        false
    } else if (next == null) {
        true
    } else {
        next.dest != previous.dest || (previous.start != null && previous.start != next.start)
    }

/**
 * A trip's start and destination, with the rules of the web's `shell-logic.ts` and
 * `map-shell.svelte`: a destination pins the live fix as the start, swap and clear, names that
 * land only where they were asked, and the routing card that stays open until it is closed.
 *
 * Immutable: each change returns the next value. [settle] applies the live fix after every change.
 */
// One step per rule of the web's endpoint logic.
@Suppress("TooManyFunctions")
data class TripEndpoints(
    /** The start the reader set, or the pinned fix; null routes from the live fix. */
    val manualStart: Place? = null,
    /** The destination. */
    val dest: Place? = null,
    /** Once a destination is set the routing card stays open, even with the destination cleared, until closed. */
    val directionsOpen: Boolean = false,
    /** What the route starts from now. */
    val held: StartHold = NO_START,
) {
    /** Whether the sheet shows the start and destination fields. */
    val routing: Boolean get() = dest != null || directionsOpen

    /** The point a plan starts from, or null while there is none. */
    val start: GeoPoint? get() = held.point

    /** Both ends, when a plan can be asked for. */
    val pair: Pair<GeoPoint, GeoPoint>? get() = start?.let { from -> dest?.let { from to it.point } }

    /** The key the chosen card is kept by. */
    val key: EndpointsKey?
        get() = dest?.let { EndpointsKey(manualStart?.point?.let(::pointKey), pointKey(it.point)) }

    /** Sets the destination, which opens the routing card. */
    fun withDest(place: Place): TripEndpoints = copy(dest = place, directionsOpen = true)

    /** Opens the routing card with no destination yet, as shared text does while it is looked up. */
    fun openRouting(): TripEndpoints = copy(directionsOpen = true)

    /** Sets a named start. */
    fun withStart(place: Place): TripEndpoints = copy(manualStart = place)

    /** Clears the destination; the card stays open. */
    fun clearDest(): TripEndpoints = copy(dest = null)

    /** Clears the start, so the live fix is the start again (and is pinned, with a destination). */
    fun clearStart(): TripEndpoints = copy(manualStart = null)

    /** Destination and start change places; with no named start the destination becomes the start. */
    fun swap(): TripEndpoints = copy(manualStart = dest, dest = manualStart)

    /** The web's X, or a region change: everything goes. */
    fun close(): TripEndpoints = TripEndpoints()

    /** Names the start or the destination, if it is still at [at]. */
    fun relabel(end: TripEnd, at: GeoPoint, label: String): TripEndpoints =
        when (end) {
            TripEnd.START -> copy(manualStart = manualStart.relabeled(at, label))
            TripEnd.DEST -> copy(dest = dest.relabeled(at, label))
        }

    /**
     * Applies the live fix ([live]: inside the active region, else null): pins it as the start
     * when there is a destination and no named start, then resolves the start. The returned
     * [Settled.pinned] is the point just pinned, to be named by the reverse lookup.
     */
    fun settle(live: GeoPoint?): Settled {
        val pin = liveStartToPin(dest?.point, manualStart?.point, live)
        val pinned = if (pin != null) copy(manualStart = Place(pin, DROPPED_PIN)) else this
        val held = resolveStart(pinned.held, pinned.manualStart?.point, live)
        return Settled(if (held == pinned.held) pinned else pinned.copy(held = held), pin)
    }

    /** The start field's text: the named start, else "My location" while a usable fix exists, else none. */
    fun startText(hasFix: Boolean): String? = manualStart?.label ?: if (hasFix) MY_LOCATION else null

    /** Whether the sheet says to set a start: none named and no usable fix. */
    fun needsStart(hasFix: Boolean): Boolean = manualStart == null && !hasFix
}

/** The error for an end outside [region], which a route cannot leave; null when both are inside. */
fun TripEndpoints.outsideError(region: Region): String? {
    val outside = listOfNotNull(start, dest?.point).any { !region.contains(it) }
    return if (outside) outsideMessage(region) else null
}

/**
 * The endpoints after [TripEndpoints.settle], and the fix it pinned as the start, if it did.
 * @property endpoints The endpoints.
 * @property pinned The fix pinned as the start, if one was.
 */
data class Settled(val endpoints: TripEndpoints, val pinned: GeoPoint?)

/** Which end of a trip. */
enum class TripEnd {
    /** The start. */
    START,

    /** The destination. */
    DEST,
}

/** The start row's text and the start field's placeholder while a fix exists. */
const val MY_LOCATION = "My location"

/** "That point is outside {region}, and a route cannot leave it." */
fun outsideMessage(region: Region): String =
    "That point is outside ${region.nameInSentence}, and a route cannot leave it."

/** A place renamed [label] if it is still at [at], as the web's `relabel`. */
fun Place?.relabeled(at: GeoPoint, label: String): Place? =
    if (this != null && point == at) copy(label = label) else this

private fun pointKey(point: GeoPoint): String = "${point.lat},${point.lng}"

/** What a tap on the follow button does (`shell-logic.ts:tapFollow`). */
enum class FollowTap {
    /** No fix: ask for one. */
    LOCATE,

    /** Stop following. */
    RELEASE,

    /** Follow the fix. */
    ENGAGE,

    /** The fix is outside the active region: switch to its region and follow. */
    ENTER,
}

/** What a tap on follow does, from whether it is [following], the [fix] and whether the fix is [routable]. */
fun tapFollow(following: Boolean, fix: GeoPoint?, routable: Boolean): FollowTap =
    if (fix == null) {
        FollowTap.LOCATE
    } else if (!routable) {
        FollowTap.ENTER
    } else if (following) {
        FollowTap.RELEASE
    } else {
        FollowTap.ENGAGE
    }

/**
 * Where the first fix moves the map: a region and a camera (tile zoom), and whether to follow.
 * @property region The region to enter.
 * @property target Where the camera goes.
 * @property tileZoom The zoom it goes to.
 * @property follow Whether following stays on.
 */
data class FirstFix(val region: Region?, val target: GeoPoint?, val tileZoom: Double, val follow: Boolean)

/**
 * The first fix (`shell-logic.ts:placeFirstFix`): inside a region with no linked region, that
 * region at the fix, followed; outside every region, the nearest whole and unfollowed (unless a
 * link placed the map, which stays); null leaves everything as it is.
 */
fun placeFirstFix(regions: Regions, fix: GeoPoint, linkedRegion: Boolean): FirstFix? {
    val nearest = regions.nearest(fix)
    return if (!nearest.contains(fix)) {
        if (linkedRegion) {
            FirstFix(null, null, REGION_ZOOM, follow = false)
        } else {
            FirstFix(nearest, nearest.center, REGION_ZOOM, follow = false)
        }
    } else if (!linkedRegion) {
        FirstFix(nearest, fix, LOCATED_ZOOM, follow = true)
    } else {
        null
    }
}
