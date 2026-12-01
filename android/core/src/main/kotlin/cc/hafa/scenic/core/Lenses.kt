package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** One lens of the web's main page, as `shared/fixtures/lenses.json` describes it. */
data class Lens(
    /** The lens id, such as `naturalist`. */
    val id: String,
    /** The name its chip shows. */
    val name: String,
    /** Its accent, as CSS hex. */
    val color: String,
    /** The overlays it draws, in order. */
    val overlays: List<String>,
    /** The routing factors a region must answer for the lens to show. */
    val needs: List<String>,
    /** Shown only on a day something is in flower. */
    val seasonal: Boolean,
)

/** What the map shows in lens mode: the lens, its layers hidden by the reader, the extras switched on. */
data class LensChoice(
    /** The lens chosen; a region or day without it shows its first lens instead. */
    val lens: String,
    /** The layers hidden, by lens id. */
    val hidden: Map<String, Set<String>> = emptyMap(),
    /** The extras switched on, shared by every lens. */
    val extras: Set<String> = emptySet(),
) {
    /** The choice with `overlay` hidden or shown again in `lens`. */
    fun toggleLayer(lens: String, overlay: String): LensChoice =
        copy(hidden = hidden + (lens to toggled(hidden[lens].orEmpty(), overlay)))

    /** The choice with the extra `overlay` switched on or off. */
    fun toggleExtra(overlay: String): LensChoice = copy(extras = toggled(extras, overlay))

    private fun toggled(ids: Set<String>, id: String): Set<String> = if (id in ids) ids - id else ids + id
}

/** The History layer: this device's walks, offered where the switch is on and some are remembered. */
const val WALKS = "walks"

private const val FAMILIAR = "familiar"

// Answerable everywhere: the core shelters under the canopy without sheds, so Rain works outside NYC.
private val UNGATED = setOf("tree", "shade", "shelter", "highway")

/**
 * The web's lenses (`web/src/lenses/lenses.ts`): which a region offers on a day, and the overlays
 * a lens choice shows. Read from `lenses.json` and the factor gating of `factors.json`.
 */
class Lenses(
    /** Every lens, in bar order. */
    val all: List<Lens>,
    /** The lens shown before the reader picks one. */
    val defaultId: String,
    /** Overlays offered after every lens's own and off until switched on. */
    val extras: List<String>,
    // The overlay a factor needs the region to carry, by factor key.
    private val factorOverlays: Map<String, String?>,
) {
    /** Every overlay a lens or an extra can show. */
    val layers: List<String> = (all.flatMap(Lens::overlays) + extras).distinct()

    /** A lens by id, or `null`. */
    fun byId(id: String): Lens? = all.firstOrNull { it.id == id }

    /**
     * Whether `region` answers routing `factor`, as the web's `cityFactors`; walked streets only
     * where [walksHere], the switch on and some street there remembered.
     */
    fun answers(region: Region, factor: String, walksHere: Boolean = false): Boolean {
        val overlay = factorOverlays[factor]
        return when {
            factor !in factorOverlays -> true
            // This device's walks answer it, not the region's data.
            factor == FAMILIAR -> walksHere
            factor in UNGATED || overlay == null -> true
            else -> region.offers(overlay)
        }
    }

    /**
     * The lenses `region` offers, as `lensesForCity`: those whose every need it answers, a seasonal
     * one only when `inSeason` says so, each cut to the overlays the region carries.
     */
    fun forRegion(region: Region, inSeason: () -> Boolean): List<Lens> =
        all.filter { lens -> lens.needs.all { answers(region, it) } && (!lens.seasonal || inSeason()) }
            .map { lens -> lens.copy(overlays = lens.overlays.filter(region::offers)) }

    /** The lens shown for `id` among `offered`: that one, else the first, as `lensForCity`. */
    fun resolve(offered: List<Lens>, id: String): Lens? =
        offered.firstOrNull { it.id == id } ?: offered.firstOrNull() ?: byId(defaultId)

    /** The extras `region` offers, as `lensExtrasForCity`: History only where [walksHere]. */
    fun extrasFor(region: Region, walksHere: Boolean = false): List<String> =
        extras.filter { if (it == WALKS) walksHere else region.offers(it) }

    /** The overlays shown, as `shownLensOverlays`: the lens's own less the hidden, then the extras on. */
    fun shown(region: Region, lens: Lens, choice: LensChoice, walksHere: Boolean = false): List<String> =
        lens.overlays.filter { it !in choice.hidden[lens.id].orEmpty() } +
            extrasFor(region, walksHere).filter { it in choice.extras }

    /** Reads the lens tables. */
    companion object {
        /** Reads `lenses.json` and `factors.json`. */
        fun parse(lenses: String, factors: String): Lenses {
            val root = Json.parseToJsonElement(lenses).jsonObject
            val factorOverlays = Json.parseToJsonElement(factors).jsonObject.getValue("factors").jsonArray
                .associate { element ->
                    val factor = element.jsonObject
                    factor.getValue("key").jsonPrimitive.content to factor["overlay"]?.jsonPrimitive?.content
                }
            return Lenses(
                all = root.getValue("lenses").jsonArray.map { element ->
                    val lens = element.jsonObject
                    Lens(
                        id = lens.getValue("id").jsonPrimitive.content,
                        name = lens.getValue("name").jsonPrimitive.content,
                        color = lens.getValue("color").jsonPrimitive.content,
                        overlays = lens.getValue("overlays").jsonArray.map { it.jsonPrimitive.content },
                        needs = lens.getValue("needs").jsonArray.map { it.jsonPrimitive.content },
                        seasonal = lens["seasonal"]?.jsonPrimitive?.boolean ?: false,
                    )
                },
                defaultId = root.getValue("default").jsonPrimitive.content,
                extras = root.getValue("extras").jsonArray.map { it.jsonPrimitive.content },
                factorOverlays = factorOverlays,
            )
        }
    }
}

/** Whether routes seek the sun, the shade, or neither. */
enum class Sun {
    /** Seek the sun. */
    SUN,

    /** Seek the shade. */
    SHADE,

    /** Neither. */
    NEUTRAL,
}

/** How hard routes avoid climbing. */
enum class Hills {
    /** Hills ignored. */
    ANY,

    /** Fewer hills. */
    SOME,

    /** Avoid hills. */
    NONE,
}

/** Whether routes prefer streets this device has walked, ones it hasn't, or neither. */
enum class Familiar {
    /** Prefer streets walked before. */
    FAMILIAR,

    /** Prefer streets not walked yet. */
    NEW,

    /** Neither. */
    NEUTRAL,
}

/** The routing switches beside the lens row, as the web's `Toggles`; the defaults are its `DEFAULT_TOGGLES`. */
data class Toggles(
    /** The sun switch. */
    val sun: Sun = Sun.NEUTRAL,
    /** The hills switch. */
    val hills: Hills = Hills.ANY,
    /** Whether a route may cross by ferry. */
    val ferries: Boolean = true,
    /** The walked-streets switch. */
    val familiar: Familiar = Familiar.NEUTRAL,
) {
    /** The switches with the sun moved to its next state. */
    fun cycleSun(): Toggles = copy(sun = Sun.entries.next(sun))

    /** The switches with the hills moved to their next state. */
    fun cycleHills(): Toggles = copy(hills = Hills.entries.next(hills))

    /** The switches with the walked streets moved to their next state. */
    fun cycleFamiliar(): Toggles = copy(familiar = Familiar.entries.next(familiar))

    /** The switches with ferries allowed or barred. */
    fun flipFerries(): Toggles = copy(ferries = !ferries)

    /**
     * The switches a plan is priced by: walked streets neutral unless [walksHere], as the web
     * weighs them only where the city answers `familiar`; the reader's choice is kept.
     */
    fun priced(walksHere: Boolean): Toggles = if (walksHere) this else copy(familiar = Familiar.NEUTRAL)
}

private fun <Value> List<Value>.next(current: Value): Value = this[(indexOf(current) + 1) % size]
