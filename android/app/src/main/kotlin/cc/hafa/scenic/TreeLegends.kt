package cc.hafa.scenic

import android.content.Context
import android.util.Log
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.ffi.PollenRow
import cc.hafa.scenic.core.ffi.ScenicException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

private const val GENUS_COUNT = 12

/** Every genus of the wash shown, bit `id` per genus (the core's `ALL_GENERA`). */
const val ALL_GENERA: Int = (1 shl GENUS_COUNT) - 1

private const val POLLEN_OFF = "pollen-off"
private const val GENUS_COLLAPSED = "genus-collapsed"
private const val UNNAMED_KEY = "unnamed"
private const val WIND_REFRESH_MS = 60_000L

/** The trees the legends switch off: genera from the genus wash and the dots, keys from the pollen wash. */
data class TreeChoice(
    /** The genera shown, bit `id` per genus. */
    val genera: Int = ALL_GENERA,
    /** The pollen keys switched off. */
    val pollenOff: Set<String> = emptySet(),
    /** Whether the genus key is folded, which draws every tree in the canopy's mint. */
    val collapsed: Boolean = false,
) {
    /** Flips genus `id`. */
    fun toggleGenus(id: Int): TreeChoice = copy(genera = genera xor (1 shl id))

    /** Flips pollen `key`. */
    fun togglePollen(key: String): TreeChoice =
        copy(pollenOff = if (key in pollenOff) pollenOff - key else pollenOff + key)

    /** The genus ids shown, in order. */
    fun shownGenera(): List<Int> = (0 until GENUS_COUNT).filter { genera and (1 shl it) != 0 }
}

/**
 * The trees switched off and how to change them.
 * @property choice The trees switched off.
 * @property change Keeps a new choice.
 */
data class Trees(val choice: TreeChoice, val change: (TreeChoice) -> Unit)

/** The legends' choice, starting from what was kept or a link's pollen keys; all but the genera is kept. */
@Composable
fun rememberTrees(app: ScenicApplication, linked: Set<String>? = null): Trees {
    // A link's trees are kept, as the web's setPollenOff keeps them.
    var choice by retain("trees") {
        mutableStateOf(
            TreeChoice(
                pollenOff = linked?.also(app.pollenOff::save) ?: app.pollenOff.load(),
                collapsed = app.pollenOff.loadCollapsed(),
            ),
        )
    }
    return Trees(choice) { next ->
        choice = next
        app.pollenOff.save(next.pollenOff)
        app.pollenOff.saveCollapsed(next.collapsed)
    }
}

/** The pollen keys switched off and the genus key's fold, kept on the device as the web keeps them. */
class PollenOffStore(context: Context) {
    private val preferences = context.getSharedPreferences("pollen", Context.MODE_PRIVATE)

    /** The keys last saved off. */
    fun load(): Set<String> = preferences.getStringSet(POLLEN_OFF, null).orEmpty().toSet()

    /** Keeps `off`. */
    fun save(off: Set<String>) = preferences.edit { putStringSet(POLLEN_OFF, off) }

    /** Whether the genus key was last left folded. */
    fun loadCollapsed(): Boolean = preferences.getBoolean(GENUS_COLLAPSED, false)

    /** Keeps whether the genus key is folded. */
    fun saveCollapsed(collapsed: Boolean) = preferences.edit { putBoolean(GENUS_COLLAPSED, collapsed) }
}

/** Whether any tree legend shows for these layers in `region`. */
fun hasTreeLegend(region: Region, active: Set<String>): Boolean =
    listOf("genus", "pollen").any { it in active && region.offers(it) }

/** The keys of the tree layers `state` shows, genus then pollen, as map-shell.svelte stacks them. */
@Composable
fun TreeLegends(app: ScenicApplication, state: MapState, onTrees: (TreeChoice) -> Unit) {
    val region = state.region
    if ("genus" in state.active && region.offers("genus")) {
        RegionGenusLegend(app, region, state.dark, state.trees, onTrees)
    }
    if ("pollen" in state.active && region.offers("pollen")) {
        PollenLegend(app, region, state.epochMs, state.trees, onTrees)
    }
}

/**
 * One layer of the lens's key: its id, swatch, name, the strength it draws at, and whether it shows.
 * @property id The layer id.
 * @property color Its swatch.
 * @property name Its name.
 * @property strength The strength it draws at, 0 to 1.
 * @property on Whether it shows.
 */
data class LayerKeyRow(val id: String, val color: String, val name: String, val strength: Float, val on: Boolean)

/**
 * The lens's layer key over the map, as layer-list.svelte: the lens's own layers, then the extras, each a switch, on
 * the columns of the tree key under it; it is the only place a layer is hidden or shown.
 */
@Composable
fun LayerKey(own: List<LayerKeyRow>, extras: List<LayerKeyRow>, onOwn: (String) -> Unit, onExtra: (String) -> Unit) {
    if (own.isEmpty() && extras.isEmpty()) return
    LegendCard(title = null, action = null) {
        LegendGrid(own.map { it to onOwn } + extras.map { it to onExtra }) { (row, onToggle), modifier ->
            LegendRow(LegendItem(row.name, row.color, row.on, strength = row.strength), modifier, maxLines = 2) {
                onToggle(row.id)
            }
        }
    }
}

/**
 * The tree pollen key, as pollen-legend.svelte: the trees in flower first with where their
 * season stands, a tap switching one off, and the hour's wind; a date with nothing in flower says so.
 */
@Composable
private fun PollenLegend(
    app: ScenicApplication,
    region: Region,
    epochMs: Long,
    trees: TreeChoice,
    onTrees: (TreeChoice) -> Unit,
) {
    val day = epochMs / DAY_MS
    val rows by produceState(emptyList<PollenRow>(), region.id, day) {
        value = withContext(Dispatchers.IO) {
            try {
                app.overlays.pollenLegend(region.id, epochMs)
            } catch (error: ScenicException) {
                Log.w("ScenicLegend", "pollen legend for ${region.id}: ${error.message}")
                emptyList()
            }
        }
    }
    if (rows.isEmpty()) return
    // The hour's wind, read again as the clock or a forecast moves.
    var wind by remember { mutableStateOf("") }
    LaunchedEffect(region.id, epochMs) {
        while (true) {
            wind = withContext(Dispatchers.IO) { app.overlays.windLine() }
            delay(WIND_REFRESH_MS)
        }
    }
    val flowering = rows.any { it.phase != null }
    val keys = rows.map { it.key }
    val anyOn = keys.any { it !in trees.pollenOff }
    val action = if (flowering) {
        (if (anyOn) "Clear" else "All") to { onTrees(trees.copy(pollenOff = if (anyOn) keys.toSet() else emptySet())) }
    } else {
        null
    }
    LegendCard(title = "Tree pollen", action = action) {
        if (flowering) {
            for (row in rows) {
                val item = LegendItem(
                    row.common,
                    row.color,
                    on = row.key !in trees.pollenOff,
                    resting = row.phase == null && row.key != UNNAMED_KEY,
                    phase = row.phase,
                )
                LegendRow(item) { onTrees(trees.togglePollen(row.key)) }
            }
            Text(
                wind,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 4.dp, top = 6.dp),
            )
        } else {
            Text("No tree pollen on this date.", style = MaterialTheme.typography.bodySmall)
        }
    }
}
