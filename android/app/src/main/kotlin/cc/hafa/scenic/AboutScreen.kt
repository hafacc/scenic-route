package cc.hafa.scenic

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.colorResource
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.core.content.pm.PackageInfoCompat
import cc.hafa.scenic.core.CreditSource
import cc.hafa.scenic.core.Region

// The web's lens-mode wording; its dialog's text describes the explorer, which the app lacks.
private fun intro(region: Region) =
    "Scenic Route finds nicer ways to walk across ${region.nameInSentence}. Pick a lens — trees, shelter from " +
        "the rain, history, street life or low pollen — and say where you're going; it offers a few routes that " +
        "trade a little time for more of what the lens looks for, and shows how much of it each one picks up. " +
        "The switches beside the lenses add sun or shade, fewer hills, and whether ferries count."

// The web's About page's pollen paragraph, verbatim.
private const val POLLEN =
    "The tree pollen overlay is an estimate, not a pollen count. It spreads each inventoried tree's expected " +
        "pollen over its crown and a few dozen meters around it, colored by the kind of tree, and turns each " +
        "kind on as its usual flowering season comes round on the date you pick. Canopy the tree inventories " +
        "don't name is counted as the city's average mix at half weight and drawn in sage. Zoomed in, it also " +
        "leans that spread up to 300 meters downwind with the hour's forecast wind from the National Weather " +
        "Service. The forecast is for open ground; real streets steer and block the wind in ways this does not " +
        "know. Tap a tree in its key to leave it out of the map. The Pollen lens, offered while something is in " +
        "flower, walks you around the trees still switched on. On a windy hour it also counts pollen blown onto " +
        "your route from trees upwind."

private const val SITE_ABOUT = "https://scenic.hafa.cc/about"
private const val SOURCE_CODE = "https://github.com/hafacc/scenic-route"

// The adaptive icon's foreground is 108 units with its art inside the middle 72.
private const val ICON_ART_SCALE = 108f / 72f

/**
 * About: what the app does in lens mode, the pollen estimate, [region]'s data sources with their
 * licenses, links to the site and the source code, and the app's version. Back closes it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AboutScreen(app: ScenicApplication, region: Region?, onBack: () -> Unit) {
    BackHandler(onBack = onBack)
    val shown = region ?: app.regions.cities.first()
    val sources = remember(shown.id) { app.credits.sources(shown.id) }
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.about)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                    }
                },
            )
        },
    ) { padding ->
        LazyColumn(contentPadding = padding) {
            item { Header() }
            item { Paragraph(intro(shown)) }
            item { Paragraph(POLLEN) }
            item { SectionTitle(stringResource(R.string.about_data, shown.name)) }
            items(sources, key = CreditSource::label) { SourceRow(it) }
            item { LinkRow(stringResource(R.string.about_more), SITE_ABOUT) }
            item { LinkRow(stringResource(R.string.about_source), SOURCE_CODE) }
            item { Version() }
        }
    }
}

@Composable
private fun Header() {
    Row(
        Modifier.padding(horizontal = 16.dp, vertical = 12.dp).semantics(mergeDescendants = true) {},
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(48.dp)
                .clip(MaterialTheme.shapes.medium)
                .background(colorResource(R.color.ic_launcher_background)),
            contentAlignment = Alignment.Center,
        ) {
            Image(
                painterResource(R.drawable.ic_launcher_foreground),
                contentDescription = null,
                modifier = Modifier.requiredSize((48 * ICON_ART_SCALE).dp),
            )
        }
        Spacer(Modifier.width(12.dp))
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text("Scenic Route", style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.SemiBold))
            Text(
                stringResource(R.string.about_tagline),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun Paragraph(text: String) {
    Text(text, Modifier.padding(horizontal = 16.dp, vertical = 8.dp), style = MaterialTheme.typography.bodyMedium)
}

@Composable
private fun SectionTitle(text: String) {
    Text(
        text,
        Modifier.padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 4.dp).semantics { heading() },
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

// A source's label over its detail; a detail with a license file links to it.
@Composable
private fun SourceRow(source: CreditSource) {
    val context = LocalContext.current
    val url = source.licenseUrl
    ListItem(
        supportingContent = {
            Text(
                source.detail,
                style = MaterialTheme.typography.bodySmall.copy(
                    textDecoration = if (url != null) TextDecoration.Underline else null,
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        modifier = if (url != null) {
            Modifier.clickable(role = Role.Button) { context.openLink(url) }
        } else {
            Modifier
        },
    ) { Text(source.label, style = MaterialTheme.typography.bodyMedium) }
}

@Composable
private fun LinkRow(label: String, url: String) {
    val context = LocalContext.current
    ListItem(
        modifier = Modifier.clickable(role = Role.Button) {
            context.openLink(url)
        },
    ) { Text(label, color = MaterialTheme.colorScheme.primary) }
}

// The app's version and build, as plain small text.
@Composable
private fun Version() {
    val context = LocalContext.current
    val info = remember { context.packageManager.getPackageInfo(context.packageName, 0) }
    Text(
        stringResource(R.string.about_version, info.versionName.orEmpty(), PackageInfoCompat.getLongVersionCode(info)),
        Modifier.padding(PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp)),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}
