package cc.hafa.scenic.core

/** How long the History layer waits after its streets change before it is drawn again, the web's `SETTLE_MS`. */
const val WALKS_SETTLE_MS = 2000L

/** How long the phone must sense its owner still, with the fixes not moving, before a background walk ends. */
const val STILL_ENDS_MS = 3L * 60 * 1000

/** How long the phone must sense a vehicle or a bicycle before a background walk ends. */
const val RIDE_ENDS_MS = 30L * 1000

/** How long a background walk lasts with neither a walking reading nor movement in the fixes. */
const val QUIET_ENDS_MS = 10L * 60 * 1000

/** The longest a background walk lasts. */
const val LONGEST_WALK_MS = 3L * 60 * 60 * 1000

/** The line under "Remember where I walk", as the web's Settings words it. */
fun walksCountLine(count: Int): String =
    when (count) {
        0 -> "Nothing remembered yet"
        1 -> "1 block remembered"
        else -> "$count blocks remembered"
    }

/** One step of the flow that "Remember where I walk" starts, in the order it is asked. */
enum class WalkAsk {
    /** The location, as the map asks for it. */
    LOCATION,

    /** The in-app disclosure Google Play requires before the background location ask. */
    DISCLOSURE,

    /** Physical activity, so the phone can say when its owner walks. */
    ACTIVITY,

    /** "Allow all the time". */
    BACKGROUND,

    /** The notification shown while a walk is remembered. */
    NOTIFICATIONS,
}

/**
 * What the phone allows "Remember where I walk".
 * @property location Precise location.
 * @property activity Physical activity.
 * @property background Location all the time.
 * @property notifications Notifications.
 * @property playServices Google Play services, which senses walking.
 */
data class WalkAccess(
    val location: Boolean,
    val activity: Boolean,
    val background: Boolean,
    val notifications: Boolean,
    val playServices: Boolean,
) {
    /** Whether walks are remembered with the app closed too; any refusal leaves only the app open. */
    val inBackground: Boolean
        get() = playServices && location && activity && background && notifications

    /**
     * The asks the switch's flow makes, in order: the location; then, with Play services, the
     * disclosure until both activity and all-the-time are held, each of those, and notifications.
     */
    fun asks(): List<WalkAsk> =
        buildList {
            if (!location) add(WalkAsk.LOCATION)
            if (playServices) {
                if (!activity || !background) add(WalkAsk.DISCLOSURE)
                if (!activity) add(WalkAsk.ACTIVITY)
                if (!background) add(WalkAsk.BACKGROUND)
                if (!notifications) add(WalkAsk.NOTIFICATIONS)
            }
        }
}

/** What the phone senses its owner doing, from its activity transitions. */
enum class Movement {
    /** On foot, walking. */
    WALKING,

    /** On foot, running. */
    RUNNING,

    /** Not moving. */
    STILL,

    /** In a car, bus or train. */
    VEHICLE,

    /** On a bicycle. */
    BICYCLE,
}

/** How far the fixes must move for a walk to read as moving, in meters. */
const val MOVE_METERS = 20.0

/** The least sure a fix may be, in meters, to say where the walk is: the walk matcher's own bound. */
const val SURE_METERS = 30.0

/**
 * When a walk is remembered with the app closed, the rule iOS shares: from the phone sensing
 * walking or running inside a region until the first of [STILL_ENDS_MS] sensing stillness with the fixes not
 * moving, [RIDE_ENDS_MS] sensing a vehicle or a bicycle, [QUIET_ENDS_MS] with neither a walking
 * reading nor movement, [LONGEST_WALK_MS] in all, a sure fix outside every region, or a stop (the
 * switch off, the notification's Stop). Stillness alone never ends it, so a phone that misreads a
 * walk as still does not cut it short while the fixes move.
 * @property recording Whether a walk is being remembered.
 * @property startedAt When it started, in the clock the events carry.
 * @property onFootAt When the phone last sensed walking or running.
 * @property stillSince When the phone sensed stillness, since its last other reading.
 * @property ridingSince When the phone sensed a vehicle or a bicycle, since its last other reading.
 * @property anchor Where the fixes last showed movement.
 * @property movedAt When they did.
 */
data class WalkRecording(
    val recording: Boolean = false,
    val startedAt: Long = 0,
    val onFootAt: Long = 0,
    val stillSince: Long? = null,
    val ridingSince: Long? = null,
    val anchor: GeoPoint? = null,
    val movedAt: Long? = null,
) {
    /**
     * After the phone sensed [movement] at [atMs]; a walk starts only where [allowed] and with the
     * phone's last known place [inRegion].
     */
    fun moved(movement: Movement, atMs: Long, allowed: Boolean, inRegion: Boolean): WalkRecording =
        when {
            !recording && (movement == Movement.WALKING || movement == Movement.RUNNING) ->
                if (allowed && inRegion) WalkRecording(recording = true, startedAt = atMs, onFootAt = atMs) else this
            !recording -> this
            else -> when (movement) {
                Movement.WALKING, Movement.RUNNING ->
                    if (allowed) copy(onFootAt = atMs, stillSince = null, ridingSince = null) else WalkRecording()
                Movement.STILL -> copy(stillSince = stillSince ?: atMs, ridingSince = null)
                Movement.VEHICLE, Movement.BICYCLE -> copy(stillSince = null, ridingSince = ridingSince ?: atMs)
            }
        }

    /**
     * After a fix at [point], [accuracy] meters sure (infinite when the phone gives none), taken at
     * [atMs]: a sure one outside every region ([inside] false) ends the walk, and one [MOVE_METERS]
     * from the last movement is movement.
     */
    fun fixed(point: GeoPoint, accuracy: Double, inside: Boolean, atMs: Long): WalkRecording {
        val sure = accuracy <= SURE_METERS
        val last = anchor
        return when {
            !recording -> this
            sure && !inside -> WalkRecording()
            sure && (last == null || metersBetween(last, point) >= MOVE_METERS) ->
                copy(anchor = point, movedAt = atMs)
            else -> this
        }
    }

    /** At [nowMs]: the walk ends once a deadline has passed. */
    fun at(nowMs: Long): WalkRecording = if (endsAt?.let { nowMs >= it } == true) WalkRecording() else this

    /** The earliest deadline that ends the walk if nothing changes first; null when none is recording. */
    val endsAt: Long?
        get() {
            if (!recording) return null
            val moved = movedAt ?: Long.MIN_VALUE
            return listOfNotNull(
                stillSince?.let { maxOf(it, moved) + STILL_ENDS_MS },
                ridingSince?.let { it + RIDE_ENDS_MS },
                maxOf(onFootAt, moved) + QUIET_ENDS_MS,
                startedAt + LONGEST_WALK_MS,
            ).min()
        }
}

/** How old the phone's last known place may be to say where a walk starts. */
const val PLACE_FRESH_MS = 10L * 60 * 1000

/** Where a walk sensed in the background starts, as far as the phone knows. */
enum class StartPlace {
    /** Inside a region: the walk starts. */
    INSIDE,

    /** Outside every region: no walk starts. */
    OUTSIDE,

    /** Unknown or stale: one current fix decides. */
    ASK,
}

/**
 * Where a walk starts from the phone's last known place, [lastAgeMs] old (null with none) and
 * [lastInRegion] or not: a place more than [PLACE_FRESH_MS] old, or none, asks for a current fix.
 */
fun startPlace(lastAgeMs: Long?, lastInRegion: Boolean): StartPlace =
    when {
        lastAgeMs == null || lastAgeMs > PLACE_FRESH_MS -> StartPlace.ASK
        lastInRegion -> StartPlace.INSIDE
        else -> StartPlace.OUTSIDE
    }

/** The disclosure's closing line: only what the flow asks next. */
fun disclosureNext(access: WalkAccess): String =
    when {
        !access.activity && !access.background -> "Next, allow physical activity, then choose \"Allow all the time\"."
        !access.activity -> "Next, allow physical activity."
        else -> "Next, choose \"Allow all the time\"."
    }
