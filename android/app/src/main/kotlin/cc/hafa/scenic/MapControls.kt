package cc.hafa.scenic

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.annotation.DrawableRes
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenuGroup
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.DropdownMenuPopup
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MenuDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import cc.hafa.scenic.core.Region

/** What the map's top controls do. */
internal class MapControls(
    val onRegion: (Region) -> Unit,
    val onLocate: () -> Unit,
    val onShare: () -> Unit,
    val onSettings: () -> Unit,
    val onAbout: () -> Unit,
)

// Feedback opens a new issue on the project's tracker, as the web's menu does.
private const val FEEDBACK_URL = "https://github.com/hafacc/scenic-route/issues/new"

// The widest a banner gets on a wide window.
private val BANNER_WIDTH = 480.dp

/** How far the map's buttons' touch targets stand from the screen's top and end. */
internal val CONTROL_MARGIN = 12.dp

/** The side of a map button's touch target, which its circle sits in the middle of. */
internal val CONTROL_TARGET = 48.dp

// A map button's circle, and the gap between two touch targets, which leaves 16 dp between circles.
private val CONTROL_SIZE = 40.dp
private val CONTROL_GAP = 8.dp

// Follow (when the location is offered; `location` says whether a usable fix is followed), share and the menu, top end:
// a column, or over a side panel a row.
@Suppress("LongParameterList") // the region the menu names, what the buttons do and where they stand
@Composable
internal fun Controls(
    app: ScenicApplication,
    region: Region,
    location: Boolean?,
    actions: MapControls,
    inRow: Boolean,
    modifier: Modifier = Modifier,
) {
    var menu by remember { mutableStateOf(false) }
    var choosing by rememberSaveable { mutableStateOf(false) }
    val buttons = @Composable {
        if (location != null) {
            val icon = if (location) R.drawable.ic_my_location else R.drawable.ic_location_searching
            MapButton(icon, if (location) R.string.following else R.string.follow, actions.onLocate)
        }
        MapButton(R.drawable.ic_share, R.string.share, actions.onShare)
        Box {
            MapButton(R.drawable.ic_more_vert, R.string.menu) { menu = true }
            MapMenu(menu, region, actions, onRegion = { choosing = true }, onClose = { menu = false })
        }
    }
    val place = modifier.safeDrawingPadding().padding(top = CONTROL_MARGIN, end = CONTROL_MARGIN)
    if (inRow) {
        Row(place, horizontalArrangement = Arrangement.spacedBy(CONTROL_GAP)) { buttons() }
    } else {
        Column(place, verticalArrangement = Arrangement.spacedBy(CONTROL_GAP)) { buttons() }
    }
    if (choosing) {
        val choices = app.regions.cities.map { Choice(it, it.name) }
        ChoiceDialog(R.string.region, choices, region, onDismiss = { choosing = false }, onChoose = actions.onRegion)
    }
}

// A round button over the map, white with a shadow as the web's.
@Composable
private fun MapButton(@DrawableRes icon: Int, @StringRes label: Int, onClick: () -> Unit) {
    Surface(
        onClick = onClick,
        modifier = Modifier.semantics { role = Role.Button },
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        shadowElevation = 3.dp,
    ) {
        // Sized here and not on the surface, which reserves the touch target around it.
        Box(Modifier.size(CONTROL_SIZE), contentAlignment = Alignment.Center) {
            Icon(painterResource(icon), stringResource(label))
        }
    }
}

/** One row of the menu: its icon, its label and, for Region, the one in view. */
private class MenuRow(
    @DrawableRes val icon: Int,
    @StringRes val label: Int,
    val detail: String? = null,
    val onClick: () -> Unit,
)

// The menu under its button: Region, then About, Settings and Feedback, every measure Material's own.
@Composable
private fun MapMenu(
    open: Boolean,
    region: Region,
    actions: MapControls,
    onRegion: () -> Unit,
    onClose: () -> Unit,
) {
    val context = LocalContext.current
    val rows = listOf(
        MenuRow(R.drawable.ic_map, R.string.region, region.name, onRegion),
        MenuRow(R.drawable.ic_info, R.string.about, onClick = actions.onAbout),
        MenuRow(R.drawable.ic_settings, R.string.settings, onClick = actions.onSettings),
        MenuRow(R.drawable.ic_chat_bubble, R.string.feedback) { context.openLink(FEEDBACK_URL) },
    )
    DropdownMenuPopup(expanded = open, onDismissRequest = onClose) {
        DropdownMenuGroup(shapes = MenuDefaults.groupShape(0, 1)) {
            rows.forEachIndexed { index, row ->
                // Region is about the map; the rest are about the app.
                if (index == 1) HorizontalDivider(Modifier.padding(MenuDefaults.HorizontalDividerPadding))
                DropdownMenuItem(
                    onClick = {
                        onClose()
                        row.onClick()
                    },
                    text = { Text(stringResource(row.label)) },
                    shape = MenuDefaults.itemShape(index, rows.size).shape,
                    leadingIcon = {
                        Icon(painterResource(row.icon), null, Modifier.size(MenuDefaults.LeadingIconSize))
                    },
                    supportingText = row.detail?.let { { Text(it) } },
                )
            }
        }
    }
}

// The banner slot over the layer card: the basemap failing, a newer data generation, and the location blocked.
@Composable
internal fun Banners(app: ScenicApplication, location: LocationProblem?) {
    val context = LocalContext.current
    val basemapFailing by app.basemapFailing.collectAsState()
    val newer by app.newerGeneration.collectAsState()
    var dismissed by rememberSaveable { mutableStateOf(false) }
    // Each kind once, until dismissed.
    var locationDismissed by rememberSaveable { mutableStateOf(emptySet<LocationProblem>()) }
    Column(Modifier.widthIn(max = BANNER_WIDTH)) {
        if (basemapFailing) Banner(stringResource(R.string.basemap_unavailable), null)
        if (newer && !dismissed) Banner(stringResource(R.string.update_the_app), { dismissed = true })
        if (location != null && location !in locationDismissed) {
            val dismiss = { locationDismissed = locationDismissed + location }
            if (location == LocationProblem.DENIED) {
                val openSettings = {
                    val uri = Uri.fromParts("package", context.packageName, null)
                    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, uri))
                }
                val action = stringResource(R.string.open_settings) to openSettings
                Banner(stringResource(R.string.location_denied), dismiss, action)
            } else {
                Banner(stringResource(R.string.location_failed), dismiss)
            }
        }
    }
}

@Composable
private fun Banner(text: String, onDismiss: (() -> Unit)?, action: Pair<String, () -> Unit>? = null) {
    Surface(
        color = MaterialTheme.colorScheme.inverseSurface,
        contentColor = MaterialTheme.colorScheme.inverseOnSurface,
        shape = MaterialTheme.shapes.large,
        shadowElevation = 4.dp,
        modifier = Modifier.padding(top = 8.dp).fillMaxWidth(),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            val bottom = if (action == null) 12.dp else 0.dp
            val end = if (onDismiss == null) 16.dp else 0.dp
            Column(Modifier.weight(1f).padding(start = 16.dp, top = 12.dp, end = end, bottom = bottom)) {
                Text(text, style = MaterialTheme.typography.bodyMedium)
                action?.let { (label, onClick) ->
                    TextButton(
                        onClick = onClick,
                        // The label starts under the banner's text.
                        modifier = Modifier.offset(x = (-12).dp),
                        colors = ButtonDefaults.textButtonColors(
                            contentColor = MaterialTheme.colorScheme.inversePrimary,
                        ),
                    ) { Text(label) }
                }
            }
            if (onDismiss != null) {
                IconButton(onClick = onDismiss) {
                    Icon(painterResource(R.drawable.ic_close), stringResource(R.string.dismiss))
                }
            }
        }
    }
}
