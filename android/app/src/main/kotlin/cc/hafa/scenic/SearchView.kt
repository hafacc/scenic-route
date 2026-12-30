package cc.hafa.scenic

import androidx.annotation.DrawableRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.text.input.setTextAndPlaceCursorAtEnd
import androidx.compose.material3.ExpandedFullScreenSearchBar
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SearchBarDefaults
import androidx.compose.material3.SearchBarValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberSearchBarState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import cc.hafa.scenic.core.Debouncer
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Place
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.ResultIcon
import cc.hafa.scenic.core.SUBWAY_BLUE_DARK
import cc.hafa.scenic.core.SUBWAY_BLUE_LIGHT
import cc.hafa.scenic.core.SearchAnswer
import cc.hafa.scenic.core.SearchItem
import cc.hafa.scenic.core.SearchListView
import cc.hafa.scenic.core.TripLink
import cc.hafa.scenic.core.searchList
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch

// The tallest line the search bar shows whole, and the largest text that fits it.
private val MAX_LINE_HEIGHT = 24.dp
private val MAX_TEXT_SIZE = 20.dp

/**
 * The full-screen search over the map for the field being typed in: the field with its
 * placeholder and text, then the rows, or a notice in their place. Picking a row (or the IME
 * action, which picks the first) hands it to [onPick]; back closes it. A scenic.hafa.cc link
 * pasted in is opened ([onLink]) instead of searched.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SearchView(
    app: ScenicApplication,
    trip: TripState,
    context: SearchContext,
    onLink: (String) -> Unit,
    onPick: (Field, Place) -> Unit,
) {
    val field = trip.searching
    // Open at once when a rotation made the activity again with the search open.
    val searchBar = rememberSearchBarState(if (field != null) SearchBarValue.Expanded else SearchBarValue.Collapsed)
    val text = rememberTextFieldState()
    val scope = rememberCoroutineScope()
    LaunchedEffect(field) {
        if (field != null) {
            text.setTextAndPlaceCursorAtEnd(trip.searchText)
            searchBar.animateToExpanded()
        } else {
            searchBar.animateToCollapsed()
        }
    }
    // Back or the arrow collapses the bar; that closes the search. The bar's first value is not a
    // change, and would close a search the launch opened before the bar was made.
    LaunchedEffect(searchBar) {
        snapshotFlow { searchBar.currentValue }.drop(1).collect { value ->
            if (value == SearchBarValue.Collapsed) trip.closeSearch()
        }
    }
    val typed = text.text.toString()
    LaunchedEffect(typed) {
        if (field != null && TripLink.parse(typed) != null) {
            trip.closeSearch()
            onLink(typed.trim())
        } else if (field != null) {
            trip.type(typed)
        }
    }
    val myLocation = field == Field.START && context.hasFix
    val list = rememberSearchList(app, context, typed, myLocation)
    val pick = { picked: Place -> if (field != null) onPick(field, picked) }
    ExpandedFullScreenSearchBar(
        state = searchBar,
        inputField = {
            SearchBarDefaults.InputField(
                textFieldState = text,
                searchBarState = searchBar,
                textStyle = searchTextStyle(),
                onSearch = { list.first?.let { pick(Place(GeoPoint(it.lat, it.lng), it.text)) } },
                placeholder = { Text(stringResource(placeholder(field, context.hasFix)), style = searchTextStyle()) },
                leadingIcon = {
                    IconButton(onClick = { scope.launch { searchBar.animateToCollapsed() } }) {
                        Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                    }
                },
                trailingIcon = {
                    if (text.text.isNotEmpty()) {
                        IconButton(onClick = { text.setTextAndPlaceCursorAtEnd("") }) {
                            Icon(painterResource(R.drawable.ic_close), stringResource(R.string.clear_search))
                        }
                    }
                },
            )
        },
    ) {
        SearchRows(list, context, onMyLocation = trip::useMyLocation, onPick = pick)
    }
}

// The search text's style. The bar keeps its height at any text size, so very large text is held to what fits it.
@Composable
private fun searchTextStyle(): TextStyle {
    val style = MaterialTheme.typography.bodyLarge
    return with(LocalDensity.current) {
        style.copy(
            fontSize = minOf(style.fontSize.toDp(), MAX_TEXT_SIZE).toSp(),
            lineHeight = minOf(style.lineHeight.toDp(), MAX_LINE_HEIGHT).toSp(),
        )
    }
}

private fun placeholder(field: Field?, hasFix: Boolean): Int =
    if (field == Field.START) {
        if (hasFix) R.string.my_location else R.string.pick_a_start
    } else {
        R.string.where_to
    }

// The list for the text typed: asked after a pause in typing; "Still loading…" while the index loads.
@Composable
private fun rememberSearchList(
    app: ScenicApplication,
    context: SearchContext,
    typed: String,
    myLocation: Boolean,
): SearchListView {
    val regionId = context.region.id
    var answer by remember(regionId) { mutableStateOf<SearchAnswer>(SearchAnswer.Idle) }
    val debouncer = remember { Debouncer<String>() }
    val index by app.places.state.collectAsState()
    LaunchedEffect(typed, regionId) {
        val query = typed.trim()
        if (query.isEmpty()) {
            answer = SearchAnswer.Idle
            return@LaunchedEffect
        }
        debouncer.offer(query, System.currentTimeMillis())
        delay(debouncer.waitLeft(System.currentTimeMillis()) ?: 0L)
        val due = debouncer.take(System.currentTimeMillis()) ?: return@LaunchedEffect
        val loading = index?.takeIf { it.first == regionId }?.second
        if (loading !is PlaceIndex.Ready) answer = SearchAnswer.Loading(null)
        val rows = app.places.rows(regionId, due, context.center())
        answer = if (rows == null) SearchAnswer.Failed else SearchAnswer.Answered(rows)
    }
    // While loading, the bar follows the index file's bytes.
    val shown = (answer as? SearchAnswer.Loading)?.let {
        val loading = index?.takeIf { it.first == regionId }?.second as? PlaceIndex.Loading
        SearchAnswer.Loading(loading?.fraction)
    } ?: answer
    return searchList(shown, context.region, myLocation)
}

@Composable
private fun SearchRows(
    list: SearchListView,
    context: SearchContext,
    onMyLocation: () -> Unit,
    onPick: (Place) -> Unit,
) {
    LazyColumn {
        items(list.items) { item ->
            when (item) {
                SearchItem.MyLocation -> ResultRow(
                    R.drawable.ic_navigation,
                    context.accent,
                    stringResource(R.string.my_location),
                    context.accent,
                    onMyLocation,
                )
                is SearchItem.Result -> {
                    val (icon, tint) = glyph(item.icon, context.dark)
                    ResultRow(icon, tint, item.row.text, null) {
                        onPick(Place(GeoPoint(item.row.lat, item.row.lng), item.row.text))
                    }
                }
            }
        }
        list.notice?.let { notice ->
            item {
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp)) {
                    Text(
                        notice,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    list.progress?.let { fraction ->
                        LinearProgressIndicator(
                            progress = { fraction },
                            modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                            color = context.accent,
                            trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                        )
                    }
                }
            }
        }
    }
}

// result-glyph.svelte: gray glyphs, but a station's train in the subway's blue.
@Composable
private fun glyph(icon: ResultIcon, dark: Boolean): Pair<Int, Color> {
    val gray = MaterialTheme.colorScheme.onSurfaceVariant
    return when (icon) {
        ResultIcon.HOUSE -> R.drawable.ic_home_outline to gray
        ResultIcon.TRAIN -> R.drawable.ic_train to Color(if (dark) SUBWAY_BLUE_DARK else SUBWAY_BLUE_LIGHT)
        ResultIcon.SIGNPOST -> R.drawable.ic_signpost to gray
        ResultIcon.PLACE -> R.drawable.ic_place_outline to gray
    }
}

@Composable
private fun ResultRow(@DrawableRes icon: Int, tint: Color, text: String, ink: Color?, onClick: () -> Unit) {
    ListItem(
        leadingContent = { Icon(painterResource(icon), null, Modifier.size(20.dp), tint) },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier = Modifier.clickable(onClick = onClick),
    ) {
        Text(
            text,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            color = ink ?: Color.Unspecified,
            fontWeight = if (ink != null) FontWeight.Medium else null,
        )
    }
}
