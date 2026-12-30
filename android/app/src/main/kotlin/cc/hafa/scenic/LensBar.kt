package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import cc.hafa.scenic.core.Familiar
import cc.hafa.scenic.core.Hills
import cc.hafa.scenic.core.Lens
import cc.hafa.scenic.core.Sun
import cc.hafa.scenic.core.Toggles
import cc.hafa.scenic.core.cssColor

// Each lens's glyph, web/src/lenses/icons.ts drawn from the web's own paths.
private val LENS_ICONS = mapOf(
    "naturalist" to R.drawable.ic_tree_fill,
    "rain" to R.drawable.ic_umbrella,
    "historic" to R.drawable.ic_maps_home_work,
    "streetlife" to R.drawable.ic_storefront,
    "pollen" to R.drawable.ic_grain,
)

/** A color per theme, as the web's Tailwind pairs. */
private data class Themed(val light: Long, val dark: Long) {
    fun of(dark: Boolean): Color = Color(if (dark) this.dark else light)
}

private val GRAY = Themed(0xFF94A3B8, 0xFF64748B)
private val HILL = Themed(0xFF966C5C, 0xFFC29684)
private val WALK = Themed(0xFF4F46E5, 0xFF818CF8)

// An unnamed lens chip's side, and the gap between chips and between a chip's glyph and name.
private val CHIP_SIDE = 32.dp
private val CHIP_GAP = 4.dp

/** What a switch shows in one state: its glyph, tint and name. */
private data class SwitchFace(@param:DrawableRes val icon: Int, val tint: Themed, val label: String)

private fun sunFace(sun: Sun) = when (sun) {
    Sun.SUN -> SwitchFace(R.drawable.ic_wb_sunny, Themed(0xFFF59E0B, 0xFFFBBF24), "Walk in the sun")
    Sun.SHADE -> SwitchFace(R.drawable.ic_wb_shade, Themed(0xFF0284C7, 0xFF38BDF8), "Walk in the shade")
    Sun.NEUTRAL -> SwitchFace(R.drawable.ic_wb_twilight, GRAY, "Sun and shade ignored")
}

private fun hillFace(hills: Hills) = when (hills) {
    Hills.ANY -> SwitchFace(R.drawable.ic_terrain, GRAY, "Hills ignored")
    Hills.SOME -> SwitchFace(R.drawable.ic_outline_terrain, HILL, "Fewer hills")
    Hills.NONE -> SwitchFace(R.drawable.ic_mountain_off, HILL, "Avoid hills")
}

private fun familiarFace(familiar: Familiar) = when (familiar) {
    Familiar.FAMILIAR -> SwitchFace(R.drawable.ic_history, WALK, "Prefer streets in your history")
    Familiar.NEW -> SwitchFace(R.drawable.ic_explore, WALK, "Prefer streets not in your history")
    Familiar.NEUTRAL -> SwitchFace(R.drawable.ic_history, GRAY, "History ignored")
}

private fun ferryFace(allowed: Boolean) = if (allowed) {
    SwitchFace(R.drawable.ic_directions_boat, Themed(0xFF2563EB, 0xFF60A5FA), "Ferries allowed")
} else {
    SwitchFace(R.drawable.ic_directions_boat, GRAY, "Ferries barred")
}

/**
 * The routing factors a region answers, which decide the switches the bar shows.
 * @property shade Sun and shade.
 * @property hill Hills.
 * @property familiar Walked streets.
 * @property ferry Ferries.
 */
data class SwitchesOffered(val shade: Boolean, val hill: Boolean, val familiar: Boolean, val ferry: Boolean)

/** The lens bar's state: the lenses, the one shown, the switches and what each tap does. */
class LensBarState(
    /** The lenses the region offers. */
    val lenses: List<Lens>,
    /** The lens shown. */
    val active: String,
    /** The switches the region answers. */
    val offered: SwitchesOffered,
    /** The switches' states. */
    val toggles: Toggles,
    /** Picks a lens. */
    val onLens: (String) -> Unit,
    /** Changes the switches. */
    val onToggles: (Toggles) -> Unit,
)

/**
 * The sheet's first row, as lens-bar.svelte in the web's phone panel: the lens row, then beside a
 * divider the routing switches the region answers, which never scroll away; [end], a trip's buttons,
 * follows them. Beside a trip's buttons the chosen lens drops its name when the lenses do not all fit.
 */
@Composable
fun LensBar(state: LensBarState, dark: Boolean, modifier: Modifier = Modifier, end: (@Composable () -> Unit)? = null) {
    // Puts the last button's center on the line of the buttons under it, 36 dp from the edge.
    val edge = if (end != null) 16.dp else 20.dp
    // The trip's buttons are taller than the chips, and the row keeps its height.
    val above = if (end != null) 4.dp else 12.dp
    Row(
        modifier.fillMaxWidth().padding(start = 12.dp, top = above, end = edge, bottom = above),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LensRow(state, dark, compactWhenTight = end != null, Modifier.weight(1f))
        Box(
            Modifier
                .padding(horizontal = 6.dp)
                .width(1.dp)
                .height(24.dp)
                .background(MaterialTheme.colorScheme.outlineVariant),
        )
        Switches(state.offered, state.toggles, dark, state.onToggles)
        end?.invoke()
    }
}

// The lenses, scrolling under a fade when they do not fit.
@Composable
private fun LensRow(state: LensBarState, dark: Boolean, compactWhenTight: Boolean, modifier: Modifier) {
    val scroll = rememberScrollState()
    val chosen = remember { BringIntoViewRequester() }
    // A trip's buttons narrow the row, which can push the chosen lens out of view.
    LaunchedEffect(state.active, scroll.viewportSize) { chosen.bringIntoView() }
    val measurer = rememberTextMeasurer()
    val style = lensNameStyle()
    BoxWithConstraints(modifier) {
        val name = state.lenses.firstOrNull { it.id == state.active }?.name.orEmpty()
        val nameWidth = with(LocalDensity.current) { measurer.measure(name, style, maxLines = 1).size.width.toDp() }
        val needed = CHIP_SIDE * state.lenses.size + CHIP_GAP * (state.lenses.size - 1) + CHIP_GAP + nameWidth
        val named = !compactWhenTight || needed <= maxWidth
        Row(
            Modifier.fadedEnds(scroll).horizontalScroll(scroll).selectableGroup(),
            horizontalArrangement = Arrangement.spacedBy(CHIP_GAP),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (lens in state.lenses) {
                val active = lens.id == state.active
                val chip = if (active) Modifier.bringIntoViewRequester(chosen) else Modifier
                LensChip(lens, active, named, dark, chip) { state.onLens(lens.id) }
            }
        }
    }
}

@Composable
private fun lensNameStyle(): TextStyle =
    MaterialTheme.typography.labelLarge.copy(fontSize = 12.sp, fontWeight = FontWeight.SemiBold)

// Only the chosen lens is filled with its color and, when [named], shows its name, as lens-row.svelte on a phone.
@Suppress("LongParameterList") // the lens, its state and look, and the tap
@Composable
private fun LensChip(
    lens: Lens,
    selected: Boolean,
    named: Boolean,
    dark: Boolean,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    val colors = MaterialTheme.colorScheme
    val fill = if (selected) cssColor(lens.color)?.let(::Color) ?: GRAY.of(dark) else colors.surfaceContainerHigh
    val ink = if (selected) Color.White else colors.onSurfaceVariant
    Row(
        modifier
            .heightIn(min = CHIP_SIDE)
            .widthIn(min = CHIP_SIDE)
            .shadow(if (selected) 1.dp else 0.dp, CircleShape)
            .clip(CircleShape)
            .background(fill)
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .semantics { contentDescription = lens.name }
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(CHIP_GAP, Alignment.CenterHorizontally),
    ) {
        Icon(painterResource(LENS_ICONS[lens.id] ?: R.drawable.ic_tree_fill), null, Modifier.size(16.dp), ink)
        if (selected && named) Text(lens.name, color = ink, style = lensNameStyle(), maxLines = 1)
    }
}

// As toggle-row.svelte: a switch the region can't answer is left out, since grey reads as a state.
@Composable
private fun Switches(offered: SwitchesOffered, toggles: Toggles, dark: Boolean, onChange: (Toggles) -> Unit) {
    Row {
        if (offered.shade) SwitchButton(sunFace(toggles.sun), dark) { onChange(toggles.cycleSun()) }
        if (offered.hill) SwitchButton(hillFace(toggles.hills), dark) { onChange(toggles.cycleHills()) }
        if (offered.familiar) SwitchButton(familiarFace(toggles.familiar), dark) { onChange(toggles.cycleFamiliar()) }
        if (offered.ferry) SwitchButton(ferryFace(toggles.ferries), dark) { onChange(toggles.flipFerries()) }
    }
}

@Composable
private fun SwitchButton(face: SwitchFace, dark: Boolean, onClick: () -> Unit) {
    IconButton(onClick = onClick, modifier = Modifier.size(32.dp).heightIn(min = 32.dp)) {
        Icon(painterResource(face.icon), face.label, Modifier.size(18.dp), face.tint.of(dark))
    }
}
