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
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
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
    val onTheme: (Theme) -> Unit,
    val onSettings: () -> Unit,
    val onAbout: () -> Unit,
)

// Feedback opens a new issue on the project's tracker, as the web's menu does.
private const val FEEDBACK_URL = "https://github.com/hafacc/scenic-route/issues/new"

// The widest a banner gets on a wide window.
private val BANNER_WIDTH = 480.dp

/** How far the map's buttons stand from the screen's top and end. */
internal val CONTROL_MARGIN = 16.dp

/** A map button's side. */
internal val CONTROL_SIZE = 40.dp

/** Which list the menu shows: its rows, or one row's choices. */
private enum class MenuPage { ROWS, REGION, THEME }

// Follow (when the location is offered; `location` says whether a usable fix is followed), share and the menu, top end:
// a column, or over a side panel a row.
@Suppress("LongParameterList") // the region and theme each menu page marks, and what the buttons do
@Composable
internal fun Controls(
    app: ScenicApplication,
    region: Region,
    location: Boolean?,
    theme: Theme,
    actions: MapControls,
    inRow: Boolean,
    modifier: Modifier = Modifier,
) {
    var page by remember { mutableStateOf<MenuPage?>(null) }
    val buttons = @Composable {
        if (location != null) {
            val icon = if (location) R.drawable.ic_my_location else R.drawable.ic_location_searching
            MapButton(icon, if (location) R.string.following else R.string.follow, actions.onLocate)
        }
        MapButton(R.drawable.ic_share, R.string.share, actions.onShare)
        Box {
            MapButton(R.drawable.ic_more_vert, R.string.menu) { page = MenuPage.ROWS }
            DropdownMenu(expanded = page != null, onDismissRequest = { page = null }) {
                when (page) {
                    MenuPage.REGION -> for (city in app.regions.cities) {
                        DropdownMenuItem(
                            text = { Text(city.name) },
                            leadingIcon = { Checked(city.id == region.id) },
                            onClick = {
                                page = null
                                actions.onRegion(city)
                            },
                        )
                    }
                    MenuPage.THEME -> for (option in Theme.entries) {
                        DropdownMenuItem(
                            text = { Text(option.label) },
                            leadingIcon = { Checked(option == theme) },
                            onClick = {
                                page = null
                                actions.onTheme(option)
                            },
                        )
                    }
                    else -> MenuRows(actions, onPage = { page = it }, close = { page = null })
                }
            }
        }
    }
    val place = modifier.safeDrawingPadding().padding(top = CONTROL_MARGIN, end = CONTROL_MARGIN)
    if (inRow) {
        Row(place, horizontalArrangement = Arrangement.spacedBy(16.dp)) { buttons() }
    } else {
        Column(place, verticalArrangement = Arrangement.spacedBy(16.dp)) { buttons() }
    }
}

// A round button over the map, white with a shadow as the web's.
@Composable
private fun MapButton(@DrawableRes icon: Int, @StringRes label: Int, onClick: () -> Unit) {
    Surface(
        onClick = onClick,
        modifier = Modifier.size(CONTROL_SIZE).semantics { role = Role.Button },
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
        shadowElevation = 3.dp,
    ) {
        Box(contentAlignment = Alignment.Center) { Icon(painterResource(icon), stringResource(label)) }
    }
}

@Composable
private fun Checked(checked: Boolean) {
    if (checked) {
        Icon(painterResource(R.drawable.ic_check), null)
    } else {
        Spacer(Modifier.size(24.dp))
    }
}

// The menu's rows in the web's order less the rows the apps leave out: Region, Theme, Feedback, Settings, About.
@Composable
private fun MenuRows(actions: MapControls, onPage: (MenuPage) -> Unit, close: () -> Unit) {
    val context = LocalContext.current
    val more = @Composable { Icon(painterResource(R.drawable.ic_chevron_right), null) }
    DropdownMenuItem(
        text = { Text(stringResource(R.string.region)) },
        trailingIcon = more,
        onClick = { onPage(MenuPage.REGION) },
    )
    DropdownMenuItem(
        text = { Text(stringResource(R.string.theme)) },
        trailingIcon = more,
        onClick = { onPage(MenuPage.THEME) },
    )
    DropdownMenuItem(
        text = {
            Column {
                Text(stringResource(R.string.feedback))
                Text(
                    stringResource(R.string.feedback_detail),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        onClick = {
            close()
            context.openLink(FEEDBACK_URL)
        },
    )
    DropdownMenuItem(
        text = { Text(stringResource(R.string.settings)) },
        onClick = {
            close()
            actions.onSettings()
        },
    )
    DropdownMenuItem(
        text = { Text(stringResource(R.string.about)) },
        onClick = {
            close()
            actions.onAbout()
        },
    )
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
