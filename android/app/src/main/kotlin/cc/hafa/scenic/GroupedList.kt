package cc.hafa.scenic

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.coerceAtLeast
import androidx.compose.ui.unit.dp

// The widest a page's rows get on a wide window.
private val PAGE_WIDTH = 640.dp

// How far a group's rows stand from the page's sides, and its words, which line up with the rows' own.
private val GROUP_MARGIN = 16.dp
private val TEXT_MARGIN = 32.dp

/** A row's place in its group, which rounds the group's outer corners. */
internal data class GroupPlace(val index: Int, val count: Int)

/** A scrolling page of groups, its rows held to a readable width in the middle of a wide window. */
@Composable
internal fun GroupedPage(padding: PaddingValues, content: LazyListScope.() -> Unit) {
    val direction = LocalLayoutDirection.current
    val start = padding.calculateStartPadding(direction)
    val end = padding.calculateEndPadding(direction)
    BoxWithConstraints(Modifier.fillMaxSize().padding(start = start, end = end)) {
        // Padding, not a narrower list, so a drag beside the rows still scrolls.
        val sides = ((maxWidth - PAGE_WIDTH) / 2).coerceAtLeast(0.dp)
        val room = PaddingValues(sides, padding.calculateTopPadding(), sides, padding.calculateBottomPadding())
        LazyColumn(Modifier.fillMaxSize(), contentPadding = room, content = content)
    }
}

/** A group's heading. */
@Composable
internal fun Heading(text: String) {
    Text(
        text,
        Modifier.padding(start = TEXT_MARGIN, end = TEXT_MARGIN, top = 24.dp, bottom = 8.dp).semantics { heading() },
        style = MaterialTheme.typography.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

/** What a group is about, under its heading. */
@Composable
internal fun Caption(text: String) {
    Text(
        text,
        Modifier.padding(start = TEXT_MARGIN, end = TEXT_MARGIN, bottom = 12.dp),
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** One row of a group: a label over what it stands at, tappable when it does something. */
@Suppress("LongParameterList") // the row's place, its words, its slots and the tap
@Composable
internal fun GroupRow(
    place: GroupPlace,
    label: String,
    modifier: Modifier = Modifier,
    detail: @Composable (() -> Unit)? = null,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
) {
    val shapes = ListItemDefaults.segmentedShapes(place.index, place.count)
    // The stock container is the page's own color here, which would hide the group.
    val colors = ListItemDefaults.segmentedColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow)
    if (onClick == null) {
        SegmentedListItem(
            shapes = shapes,
            modifier = modifier.inGroup(place),
            supportingContent = detail,
            trailingContent = trailing,
            colors = colors,
        ) { Text(label) }
    } else {
        SegmentedListItem(
            onClick = onClick,
            shapes = shapes,
            modifier = modifier.inGroup(place),
            supportingContent = detail,
            trailingContent = trailing,
            colors = colors,
        ) { Text(label) }
    }
}

/** One row of a group that is a switch. */
@Composable
internal fun GroupSwitch(
    place: GroupPlace,
    label: String,
    detail: String?,
    on: Boolean,
    onChange: (Boolean) -> Unit,
) {
    val shapes = ListItemDefaults.segmentedShapes(place.index, place.count)
    // Not the checkable row, which announces a checkbox and fills with color while on.
    SegmentedListItem(
        shapes = shapes,
        modifier = Modifier
            .inGroup(place)
            .clip(shapes.shape)
            .toggleable(value = on, role = Role.Switch, onValueChange = onChange),
        supportingContent = detail?.let { { Text(it) } },
        trailingContent = { Switch(checked = on, onCheckedChange = null) },
        colors = ListItemDefaults.segmentedColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
    ) { Text(label) }
}

private fun Modifier.inGroup(place: GroupPlace): Modifier =
    padding(
        start = GROUP_MARGIN,
        end = GROUP_MARGIN,
        bottom = if (place.index < place.count - 1) ListItemDefaults.SegmentedGap else 0.dp,
    )

/** One choice in a [ChoiceDialog]: its label, and what it means when the label alone doesn't say. */
internal data class Choice<T>(val value: T, val label: String, val detail: String? = null)

/** Radio buttons in a dialog titled as the row that opened it; picking one applies it and closes. */
@Composable
internal fun <T> ChoiceDialog(
    @StringRes title: Int,
    choices: List<Choice<T>>,
    chosen: T?,
    onDismiss: () -> Unit,
    onChoose: (T) -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()).selectableGroup()) {
                for (choice in choices) {
                    ChoiceRow(choice, choice.value == chosen) {
                        onDismiss()
                        onChoose(choice.value)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

@Composable
private fun ChoiceRow(choice: Choice<*>, selected: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .selectable(selected = selected, role = Role.RadioButton, onClick = onClick)
            .padding(vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null)
        Column {
            Text(
                choice.label,
                style = MaterialTheme.typography.bodyLarge,
                color = MaterialTheme.colorScheme.onSurface,
            )
            choice.detail?.let { Text(it, style = MaterialTheme.typography.bodyMedium) }
        }
    }
}
