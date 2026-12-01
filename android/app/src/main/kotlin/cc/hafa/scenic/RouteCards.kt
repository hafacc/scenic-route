// The route cards and the pieces the chosen card's header shares with them.
@file:Suppress("TooManyFunctions")

package cc.hafa.scenic

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import cc.hafa.scenic.core.cssColor
import cc.hafa.scenic.core.ffi.CardChip
import cc.hafa.scenic.core.ffi.CardLeg
import cc.hafa.scenic.core.ffi.LinePill
import cc.hafa.scenic.core.ffi.RouteCard

/** A card's row height, at least, which is also its tap height. */
private val CARD_HEIGHT = 48.dp

// The gray dot between a line's parts, with the web's 4 px each side.
private const val SEPARATOR = " · "

// The web's slate-400 separators.
private val DOT_GRAY = Color(0xFF94A3B8)

// The ferry layer's blue, the ferry pill's fill (FERRY_COLOR).
private val FERRY_LIGHT = Color(0xFF2563EB)
private val FERRY_DARK = Color(0xFF60A5FA)

// Each chip's glyph by its key, the factor table's glyphs (web/src/routing/factors.ts).
private val CHIP_ICONS = mapOf(
    "tree" to R.drawable.ic_tree_evergreen,
    "shade" to R.drawable.ic_wb_sunny,
    "shelter" to R.drawable.ic_water_drop,
    "landmark" to R.drawable.ic_account_balance,
    "art" to R.drawable.ic_palette,
    "historic" to R.drawable.ic_maps_home_work,
    "highway" to R.drawable.ic_directions_car,
    "industrial" to R.drawable.ic_factory,
    "pollen" to R.drawable.ic_grain,
    "hill" to R.drawable.ic_terrain,
    "commercial" to R.drawable.ic_storefront,
    "bridge" to R.drawable.ic_bridge,
    "transit" to R.drawable.ic_train_simple,
    "ferry" to R.drawable.ic_boat,
    "familiar" to R.drawable.ic_history,
    "unwalked" to R.drawable.ic_explore,
    "sheds" to R.drawable.ic_construction,
)

/** A color from the core's "#rrggbb". */
fun hexColor(hex: String): Color = cssColor(hex)?.let(::Color) ?: Color.Gray

/**
 * A card's number in its color, as card-number.svelte: a 20 dp circle, white 10 sp digits; the
 * circle grows with the font scale so the digit stays inside.
 */
@Composable
fun CardNumber(number: Int, color: Color) {
    val side = 20.dp * LocalDensity.current.fontScale.coerceAtLeast(1f)
    Box(Modifier.size(side).clip(CircleShape).background(color), contentAlignment = Alignment.Center) {
        val style = MaterialTheme.typography.labelSmall.copy(fontSize = 10.sp, fontWeight = FontWeight.SemiBold)
        Text("$number", color = Color.White, style = style)
    }
}

/** A card in one sentence, for TalkBack: its number, its plain line and its chips. */
fun cardSentence(index: Int, card: RouteCard): String {
    val chips = card.chips.map { "${it.label} ${it.percent}" }
    return (listOf("Route ${index + 1}") + card.line.split(SEPARATOR) + chips).joinToString()
}

/**
 * The cards, best first: a row per card with its number, its line and its chips; tapping one
 * chooses it. While a newer plan runs ([replanning]) they stay at half opacity and take no taps,
 * under an indeterminate bar.
 */
@Suppress("LongParameterList") // the cards, their state, the theme's colors and the tap
@Composable
fun RouteCards(
    cards: List<RouteCard>,
    replanning: Boolean,
    accent: Color,
    dark: Boolean,
    onChoose: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(modifier) {
        LazyColumn(Modifier.alpha(if (replanning) 0.5f else 1f)) {
            itemsIndexed(cards) { index, card ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .heightIn(min = CARD_HEIGHT)
                        .clip(MaterialTheme.shapes.medium)
                        .clickable(enabled = !replanning) { onChoose(index) }
                        .semantics(mergeDescendants = true) { contentDescription = cardSentence(index, card) }
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    CardNumber(index + 1, hexColor(card.color))
                    Column(Modifier.weight(1f).clearAndSetSemantics {}) {
                        CardLine(card, dark, legs = true)
                        if (card.chips.isNotEmpty()) ChipRow(card.chips) {}
                    }
                }
            }
        }
        if (replanning) {
            LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp), accent, trackColor = Color.Transparent)
        }
    }
}

/** Says to TalkBack what the plan is doing, as the web's polite live line: "Recomputing", then "{n} routes found". */
@Composable
fun PlanAnnouncement(planning: Boolean, count: Int) {
    val text = when {
        planning -> stringResource(R.string.recomputing)
        count > 0 -> pluralStringResource(R.plurals.routes_found, count, count)
        else -> ""
    }
    Box(
        Modifier.size(1.dp).semantics {
            liveRegion = LiveRegionMode.Polite
            contentDescription = text
        },
    )
}

/** The ghost row where card 1 will sit: the preview's line, or "Finding routes…", and the graph's download. */
@Composable
fun GhostCard(line: String?, accent: Color, download: GraphDownload?, region: String) {
    val measured = (download?.total ?: 0) > 0
    Box {
        GhostRow(line, accent, download, region)
        if (!measured) {
            LinearProgressIndicator(Modifier.fillMaxWidth().height(2.dp), accent, trackColor = Color.Transparent)
        }
    }
}

@Composable
private fun GhostRow(line: String?, accent: Color, download: GraphDownload?, region: String) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = CARD_HEIGHT).padding(horizontal = 8.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        CardNumber(1, accent)
        Column(Modifier.weight(1f)) {
            Text(
                line ?: stringResource(R.string.finding_routes),
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (download != null) {
                Text(
                    downloadLine(region, download),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                val total = download.total
                if (total != null && total > 0) {
                    LinearProgressIndicator(
                        progress = { (download.received.toFloat() / total).coerceIn(0f, 1f) },
                        modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                        color = accent,
                        trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                    )
                }
            }
        }
    }
}

private const val BYTES_PER_MB = 1_000_000.0

// "Getting St. Louis's streets · 3.1 of 9.5 MB", the first trip's sign of life (design 3.6).
private fun downloadLine(region: String, download: GraphDownload): String {
    val done = "%.1f".format(download.received / BYTES_PER_MB)
    val total = download.total?.let { " of %.1f".format(it / BYTES_PER_MB) }.orEmpty()
    return "Getting $region's streets · $done$total MB"
}

/**
 * A card's summary line: time · distance, then with [legs] each train run ("9 min on" and a pill
 * per line) and each boat (a pill and its minutes), truncating as one line.
 */
@Composable
fun CardLine(card: RouteCard, dark: Boolean, legs: Boolean) {
    Row(Modifier.clipToBounds(), verticalAlignment = Alignment.CenterVertically) {
        val style = MaterialTheme.typography.bodyMedium.copy(
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
        )
        Text(card.time, style = style, maxLines = 1)
        Text(SEPARATOR, style = style, color = DOT_GRAY, maxLines = 1)
        Text(card.distance, style = style, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (legs) LegParts(card.legs, dark, lead = true, fontSize = 14)
    }
}

/** The legs of a card, " · "-separated: a train run's minutes and pills, a boat's pill and minutes. */
@Composable
fun RowScope.LegParts(legs: List<CardLeg>, dark: Boolean, lead: Boolean, fontSize: Int) {
    val style = MaterialTheme.typography.bodyMedium.copy(
        fontWeight = FontWeight.SemiBold,
        color = MaterialTheme.colorScheme.onSurface,
        fontSize = fontSize.sp,
    )
    legs.forEachIndexed { index, leg ->
        if (lead || index > 0) Text(SEPARATOR, style = style, color = DOT_GRAY, maxLines = 1)
        when (leg) {
            is CardLeg.Rides -> {
                Text("${leg.minutes} on", style = style, maxLines = 1)
                for (line in leg.lines) LinePillView(line, Modifier.padding(start = 4.dp))
            }
            is CardLeg.Ferry -> {
                FerryPill(dark, Modifier.padding(end = 4.dp))
                Text(leg.minutes, style = style, maxLines = 1)
            }
        }
    }
}

/** A train's bullet: a 20 dp capsule in the line's colors, 11 sp bold, growing with the font scale. */
@Composable
fun LinePillView(pill: LinePill, modifier: Modifier = Modifier, height: Int = 20) {
    val side = height.dp * LocalDensity.current.fontScale.coerceAtLeast(1f)
    // At the end of a full line the pill runs on under the line's clip rather than squeezing its text.
    Box(
        modifier
            .wrapContentWidth(Alignment.Start, unbounded = true)
            .height(side)
            .widthIn(min = side)
            .clip(CircleShape)
            .background(hexColor(pill.color))
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        val style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold)
        Text(pill.text, color = hexColor(pill.textColor), style = style, maxLines = 1)
    }
}

/** A boat's bullet: the ferry layer's blue with a white boat. */
@Composable
fun FerryPill(dark: Boolean, modifier: Modifier = Modifier) {
    Box(
        modifier.size(20.dp).clip(CircleShape).background(if (dark) FERRY_DARK else FERRY_LIGHT),
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(R.drawable.ic_boat), null, Modifier.size(12.dp), Color.White)
    }
}

/** A card's chips, scrolling sideways: glyph and bare number in the factor's tint, bold for the best; [lead] first. */
@Composable
fun ChipRow(chips: List<CardChip>, lead: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.horizontalScroll(rememberScrollState()).padding(top = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        lead()
        for (chip in chips) {
            val tint = hexColor(chip.color)
            Row(
                Modifier.semantics(mergeDescendants = true) { contentDescription = "${chip.label} ${chip.percent}" },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                val icon = CHIP_ICONS[chip.key] ?: R.drawable.ic_tree_evergreen
                Icon(painterResource(icon), null, Modifier.size(14.dp), tint)
                Text(
                    "${chip.percent}",
                    color = tint,
                    fontFamily = FontFamily.Default,
                    fontWeight = if (chip.best) FontWeight.Bold else FontWeight.Medium,
                    style = MaterialTheme.typography.bodySmall.copy(fontFeatureSettings = "tnum"),
                )
            }
        }
    }
}
