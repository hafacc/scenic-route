package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.BottomSheetScaffold
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.isTraversalGroup
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.traversalIndex
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

// Heights at the default text size, until the sheet's own parts are measured: the lens row, one field, and a field
// with "Get directions" under it.
private val LENS_ROW_HEIGHT = 56.dp
private val FIELD_ROW_HEIGHT = 48.dp
private val FOUND_ROWS_HEIGHT = 104.dp

private val HANDLE_HEIGHT = 20.dp

// The sheet's top while it can't be dragged, which with the lens row's padding is 16 dp.
private val NO_HANDLE_HEIGHT = 4.dp
private val FOOT_PADDING = 8.dp

// The most of the screen the sheet takes, and the most with very large text, where half shows too little.
private const val SHEET_SHARE = 0.5f
private const val TIGHT_SHEET_SHARE = 0.66f

/** The sheet's resting height, from what it shows at rest measured as it is laid out. */
private class SheetHeights {
    /** The lens row's height. */
    var lensRow by mutableStateOf(LENS_ROW_HEIGHT)

    private val rests = mutableStateMapOf<SheetMode, Dp>()

    /** Keeps the height of what `mode` shows at rest under the lens row. */
    fun rested(mode: SheetMode, height: Dp) {
        rests[mode] = height
    }

    /** The whole sheet's height at rest in `mode`, over the navigation bar. */
    fun peek(mode: SheetMode): Dp {
        val handle = if (mode == SheetMode.ROUTING) HANDLE_HEIGHT else NO_HANDLE_HEIGHT
        val rest = rests[mode] ?: if (mode == SheetMode.FOUND) FOUND_ROWS_HEIGHT else FIELD_ROW_HEIGHT
        return handle + lensRow + rest + FOOT_PADDING
    }
}

/**
 * The panel over the map: the lens row, then the trip's fields for its mode; a bottom sheet, or a card at the side of
 * a wide window. [content] fills the screen behind it and hears how far the sheet stands up, in px.
 */
@Composable
internal fun TripScaffold(
    app: ScenicApplication,
    lensState: LensState,
    state: TripSheetState,
    scaffold: SheetHolder,
    content: @Composable BoxScope.(Int) -> Unit,
) {
    val side = scaffold.panel.sideWidth
    if (side == null) {
        SheetScaffold(app, lensState, state, scaffold, content)
    } else {
        SideScaffold(app, lensState, state, scaffold, side, content)
    }
}

// The panel as a card at the bottom end, as the web's from a tablet's width, as tall as it needs under the buttons.
@Suppress("LongParameterList") // what the panel shows, and its place
@Composable
private fun SideScaffold(
    app: ScenicApplication,
    lensState: LensState,
    state: TripSheetState,
    scaffold: SheetHolder,
    width: Dp,
    content: @Composable BoxScope.(Int) -> Unit,
) {
    val trip = state.trip
    // A lens, switch or end changed while the panel was down brings it back; a window made again leaves it down.
    var shown by retain("side-shown") { mutableStateOf<Any?>(null) }
    val now = listOf(trip.mode, lensState.choice, lensState.toggles, trip.endpoints.key)
    LaunchedEffect(now) {
        if (shown != null && shown != now) scaffold.panel.raise()
        shown = now
    }
    Box(Modifier.fillMaxSize()) {
        content(WindowInsets.navigationBars.getBottom(LocalDensity.current))
        Box(
            Modifier
                .align(Alignment.BottomEnd)
                .safeDrawingPadding()
                .padding(top = CONTROL_MARGIN + CONTROL_TARGET + SIDE_GAP, end = SIDE_MARGIN, bottom = SIDE_GAP)
                .width(width),
        ) {
            Surface(
                shape = MaterialTheme.shapes.large,
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                shadowElevation = 6.dp,
            ) {
                Column(Modifier.readFirst().padding(top = NO_HANDLE_HEIGHT, bottom = FOOT_PADDING)) {
                    val bar = lensBarState(app, lensState, scaffold.factors)
                    if (bar != null) SheetLensBar(bar, state.dark, scaffold.takeIf { trip.endpoints.routing })
                    Box(Modifier.weight(1f, fill = false)) { TripSheetBody(state, onDirections = trip::directions) }
                }
            }
        }
    }
}

// Read before the legends over the map.
private fun Modifier.readFirst(): Modifier =
    semantics {
        isTraversalGroup = true
        traversalIndex = -1f
    }

// The panel as a bottom sheet, at its mode's heights.
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SheetScaffold(
    app: ScenicApplication,
    lensState: LensState,
    state: TripSheetState,
    scaffold: SheetHolder,
    content: @Composable BoxScope.(Int) -> Unit,
) {
    val trip = state.trip
    val sheet = scaffold.panel.sheet
    val mode = trip.mode
    val toggles = lensState.toggles
    // Routing opens at half the screen, and a lens, switch or end changed while it was down brings it back.
    LaunchedEffect(mode, lensState.choice, toggles, trip.endpoints.key) {
        if (mode == SheetMode.ROUTING) sheet.bottomSheetState.expand() else sheet.bottomSheetState.partialExpand()
    }
    val navigation = with(LocalDensity.current) { WindowInsets.navigationBars.getBottom(this).toDp() }
    val window = LocalWindowInfo.current.containerSize
    val windowHeight = with(LocalDensity.current) { window.height.toDp() }
    val most = windowHeight * if (largeFont()) TIGHT_SHEET_SHARE else SHEET_SHARE
    val lift = sheetLift(sheet.bottomSheetState, windowHeight, most + HANDLE_HEIGHT)
    val heights = remember { SheetHeights() }
    val atRest = mode != SheetMode.ROUTING || (scaffold.panel.minimized && state.routes?.chosen != null)
    val peek = heights.peek(mode)
    // A new height while the sheet still moves to the last one stops it short, so it moves again once that is laid out.
    LaunchedEffect(peek) {
        if (mode != SheetMode.ROUTING) {
            repeat(2) { withFrameNanos {} }
            sheet.bottomSheetState.partialExpand()
        }
    }
    BottomSheetScaffold(
        sheetPeekHeight = peek + navigation,
        sheetSwipeEnabled = mode == SheetMode.ROUTING,
        scaffoldState = sheet,
        sheetContainerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        sheetShadowElevation = 6.dp,
        sheetDragHandle = {
            if (mode == SheetMode.ROUTING) DragHandle() else Spacer(Modifier.height(NO_HANDLE_HEIGHT))
        },
        sheetContent = {
            Column(
                Modifier
                    .readFirst()
                    .heightIn(max = most)
                    .navigationBarsPadding()
                    .padding(bottom = FOOT_PADDING),
            ) {
                val bar = lensBarState(app, lensState, scaffold.factors)
                Measured({ heights.lensRow = it }) {
                    if (bar != null) SheetLensBar(bar, state.dark, scaffold.takeIf { trip.endpoints.routing })
                }
                Measured({ if (atRest) heights.rested(mode, it) }, Modifier.weight(1f, fill = false)) {
                    TripSheetBody(state, onDirections = trip::directions)
                }
            }
        },
    ) {
        Box(Modifier.fillMaxSize()) { content(lift) }
    }
}

// Its content, with `onHeight` told the height it takes.
@Composable
private fun Measured(onHeight: (Dp) -> Unit, modifier: Modifier = Modifier, content: @Composable () -> Unit) {
    val density = LocalDensity.current
    Box(modifier.onSizeChanged { onHeight(with(density) { it.height.toDp() }) }) { content() }
}

@Composable
private fun DragHandle() {
    Box(
        Modifier
            .padding(vertical = 8.dp)
            .size(width = 32.dp, height = 4.dp)
            .clip(RoundedCornerShape(2.dp))
            .background(MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.4f)),
    )
}

// How far the sheet stands over the map's foot, at `most` its full height, for the attribution button.
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun sheetLift(state: androidx.compose.material3.SheetState, windowHeight: Dp, most: Dp): Int {
    val density = LocalDensity.current
    val window = with(density) { windowHeight.roundToPx() }
    val cap = with(density) { most.roundToPx() }
    val lift by produceState(0, state, window, cap) {
        snapshotFlow { runCatching { state.requireOffset() }.getOrNull() }.collect { offset ->
            if (offset != null) value = (window - offset.toInt()).coerceIn(0, cap)
        }
    }
    return lift
}

// The lens row's state: the region's lenses and the routing switches it answers, by its graph once one is open.
private fun lensBarState(app: ScenicApplication, lensState: LensState, factors: List<String>?): LensBarState? {
    val lens = lensState.lens ?: return null
    val region = lensState.region
    val answers = { factor: String -> factors?.contains(factor) ?: app.lenses.answers(region, factor) }
    return LensBarState(
        lenses = lensState.lenses,
        active = lens.id,
        // The walked-streets switch is offered by this device's walks, not the graph.
        offered = SwitchesOffered(
            shade = answers("shade"),
            hill = answers("hill"),
            familiar = lensState.walksHere,
            ferry = answers("ferry"),
        ),
        toggles = lensState.toggles,
        onLens = { lensState.choose(lensState.choice.copy(lens = it)) },
        onToggles = lensState.setToggles,
    )
}

/** The panel's state, the switches the open router answers, and the trip's Minimize and Close. */
internal class SheetHolder(
    /** The panel. */
    val panel: PanelState,
    /** The factor keys the region's open router answers, null before one opens. */
    val factors: List<String>?,
    /** The web's X. */
    val onClose: () -> Unit,
    /** Puts the panel down, or back up, null while no route is chosen. */
    val onMinimize: (() -> Unit)?,
)

// The lens row with its switches, then a trip's buttons: Minimize while a route is chosen, and Close.
@Composable
private fun SheetLensBar(bar: LensBarState, dark: Boolean, trip: SheetHolder?) {
    if (trip == null) {
        LensBar(bar, dark)
    } else {
        LensBar(bar, dark) {
            trip.onMinimize?.let {
                if (trip.panel.minimized) {
                    SheetButton(R.drawable.ic_chevron_up, R.string.expand_directions, it)
                } else {
                    SheetButton(R.drawable.ic_chevron_down, R.string.minimize_directions, it)
                }
            }
            SheetButton(R.drawable.ic_close, R.string.close_directions, trip.onClose)
        }
    }
}

@Composable
private fun SheetButton(@DrawableRes icon: Int, @StringRes label: Int, onClick: () -> Unit) {
    IconButton(onClick = onClick, modifier = Modifier.size(width = 40.dp, height = 48.dp)) {
        Icon(painterResource(icon), stringResource(label), Modifier.size(18.dp))
    }
}
