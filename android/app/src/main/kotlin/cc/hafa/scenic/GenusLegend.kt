package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.SizeTransform
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.clickable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.layout.layout
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.ffi.GenusRow
import cc.hafa.scenic.core.ffi.plainTreeColor
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** The genus canopy's key for the region's genera, once they are read. */
@Composable
internal fun RegionGenusLegend(
    app: ScenicApplication,
    region: Region,
    dark: Boolean,
    trees: TreeChoice,
    onTrees: (TreeChoice) -> Unit,
) {
    val rows by produceState(emptyList<GenusRow>(), region.id) {
        value = withContext(Dispatchers.IO) { app.overlays.genusLegend(region.id) }
    }
    if (rows.isNotEmpty()) GenusLegend(rows, dark, trees, onTrees)
}

/**
 * The genus canopy's key, as tree-legend.svelte: a swatch per genus, a tap shows or hides it; the
 * title folds it to one mint row.
 */
@Composable
internal fun GenusLegend(rows: List<GenusRow>, dark: Boolean, trees: TreeChoice, onTrees: (TreeChoice) -> Unit) {
    LegendSurface(Modifier.fillMaxWidth()) {
        AnimatedContent(
            trees.collapsed,
            transitionSpec = {
                val resize = SizeTransform { _, _ ->
                    spring(stiffness = Spring.StiffnessMediumLow, visibilityThreshold = IntSize.VisibilityThreshold)
                }
                fadeIn() togetherWith fadeOut() using resize
            },
            label = "genus key",
        ) { collapsed ->
            if (collapsed) {
                FoldedGenusLegend(dark) { onTrees(trees.copy(collapsed = false)) }
            } else {
                val anyOn = trees.genera != 0
                val all = { onTrees(trees.copy(genera = if (anyOn) 0 else ALL_GENERA)) }
                LegendBody(
                    title = "Genus canopy",
                    action = (if (anyOn) "Clear" else "All") to all,
                    onFold = { onTrees(trees.copy(collapsed = true)) },
                ) { GenusRows(rows, trees.genera) { onTrees(trees.toggleGenus(it)) } }
            }
        }
    }
}

// The genera, those switched off faded.
@Composable
private fun GenusRows(rows: List<GenusRow>, genera: Int, onToggle: (Int) -> Unit) {
    LegendGrid(rows) { row, modifier ->
        val id = row.id.toInt()
        LegendRow(LegendItem(row.common, row.color, on = genera and (1 shl id) != 0), modifier, maxLines = 2) {
            onToggle(id)
        }
    }
}

// The folded genus key: one row, all of it a button that brings the genera back. Its square and word stand in the
// columns of the squares and names above.
@Composable
private fun FoldedGenusLegend(dark: Boolean, onUnfold: () -> Unit) {
    val press = remember { MutableInteractionSource() }
    Row(
        Modifier
            .foldButton(top = LEGEND_TAP_ROOM, bottom = LEGEND_TAP_ROOM, "Collapsed", press, onUnfold)
            .foldPress(MaterialTheme.shapes.large, press)
            .fillMaxWidth()
            .padding(horizontal = LEGEND_PADDING + 4.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Swatch(plainTreeColor(dark), 12.dp)
        LegendTitle("Trees", MaterialTheme.colorScheme.onSurfaceVariant)
        FoldArrow(R.drawable.ic_chevron_right)
        Spacer(Modifier.weight(1f))
        LegendTitle("By genus", MaterialTheme.colorScheme.outline)
    }
}

/** The arrow that says which way a legend's title folds it. */
@Composable
internal fun FoldArrow(@DrawableRes icon: Int) {
    Icon(painterResource(icon), null, Modifier.size(12.dp), MaterialTheme.colorScheme.onSurfaceVariant)
}

/** A legend's small caps title. */
@Composable
internal fun LegendTitle(text: String, color: Color, modifier: Modifier = Modifier) {
    Text(
        text.uppercase(),
        style = MaterialTheme.typography.labelSmall,
        fontWeight = FontWeight.SemiBold,
        color = color,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier,
    )
}

/**
 * Makes this the genus key's fold button, taking taps `top` above it and `bottom` below without growing the layout;
 * [foldPress] shows its presses.
 */
internal fun Modifier.foldButton(
    top: Dp,
    bottom: Dp,
    state: String,
    press: MutableInteractionSource,
    onClick: () -> Unit,
): Modifier =
    layout { measurable, constraints ->
        val grown = (top + bottom).roundToPx()
        val placeable = measurable.measure(constraints.offset(vertical = grown))
        layout(placeable.width, placeable.height - grown) { placeable.place(0, -top.roundToPx()) }
    }
        .clickable(interactionSource = press, indication = null, role = Role.Button, onClick = onClick)
        .semantics {
            contentDescription = "Genus colors"
            stateDescription = state
        }
        .padding(top = top, bottom = bottom)

/** Shows a [foldButton]'s presses inside `shape`, without the room it takes taps in around it. */
internal fun Modifier.foldPress(shape: Shape, press: MutableInteractionSource): Modifier =
    clip(shape).indication(press, ripple())
