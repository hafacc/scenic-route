package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.ffi.DirectionRow
import cc.hafa.scenic.core.ffi.RouteCard
import cc.hafa.scenic.core.ffi.TripProgress

/** A field's row height, as the web's 44 px boxes. */
val FIELD_HEIGHT = 48.dp

// The subway warning's amber, light then dark: Tailwind's amber-50, -300, -900 and -800, and a dark
// brown under amber-100 and -300.
private val AMBER_FILL_LIGHT = Color(0xFFFFFBEB)
private val AMBER_BORDER_LIGHT = Color(0xFFFCD34D)
private val AMBER_TEXT_LIGHT = Color(0xFF78350F)
private val AMBER_BUTTON_LIGHT = Color(0xFF92400E)
private val AMBER_FILL_DARK = Color(0xFF3B2106)
private val AMBER_BORDER_DARK = Color(0xFF92400E)
private val AMBER_TEXT_DARK = Color(0xFFFEF3C7)
private val AMBER_BUTTON_DARK = Color(0xFFFCD34D)

/** What the sheet below the lens row needs: the trip, the fix, the lens color and the error. */
class TripSheetState(
    /** The trip edited. */
    val trip: TripState,
    /** Whether a usable fix exists. */
    val hasFix: Boolean,
    /** The lens color, the sheet's accent. */
    val accent: Color,
    /** The dark theme. */
    val dark: Boolean,
    /** The red line under the fields, when an end can't be routed. */
    val error: String?,
    /** The plan's cards, preview and chosen card, while routing. */
    val routes: RoutesView? = null,
)

/** What the routing sheet shows of the plan: the ghost row or the cards, or a chosen card's directions. */
@Suppress("LongParameterList") // one per thing the routing sheet shows
class RoutesView(
    /** The landed plan's cards, best first. */
    val cards: List<RouteCard>,
    /** Whether the first plan is still running, so the ghost row stands in for the cards. */
    val ghost: Boolean,
    /** The preview's line for the ghost row. */
    val ghostLine: String?,
    /** The region's graph while it downloads. */
    val download: GraphDownload?,
    /** The region's name, for the download line. */
    val regionName: String,
    /** Whether a newer plan runs under the cards. */
    val replanning: Boolean,
    /** The chosen card, with its header's actions. */
    val chosen: ChosenCard?,
    /** The chosen card's turn list. */
    val directions: List<DirectionRow>,
    /** Where the fix is along the chosen route. */
    val progress: TripProgress?,
    /** Whether the sheet is down at its peek, which shows the minimized row. */
    val collapsed: Boolean,
    /** Whether the cards leave the subway out because no subway timetable could be read. */
    val subwayMissing: Boolean,
    /** Chooses a card. */
    val onChoose: (Int) -> Unit,
    /** Plans again, which reads a subway timetable that failed again. */
    val onRetry: () -> Unit,
    /** Puts the sheet down at its peek, or back up from it. */
    val onMinimize: () -> Unit,
    /** Brings the sheet back up from its peek. */
    val onExpand: () -> Unit,
)

/** What the search view searches in and how it looks: the region, the ranking center, the fix, the accent. */
class SearchContext(
    /** The active region. */
    val region: Region,
    /** The map's center while it is inside the region, else the region's center. */
    val center: () -> GeoPoint,
    /** Whether a usable fix exists, which leads the start's list with "My location". */
    val hasFix: Boolean,
    /** The lens color. */
    val accent: Color,
    /** The dark theme. */
    val dark: Boolean,
)

/** The sheet's content under the lens row, for its [SheetMode]. */
@Composable
fun TripSheetBody(state: TripSheetState, onDirections: () -> Unit, modifier: Modifier = Modifier) {
    val trip = state.trip
    Column(
        modifier.fillMaxWidth().padding(horizontal = 12.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (trip.mode) {
            SheetMode.ARMED -> PickHint(state)
            SheetMode.IDLE, SheetMode.FOUND -> {
                FieldRow(state, Field.SEARCH)
                if (trip.mode == SheetMode.FOUND) DirectionsButton(state.accent, onDirections)
            }
            SheetMode.ROUTING -> Routing(state)
        }
    }
}

@Composable
private fun ColumnScope.Routing(state: TripSheetState) {
    val trip = state.trip
    val routes = state.routes
    val chosen = routes?.chosen
    if (chosen != null && routes.collapsed) {
        val fallback = chosen.card.line.ifEmpty { stringResource(R.string.walking_directions) }
        PeekRow(routes.directions, routes.progress, fallback, state.accent, state.dark, routes.onExpand)
        return
    }
    if (chosen != null) {
        ChosenHeader(chosen, state.dark)
    } else {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                FieldRow(state, Field.START)
                FieldRow(state, Field.DEST)
            }
            IconButton(onClick = trip::swap) {
                Icon(painterResource(R.drawable.ic_swap_vert), stringResource(R.string.swap), Modifier.size(20.dp))
            }
        }
    }
    val endpoints = trip.endpoints
    if (endpoints.needsStart(state.hasFix)) {
        Text(
            stringResource(R.string.needs_start),
            Modifier.fillMaxWidth(),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
        )
    }
    if (routes != null) PlanAnnouncement(planning = routes.ghost || routes.replanning, count = routes.cards.size)
    if (state.error != null) {
        Text(
            state.error,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = FontWeight.Medium,
            color = MaterialTheme.colorScheme.error,
        )
    }
    if (routes != null) PlanBody(state, routes)
}

// As on the web, an error hides the cards but not a chosen card's directions; the plan that landed
// stays drawn until a new one lands or the trip closes.
@Composable
private fun ColumnScope.PlanBody(state: TripSheetState, routes: RoutesView) {
    if (routes.chosen != null) {
        DirectionList(routes.directions, routes.progress, state.accent, state.dark, Modifier.weight(1f, fill = false))
    } else if (state.error == null && routes.ghost) {
        GhostCard(routes.ghostLine, state.accent, routes.download, routes.regionName)
    } else if (state.error == null && routes.cards.isNotEmpty()) {
        if (routes.subwayMissing) SubwayWarning(state.dark, routes.onRetry)
        RouteCards(
            routes.cards,
            routes.replanning,
            state.accent,
            state.dark,
            routes.onChoose,
            Modifier.weight(1f, fill = false),
        )
    }
}

// The web's amber box above the cards while no subway timetable has loaded.
@Composable
private fun SubwayWarning(dark: Boolean, onRetry: () -> Unit) {
    val text = if (dark) AMBER_TEXT_DARK else AMBER_TEXT_LIGHT
    Row(
        Modifier
            .fillMaxWidth()
            .clip(MaterialTheme.shapes.medium)
            .background(if (dark) AMBER_FILL_DARK else AMBER_FILL_LIGHT)
            .border(1.dp, if (dark) AMBER_BORDER_DARK else AMBER_BORDER_LIGHT, MaterialTheme.shapes.medium)
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(R.drawable.ic_train_simple), null, Modifier.size(14.dp), tint = text)
        Text(
            stringResource(R.string.subway_missing),
            Modifier.weight(1f).padding(vertical = 8.dp),
            style = MaterialTheme.typography.bodySmall,
            color = text,
        )
        TextButton(onClick = onRetry) {
            Text(
                stringResource(R.string.try_again),
                style = MaterialTheme.typography.bodySmall,
                fontWeight = FontWeight.SemiBold,
                color = if (dark) AMBER_BUTTON_DARK else AMBER_BUTTON_LIGHT,
            )
        }
    }
}

@Composable
private fun DirectionsButton(accent: Color, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth().heightIn(min = 40.dp),
        shape = MaterialTheme.shapes.medium,
        colors = ButtonDefaults.buttonColors(containerColor = accent, contentColor = Color.White),
    ) {
        Icon(painterResource(R.drawable.ic_directions_walk), null, Modifier.size(18.dp))
        Text(stringResource(R.string.get_directions), Modifier.padding(start = 8.dp), fontWeight = FontWeight.SemiBold)
    }
}

// The armed button's hint in the lens color, with the button still there to disarm.
@Composable
private fun PickHint(state: TripSheetState) {
    val armed = state.trip.armed ?: return
    Row(Modifier.fillMaxWidth().heightIn(min = FIELD_HEIGHT), verticalAlignment = Alignment.CenterVertically) {
        Icon(painterResource(R.drawable.ic_crosshair), null, Modifier.size(16.dp), state.accent)
        Text(
            stringResource(if (armed == Field.START) R.string.hint_start else R.string.hint_dest),
            Modifier.weight(1f).padding(start = 6.dp),
            color = state.accent,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = FontWeight.Medium,
        )
        PickButton(state, armed)
    }
}

/** What a field shows: its placeholder, leading glyph and the labels of its two buttons. */
private data class FieldFace(
    val placeholder: Int,
    @param:DrawableRes val icon: Int,
    val clearLabel: Int,
    val pickLabel: Int,
)

private fun face(field: Field, hasFix: Boolean) = when (field) {
    Field.SEARCH -> FieldFace(R.string.where_to, R.drawable.ic_search, R.string.clear_search, R.string.pick_dest)
    Field.START -> FieldFace(
        if (hasFix) R.string.my_location else R.string.pick_a_start,
        R.drawable.ic_navigation,
        R.string.reset_start,
        R.string.pick_start,
    )
    Field.DEST -> FieldFace(R.string.where_to, R.drawable.ic_search, R.string.clear_dest, R.string.pick_dest)
}

// A 48 dp box showing the field's text, which opens the search view; clear and pick at its end.
@Composable
private fun FieldRow(state: TripSheetState, field: Field) {
    val trip = state.trip
    val face = face(field, state.hasFix)
    val text = trip.text(field, state.hasFix)
    val canClear = when (field) {
        Field.SEARCH -> trip.pin != null
        Field.START -> trip.endpoints.manualStart != null
        Field.DEST -> trip.endpoints.dest != null
    }
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = FIELD_HEIGHT)
            .clip(MaterialTheme.shapes.medium)
            .background(MaterialTheme.colorScheme.surfaceContainerHigh)
            .clickable(role = Role.Button) { trip.openSearch(field) }
            .padding(start = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(painterResource(face.icon), null, Modifier.size(16.dp), MaterialTheme.colorScheme.onSurfaceVariant)
        Text(
            text ?: stringResource(face.placeholder),
            Modifier.weight(1f).padding(horizontal = 8.dp),
            color = with(MaterialTheme.colorScheme) { if (text == null) onSurfaceVariant else onSurface },
            style = MaterialTheme.typography.bodyLarge,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (canClear) {
            IconButton(onClick = { trip.clear(field) }, Modifier.width(36.dp)) {
                Icon(painterResource(R.drawable.ic_close), stringResource(face.clearLabel), Modifier.size(18.dp))
            }
        }
        PickButton(state, field)
    }
}

@Composable
private fun PickButton(state: TripSheetState, field: Field) {
    val armed = state.trip.armed == field
    IconToggleButton(
        checked = armed,
        onCheckedChange = { state.trip.arm(field) },
        shape = MaterialTheme.shapes.small,
        colors = IconButtonDefaults.iconToggleButtonColors(
            checkedContainerColor = state.accent.copy(alpha = 0.16f),
            checkedContentColor = state.accent,
        ),
    ) {
        Icon(
            painterResource(R.drawable.ic_crosshair),
            stringResource(face(field, state.hasFix).pickLabel),
            Modifier.size(18.dp),
        )
    }
}
