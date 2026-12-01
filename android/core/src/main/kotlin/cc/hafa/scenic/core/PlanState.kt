package cc.hafa.scenic.core

private const val MINUTE_MS = 60_000L

/** A plan that answered: the sweep's [id] and its [trip], held until the next sweep lands. */
data class LandedPlan<Trip>(val id: Long, val trip: Trip)

/**
 * The sweep in flight and its first route, drawn only while no plan has landed.
 * @property id The sweep's id.
 * @property preview Its first route, once found.
 */
data class PendingPlan<Preview>(val id: Long, val preview: Preview?)

/**
 * The web's `plan-state.ts`: the plan on screen, the one being asked, and the departure captured
 * per ask, so a "now" that follows the wall clock never re-plans cards mid-read.
 */
data class PlanState<Trip, Preview>(
    /** The last plan that answered. */
    val landed: LandedPlan<Trip>? = null,
    /** The sweep running, if any. */
    val pending: PendingPlan<Preview>? = null,
    /** The departure of the last ask, floored to the minute; null before any. */
    val capturedAt: Long? = null,
) {
    /** The next state after [action]; every action but a capture and a clear is guarded on the sweep's id. */
    fun reduce(action: PlanAction<Trip, Preview>): PlanState<Trip, Preview> =
        when (action) {
            is PlanAction.Captured -> copy(capturedAt = planMinute(action.epochMs))
            is PlanAction.Started -> copy(pending = PendingPlan(action.id, null))
            is PlanAction.Previewed ->
                if (pending?.id == action.id) copy(pending = pending.copy(preview = action.preview)) else this
            // A sweep no longer pending was closed or overtaken, so its routes answer nothing.
            is PlanAction.Landed ->
                if (pending?.id == action.id) {
                    copy(landed = LandedPlan(action.id, action.trip), pending = null)
                } else {
                    this
                }
            is PlanAction.Failed -> if (pending?.id == action.id) copy(pending = null) else this
            is PlanAction.Cleared -> PlanState()
        }

    /** The first route of a first sweep, which stands in for the cards until they land. */
    val preview: Preview? get() = if (landed == null) pending?.preview else null

    /** Whether cards are showing while a newer sweep runs, which dims them. */
    val replanning: Boolean get() = landed != null && pending != null
}

/** What happens to a plan. */
sealed interface PlanAction<out Trip, out Preview> {
    /**
     * A departure was captured for the next ask.
     * @property epochMs The departure.
     */
    data class Captured(val epochMs: Long) : PlanAction<Nothing, Nothing>

    /** Sweep [id] was asked. */
    data class Started(val id: Long) : PlanAction<Nothing, Nothing>

    /**
     * Sweep [id] found its full-weight route.
     * @property preview The route.
     */
    data class Previewed<Preview>(val id: Long, val preview: Preview) : PlanAction<Nothing, Preview>

    /** Sweep [id] answered with [trip]. */
    data class Landed<Trip>(val id: Long, val trip: Trip) : PlanAction<Trip, Nothing>

    /** Sweep [id] failed or was overtaken. */
    data class Failed(val id: Long) : PlanAction<Nothing, Nothing>

    /** The trip closed: everything goes. */
    data object Cleared : PlanAction<Nothing, Nothing>
}

/** The departure an ask at [epochMs] plans for: the minute it falls in, as the web's `planClock`. */
fun planMinute(epochMs: Long): Long = Math.floorDiv(epochMs, MINUTE_MS) * MINUTE_MS

/**
 * What a plan is asked for; a plan runs whenever this changes while both ends exist. Names are
 * left out, so a renamed end asks nothing; the trees switched off count only for a lens pricing
 * pollen, as do [wind]'s changes of the winds the last plan read; [serial] counts asks made on
 * purpose (Back from a card, a dropped end) that change nothing else.
 */
data class PlanAsk(
    /** Where the walk starts. */
    val start: GeoPoint,
    /** Where it goes. */
    val dest: GeoPoint,
    /** The lens id. */
    val lens: String,
    /** The switches. */
    val toggles: Toggles,
    /** The pollen trees switched off, empty unless the lens prices pollen. */
    val pollenOff: Set<String>,
    /** How often the winds the last plan read have changed, zero unless the lens prices pollen. */
    val wind: Int,
    /** The asks made on purpose so far. */
    val serial: Int,
) {
    /** Makes asks. */
    companion object {
        /** The ask for these ends and settings, or null while an end is missing. */
        @Suppress("LongParameterList") // one per thing that re-plans, as the web's triggers
        fun of(
            ends: Pair<GeoPoint, GeoPoint>?,
            lens: String,
            toggles: Toggles,
            pricesPollen: Boolean,
            pollenOff: Set<String>,
            wind: Int,
            serial: Int,
        ): PlanAsk? =
            ends?.let { (start, dest) ->
                PlanAsk(
                    start,
                    dest,
                    lens,
                    toggles,
                    if (pricesPollen) pollenOff else emptySet(),
                    if (pricesPollen) wind else 0,
                    serial,
                )
            }
    }
}

/**
 * Whether going from [previous] to [next] takes a new departure: anything but the pollen trees or
 * the wind changed, as the web recaptures on an end, lens, switch or Back but not on a re-plan
 * for the trees or a forecast.
 */
fun recaptures(previous: PlanAsk?, next: PlanAsk): Boolean =
    previous == null || previous.copy(pollenOff = next.pollenOff, wind = next.wind) != next

/** What the plans do when the ask changes. */
enum class PlanStep {
    /** Nothing: the plan on screen still answers, or no new one can be asked. */
    KEEP,

    /** The destination went: everything goes. */
    CLEAR,

    /** A new plan is asked. */
    ASK,
}

/**
 * What going from [previous] to [next] does, as the web's lens deck: everything goes only once
 * the destination does ([hasDest] false); an ask gone for any other reason (the start vanished,
 * an end outside the region) keeps the plan that landed.
 */
fun planStep(previous: PlanAsk?, next: PlanAsk?, hasDest: Boolean): PlanStep =
    if (next == null) {
        if (hasDest) PlanStep.KEEP else PlanStep.CLEAR
    } else if (next == previous) {
        PlanStep.KEEP
    } else {
        PlanStep.ASK
    }

/**
 * The web's `routedWinds`: the winds the last pollen-pricing plan was made with, so a forecast
 * landing re-plans only when the winds at that plan's start change.
 */
class RoutedWinds<Winds> {
    private var read: (() -> Winds)? = null
    private var routed: Winds? = null

    /**
     * A plan landed, made with [winds]; [read] reads them again at its start, null for a plan that
     * prices no pollen. True when a forecast that landed while it planned has changed them already.
     */
    fun planned(winds: Winds, read: (() -> Winds)?): Boolean {
        this.read = read
        routed = winds
        return landed()
    }

    /** The plan was dropped: no forecast re-plans it. */
    fun forget() {
        read = null
        routed = null
    }

    /** A forecast landed: whether the plan's winds changed, which are then kept as its own. */
    fun landed(): Boolean {
        val now = read?.invoke() ?: return false
        return if (now == routed) {
            false
        } else {
            routed = now
            true
        }
    }
}

/**
 * The web's `framedDest`: the first route to a new destination is framed once, never a re-plan to
 * it, nor a destination the link's own camera already frames ([preframed]), until it is cleared.
 */
class DestFraming(preframed: GeoPoint?) {
    private var framed: GeoPoint? = preframed

    /** Whether the route to [dest] is framed now; true once per destination. */
    fun frames(dest: GeoPoint): Boolean =
        if (dest == framed) {
            false
        } else {
            framed = dest
            true
        }

    /** The destination was dropped at [dest] by hand, which is never framed. */
    fun hold(dest: GeoPoint) {
        framed = dest
    }

    /** The destination was cleared, so the next one is framed even at the same point. */
    fun clear() {
        framed = null
    }
}

/** A chosen card's index while the plan has that card, else none (`selection.ts:clampSelection`). */
fun clampSelection(selected: Int?, cardCount: Int): Int? = selected?.takeIf { it in 0 until cardCount }

/**
 * Whether going from [previous] to [next] clears the chosen card: an end moved, or the lens or a
 * switch changed. The first ask keeps it, so a link's card survives its ends arriving.
 */
fun clearsChoice(previous: PlanAsk?, next: PlanAsk?): Boolean =
    if (previous == null) {
        false
    } else if (next == null) {
        true
    } else {
        previous.start != next.start ||
            previous.dest != next.dest ||
            previous.lens != next.lens ||
            previous.toggles != next.toggles
    }
