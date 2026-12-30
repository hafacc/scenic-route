package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import cc.hafa.scenic.core.ffi.DirectionRow
import cc.hafa.scenic.core.ffi.Door
import cc.hafa.scenic.core.ffi.ManeuverKind
import cc.hafa.scenic.core.ffi.RouteCard
import cc.hafa.scenic.core.ffi.StationAction
import cc.hafa.scenic.core.ffi.TripProgress
import cc.hafa.scenic.core.ffi.Turn

// The web's bubbles: ochre for a landmark passed, blue for art (maneuver-list.svelte).
private val LANDMARK_BUBBLE = Color(0xFFBD8C1D)
private val LANDMARK_TEXT_LIGHT = Color(0xFF8E6704)
private val LANDMARK_TEXT_DARK = Color(0xFFD7B16D)
private val ART_TEXT_LIGHT = Color(0xFF2552AA)
private val ART_TEXT_DARK = Color(0xFF92B8FD)
private const val BUBBLE_ALPHA = 0.12f
private const val BUBBLE_ALPHA_DARK = 0.24f
private const val DARK_LIFT = 0.4f
private const val NEXT_ALPHA = 0.2f
private const val PASSED_ALPHA = 0.5f

/** A maneuver's glyph, as `maneuvers.ts:maneuverIcon`. */
@Suppress("CyclomaticComplexMethod") // one branch per glyph, as the web's table
@DrawableRes
fun maneuverIcon(row: DirectionRow): Int =
    when (row.kind) {
        ManeuverKind.LANDMARK -> R.drawable.ic_account_balance
        ManeuverKind.ART -> R.drawable.ic_palette
        ManeuverKind.CROSS -> R.drawable.ic_swap_horiz
        ManeuverKind.ARRIVE -> R.drawable.ic_flag
        ManeuverKind.FERRY -> R.drawable.ic_directions_boat
        ManeuverKind.WAIT -> R.drawable.ic_access_time
        ManeuverKind.STATION -> when {
            row.station == StationAction.ALIGHT -> R.drawable.ic_logout
            row.station == StationAction.CHANGE -> R.drawable.ic_transfer_station
            row.door == Door.ELEVATOR -> R.drawable.ic_elevator
            else -> R.drawable.ic_stairs
        }
        ManeuverKind.CONTINUE -> R.drawable.ic_arrow_upward
        ManeuverKind.TURN -> when (row.turn) {
            Turn.LEFT -> R.drawable.ic_turn_left
            Turn.RIGHT -> R.drawable.ic_turn_right
            Turn.SLIGHT_LEFT -> R.drawable.ic_turn_slight_left
            Turn.SLIGHT_RIGHT -> R.drawable.ic_turn_slight_right
            Turn.AROUND -> R.drawable.ic_u_turn_left
            null -> R.drawable.ic_outline_directions_walk
        }
        else -> R.drawable.ic_outline_directions_walk
    }

/** What the chosen card's header shows and does. */
class ChosenCard(
    /** The card's 0-based index. */
    val index: Int,
    /** The card. */
    val card: RouteCard,
    /** The Google Maps link, null until the core's waypoint planner answers. */
    val googleUrl: String?,
    /** Back to the other routes, which plans again. */
    val onBack: () -> Unit,
)

/** The chosen card's header: Back, its number, its time and distance over its legs and chips, and Google Maps. */
@Composable
fun ChosenHeader(chosen: ChosenCard, dark: Boolean) {
    val card = chosen.card
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        IconButton(onClick = chosen.onBack, Modifier.size(width = 36.dp, height = 48.dp)) {
            val label = stringResource(R.string.back_to_routes)
            Icon(painterResource(R.drawable.ic_arrow_back), label, Modifier.size(18.dp))
        }
        val sentence = cardSentence(chosen.index, card)
        Row(
            Modifier.weight(1f).clearAndSetSemantics { contentDescription = sentence },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CardNumber(chosen.index + 1, hexColor(card.color))
            Column(Modifier.weight(1f).padding(start = 10.dp)) {
                CardLine(card, dark, legs = false)
                if (card.chips.isNotEmpty() || card.legs.isNotEmpty()) {
                    ChipRow(card.chips) {
                        if (card.legs.isNotEmpty()) Row(verticalAlignment = Alignment.CenterVertically) {
                            LegParts(card.legs, dark, lead = false, fontSize = 12)
                        }
                    }
                }
            }
        }
        GoogleMapsButton(chosen.googleUrl, card.rides)
    }
}

@Composable
private fun GoogleMapsButton(url: String?, rides: Boolean) {
    val context = LocalContext.current
    val label = stringResource(if (rides) R.string.google_transit else R.string.google_walk)
    IconButton(
        onClick = { url?.let(context::openLink) },
        enabled = url != null,
    ) {
        Icon(
            painterResource(R.drawable.ic_google),
            label,
            Modifier.size(20.dp).alpha(if (url != null) 1f else PASSED_ALPHA),
            Color.Unspecified,
        )
    }
}

/** The chosen card's turn list; with live [progress], the next row tinted and scrolled to, passed rows faded. */
@Composable
fun DirectionList(rows: List<DirectionRow>, progress: TripProgress?, accent: Color, dark: Boolean, modifier: Modifier) {
    val list = rememberLazyListState()
    val next = progress?.next?.toInt()
    val nextStep = stringResource(R.string.next_step)
    LaunchedEffect(next) { next?.let { list.reveal(it) } }
    LazyColumn(modifier, state = list, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        itemsIndexed(rows) { index, row ->
            val current = progress?.current?.toInt()
            val isNext = index == next
            val passed = !isNext && current != null && index <= current
            Row(
                Modifier
                    .fillMaxWidth()
                    .semantics(mergeDescendants = true) { if (isNext) stateDescription = nextStep }
                    .clip(MaterialTheme.shapes.medium)
                    .background(if (isNext) accent.copy(alpha = NEXT_ALPHA) else Color.Transparent)
                    .alpha(if (passed) PASSED_ALPHA else 1f)
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val pill = row.pill
                if (pill != null) LinePillView(pill, height = 28) else Bubble(row, accent, dark)
                Text(
                    row.text,
                    Modifier.weight(1f),
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = if (isNext) FontWeight.Medium else FontWeight.Normal,
                    color = rowTextColor(row.kind, dark),
                )
                if (row.figure.isNotEmpty()) {
                    Figure(row.figure)
                }
            }
        }
    }
}

// A distance in small gray text.
@Composable
private fun Figure(text: String) {
    Text(text, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.outline)
}

// The glyph in a 28 dp circle: the lens tint, ochre for a landmark, blue for art.
@Composable
private fun Bubble(row: DirectionRow, accent: Color, dark: Boolean) {
    val tint = when (row.kind) {
        ManeuverKind.LANDMARK -> if (dark) LANDMARK_TEXT_DARK else LANDMARK_TEXT_LIGHT
        ManeuverKind.ART -> if (dark) ART_TEXT_DARK else ART_TEXT_LIGHT
        else -> stepTint(accent, dark)
    }
    val bubble = if (dark) BUBBLE_ALPHA_DARK else BUBBLE_ALPHA
    val fill = if (row.kind == ManeuverKind.LANDMARK && !dark) LANDMARK_BUBBLE else tint
    Box(
        Modifier.size(28.dp).clip(CircleShape).background(fill.copy(alpha = bubble)),
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(maneuverIcon(row)), null, Modifier.size(16.dp), tint)
    }
}

// The lens color is too dim for a glyph on the dark sheet, so it is lightened there.
private fun stepTint(accent: Color, dark: Boolean): Color = if (dark) lerp(accent, Color.White, DARK_LIFT) else accent

@Composable
private fun rowTextColor(kind: ManeuverKind, dark: Boolean): Color =
    when (kind) {
        ManeuverKind.LANDMARK -> if (dark) LANDMARK_TEXT_DARK else LANDMARK_TEXT_LIGHT
        ManeuverKind.ART -> if (dark) ART_TEXT_DARK else ART_TEXT_LIGHT
        else -> MaterialTheme.colorScheme.onSurface
    }

/**
 * The minimized card's one row: the next step's glyph, text and "in 300 ft" with live progress,
 * else the card's plain line; tapping it opens the directions again.
 */
@Suppress("LongParameterList") // the steps, the live progress, the theme's colors and the tap
@Composable
fun PeekRow(
    rows: List<DirectionRow>,
    progress: TripProgress?,
    fallback: String,
    accent: Color,
    dark: Boolean,
    onExpand: () -> Unit,
) {
    val next = progress?.let { rows.getOrNull(it.next.toInt()) }
    val label = stringResource(R.string.expand_directions)
    val bubble = if (dark) BUBBLE_ALPHA_DARK else BUBBLE_ALPHA
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(MaterialTheme.shapes.medium)
            .clickable(onClickLabel = label, onClick = onExpand)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (next != null) {
            Box(
                Modifier.size(28.dp).clip(CircleShape).background(accent.copy(alpha = bubble)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(painterResource(maneuverIcon(next)), null, Modifier.size(16.dp), stepTint(accent, dark))
            }
            Column(Modifier.weight(1f)) {
                Text(
                    next.text,
                    style = MaterialTheme.typography.bodyMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Figure(progress.peek)
            }
        } else {
            Text(
                fallback,
                Modifier.weight(1f),
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.bodyMedium,
            )
        }
    }
}

// Scrolls row [index] just into view, as the web's scrollIntoView({ block: "nearest" }): not at all when it shows.
private suspend fun LazyListState.reveal(index: Int) {
    val shown = layoutInfo.visibleItemsInfo
    val top = layoutInfo.viewportStartOffset
    val bottom = layoutInfo.viewportEndOffset
    val row = shown.firstOrNull { it.index == index }
    if (row == null) {
        val below = index > (shown.lastOrNull()?.index ?: -1)
        scrollToItem(index)
        val placed = layoutInfo.visibleItemsInfo.firstOrNull { it.index == index }
        if (below && placed != null) scrollBy((placed.offset + placed.size - layoutInfo.viewportEndOffset).toFloat())
    } else if (row.offset < top) {
        scrollBy((row.offset - top).toFloat())
    } else if (row.offset + row.size > bottom) {
        scrollBy((row.offset + row.size - bottom).toFloat())
    }
}
