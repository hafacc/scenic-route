package cc.hafa.scenic

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import cc.hafa.scenic.core.cssColor
import cc.hafa.scenic.core.ffi.PollenPhase

/** How far above and below its card a legend takes taps, so its one line is tall enough to tap. */
internal val LEGEND_TAP_ROOM = 8.dp

/** A legend card's padding, the same for every legend so their columns line up. */
internal val LEGEND_PADDING = 12.dp

// The card's padding over a title, which has its own.
private val TITLE_TOP = 4.dp

/** The widest a legend gets, and what every legend takes where it can, so their columns stand still between lenses. */
internal val LEGEND_WIDTH = 304.dp

/**
 * The columns every legend lists its squares and names in: two equal ones, or one with very large text. Each of
 * `items` draws its [LegendRow] with the modifier that gives it its column.
 */
@Composable
internal fun <T> LegendGrid(items: List<T>, row: @Composable (T, Modifier) -> Unit) {
    val columns = if (largeFont()) 1 else 2
    for (line in items.chunked(columns)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            for (item in line) row(item, Modifier.weight(1f))
            if (line.size < columns) Spacer(Modifier.weight(1f))
        }
    }
}

private const val OFF_ALPHA = 0.4f

/** A legend's rounded, shadowed background, whose content can take taps outside it, as a clipping Surface's can't. */
@Composable
internal fun LegendSurface(modifier: Modifier, content: @Composable () -> Unit) {
    Box(modifier) {
        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shadowElevation = 4.dp,
            modifier = Modifier.matchParentSize(),
        ) {}
        CompositionLocalProvider(LocalContentColor provides MaterialTheme.colorScheme.onSurface, content = content)
    }
}

/** A legend's card with its [LegendBody]. */
@Composable
internal fun LegendCard(title: String?, action: Pair<String, () -> Unit>?, content: @Composable () -> Unit) {
    LegendSurface(Modifier.fillMaxWidth()) { LegendBody(title, action, content = content) }
}

/**
 * What a legend's card holds: a small caps title, which can fold it, its Clear or All button, then the rows; with no
 * title, only the rows.
 */
@Composable
internal fun LegendBody(
    title: String?,
    action: Pair<String, () -> Unit>?,
    onFold: (() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val top = if (title == null) LEGEND_PADDING else TITLE_TOP
    Column(Modifier.fillMaxWidth().padding(LEGEND_PADDING, top, LEGEND_PADDING, LEGEND_PADDING)) {
        // Over the rows, whose first the fold button's taps reach the top edge of.
        if (title != null) Row(Modifier.zIndex(1f), verticalAlignment = Alignment.CenterVertically) {
            val press = remember { MutableInteractionSource() }
            val fold = if (onFold != null) {
                Modifier
                    .foldButton(top = TITLE_TOP + LEGEND_TAP_ROOM, bottom = 4.dp, "Expanded", press, onFold)
                    .foldPress(MaterialTheme.shapes.small, press)
            } else {
                Modifier
            }
            // The arrow stands over the rows' swatches and the title over their names.
            Row(
                Modifier.weight(1f).then(fold).padding(horizontal = 4.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (onFold != null) FoldArrow(R.drawable.ic_chevron_down)
                LegendTitle(title, MaterialTheme.colorScheme.onSurfaceVariant)
            }
            action?.let { (label, onClick) ->
                Text(
                    label.uppercase(),
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = MaterialTheme.colorScheme.outline,
                    modifier = Modifier
                        .clip(MaterialTheme.shapes.small)
                        .clickable(role = Role.Button, onClick = onClick)
                        .padding(horizontal = 4.dp, vertical = 8.dp),
                )
            }
        }
        content()
    }
}

/** What a legend row shows: a swatch, a name greyed while it is not in flower, and a pollen row's phase. */
internal data class LegendItem(
    val common: String,
    val color: String,
    val on: Boolean,
    val resting: Boolean = false,
    val phase: PollenPhase? = null,
    val strength: Float = 1f,
)

/** One tappable row, its name on at most [maxLines] lines; a row switched off fades. */
@Composable
internal fun LegendRow(item: LegendItem, modifier: Modifier = Modifier, maxLines: Int = 1, onToggle: () -> Unit) {
    val names = MaterialTheme.typography.bodySmall
    Row(
        modifier
            .fillMaxWidth()
            .heightIn(min = 24.dp)
            .clip(MaterialTheme.shapes.extraSmall)
            .toggleable(value = item.on, role = Role.Switch, onValueChange = { onToggle() })
            .alpha(if (item.on) 1f else OFF_ALPHA)
            .padding(horizontal = 4.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Swatch(item.color, 12.dp, item.strength)
        Text(
            item.common,
            style = if (maxLines > 1) names.copy(lineHeight = 14.sp) else names,
            color = if (item.resting) MaterialTheme.colorScheme.outline else MaterialTheme.colorScheme.onSurface,
            maxLines = maxLines,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f, fill = item.phase != null),
        )
        item.phase?.let {
            Text(
                it.name,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** A small square of `color`, faded to `strength`, with a faint edge that keeps a pale one visible. */
@Composable
internal fun Swatch(color: String, size: Dp, strength: Float = 1f) {
    val fill = cssColor(color)?.let { Color(it).copy(alpha = Color(it).alpha * strength) } ?: Color.Transparent
    val shape = RoundedCornerShape(2.dp)
    val edge = MaterialTheme.colorScheme.onSurface.copy(alpha = 0.1f)
    Box(Modifier.size(size).background(fill, shape).border(1.dp, edge, shape))
}
