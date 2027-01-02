package cc.hafa.scenic

import android.icu.text.ListFormatter
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListScope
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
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
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.core.content.pm.PackageInfoCompat
import cc.hafa.scenic.core.CreditSource
import cc.hafa.scenic.core.Region
import java.util.Locale

// Lens mode in the web's words; its dialog's text describes the explorer, which the app lacks.
private fun intro(regions: List<Region>) =
    "Pick a lens — trees, shelter from the rain, history, street life or low pollen — and say where you're going. " +
        "Scenic Route offers a few routes that trade a little time for more of what the lens looks for, and shows " +
        "how much of it each one picks up. The switches beside the lenses add sun or shade, fewer hills, and " +
        "whether ferries count. It works in ${NAME_LIST.format(regions.map(Region::nameInSentence))}."

// British, as the web's, for a list with no comma before "and".
private val NAME_LIST = ListFormatter.getInstance(Locale.UK)

private const val SITE_ABOUT = "https://scenic.hafa.cc/about"
private const val PRIVACY_POLICY = "https://scenic.hafa.cc/privacy"
private const val SOURCE_CODE = "https://github.com/hafacc/scenic-route"

// The adaptive icon's foreground is 108 units with its art inside the middle 72.
private const val ICON_ART_SCALE = 108f / 72f

/**
 * About: what the app does in lens mode, a row for each region that opens onto its data sources,
 * the sources every region shares, all with their licenses, links to the site and the source code,
 * and the app's version. Back closes it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AboutScreen(app: ScenicApplication, onBack: () -> Unit) {
    var opened by rememberSaveable { mutableStateOf(emptyList<String>()) }
    BackPage(onBack) {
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
            GroupedPage(padding) {
                aboutItems(app, opened) { id -> opened = if (id in opened) opened - id else opened + id }
            }
        }
    }
}

private fun LazyListScope.aboutItems(app: ScenicApplication, opened: List<String>, onRegion: (String) -> Unit) {
    val cities = app.regions.cities
    item { Header() }
    item { Paragraph(intro(cities)) }
    item { Heading(stringResource(R.string.about_data)) }
    cities.forEachIndexed { index, city ->
        val open = city.id in opened
        item(key = city.id) { RegionRow(GroupPlace(index, cities.size), city.name, open) { onRegion(city.id) } }
        if (open) {
            items(app.credits.regions[city.id].orEmpty(), key = { "${city.id} ${it.label}" }) {
                SourceRow(it, Modifier.animateItem().padding(horizontal = 16.dp))
            }
        }
    }
    item { SectionTitle(stringResource(R.string.about_everywhere)) }
    items(app.credits.shared, key = { "shared ${it.label}" }) { SourceRow(it) }
    item {
        Spacer(Modifier.height(24.dp))
        LinkRow(GroupPlace(0, 3), stringResource(R.string.about_more), SITE_ABOUT)
        LinkRow(GroupPlace(1, 3), stringResource(R.string.about_privacy), PRIVACY_POLICY)
        LinkRow(GroupPlace(2, 3), stringResource(R.string.about_source), SOURCE_CODE)
        Version()
    }
}

// A region's name, which opens and closes its sources under it.
@Composable
private fun LazyItemScope.RegionRow(place: GroupPlace, name: String, open: Boolean, onClick: () -> Unit) {
    val state = stringResource(if (open) R.string.about_region_open else R.string.about_region_closed)
    GroupRow(
        place,
        name,
        Modifier.animateItem().semantics { stateDescription = state },
        trailing = { Icon(painterResource(if (open) R.drawable.ic_chevron_up else R.drawable.ic_chevron_down), null) },
        onClick = onClick,
    )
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
private fun SourceRow(source: CreditSource, modifier: Modifier = Modifier) {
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
            modifier.clickable(role = Role.Button) { context.openLink(url) }
        } else {
            modifier
        },
    ) { Text(source.label, style = MaterialTheme.typography.bodyMedium) }
}

// A row opening a page in the browser.
@Composable
private fun LinkRow(place: GroupPlace, label: String, url: String) {
    val context = LocalContext.current
    GroupRow(
        place,
        label,
        trailing = { Icon(painterResource(R.drawable.ic_open_in_new), null) },
        onClick = { context.openLink(url) },
    )
}

// The app's version and build, as plain small text.
@Composable
private fun Version() {
    val context = LocalContext.current
    val info = remember { context.packageManager.getPackageInfo(context.packageName, 0) }
    Text(
        stringResource(R.string.about_version, info.versionName.orEmpty(), PackageInfoCompat.getLongVersionCode(info)),
        Modifier.padding(PaddingValues(start = 32.dp, end = 32.dp, top = 12.dp, bottom = 24.dp)),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}
