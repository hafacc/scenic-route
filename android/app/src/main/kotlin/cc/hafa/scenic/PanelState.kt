package cc.hafa.scenic

import androidx.compose.material3.BottomSheetScaffoldState
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetScaffoldState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.coerceIn
import androidx.compose.ui.unit.dp

// A window this wide, a tablet's or an unfolded phone's, has room for the panel at its side.
private val WIDE_WINDOW = 600.dp

// The side panel's width, as the web's from a desktop's width, down to what a narrower window leaves it.
private val SIDE_WIDTH = 448.dp
private val MIN_SIDE_WIDTH = 320.dp

/** How far the side panel stands from the window's end. */
internal val SIDE_MARGIN = 16.dp

/** How far it stands from the window's foot, and from the map's buttons and the legends. */
internal val SIDE_GAP = 12.dp

/** The panel's width at the side of a wide window, beside a legend; null on a phone's, where it is a bottom sheet. */
@Composable
internal fun sidePanelWidth(): Dp? {
    val window = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.width.toDp() }
    val room = window - LEGEND_WIDTH - SIDE_GAP * 2 - SIDE_MARGIN
    return if (window < WIDE_WINDOW) null else room.coerceIn(MIN_SIDE_WIDTH, SIDE_WIDTH)
}

/**
 * The trip's panel: a bottom sheet, or at the side of a wide window a card, and whether it is down to its one row.
 * @property sheet The scaffold's state, whose sheet the trip collapses and expands.
 * @property sideWidth The side panel's width, null while the panel is a sheet.
 * @property covers How much of the map's end the side panel covers, in px.
 */
@Stable
@OptIn(ExperimentalMaterial3Api::class)
internal class PanelState(
    val sheet: BottomSheetScaffoldState,
    val sideWidth: Dp?,
    val covers: Int,
    sideDown: MutableState<Boolean>,
) {
    private var sideDown by sideDown

    /** Whether the panel is down. */
    val minimized: Boolean
        get() = if (sideWidth == null) {
            sheet.bottomSheetState.targetValue == SheetValue.PartiallyExpanded
        } else {
            sideDown
        }

    /** Brings the panel up. */
    suspend fun raise() {
        if (sideWidth == null) sheet.bottomSheetState.expand() else sideDown = false
    }

    /** Puts the panel down. */
    suspend fun lower() {
        if (sideWidth == null) sheet.bottomSheetState.partialExpand() else sideDown = true
    }
}

/** The panel's state for the window's width; a side panel put down stays so when the window is made again. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun rememberPanelState(): PanelState {
    val sheet = rememberBottomSheetScaffoldState()
    val sideWidth = sidePanelWidth()
    val sideDown = retain("side-down") { mutableStateOf(false) }
    val covers = with(LocalDensity.current) { sideWidth?.let { (it + SIDE_MARGIN).roundToPx() } ?: 0 }
    return remember(sheet, sideWidth, covers) { PanelState(sheet, sideWidth, covers, sideDown) }
}
