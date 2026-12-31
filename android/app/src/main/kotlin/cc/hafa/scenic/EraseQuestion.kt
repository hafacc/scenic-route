package cc.hafa.scenic

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp

/** Asks before something kept is erased for good, with the button that erases it in red. */
@Composable
internal fun EraseQuestion(
    @StringRes title: Int,
    @StringRes body: Int,
    @StringRes erase: Int,
    onDismiss: () -> Unit,
    onErase: () -> Unit,
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(title)) },
        text = { Text(stringResource(body)) },
        confirmButton = {
            val red = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.error)
            TextButton(onClick = onErase, colors = red) { Text(stringResource(erase)) }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(stringResource(R.string.cancel)) } },
    )
}

/** What is kept, and the button that erases it; with large text the button goes under. */
@Composable
internal fun KeptRow(kept: String, @StringRes erase: Int, enabled: Boolean = true, onErase: () -> Unit) {
    FlowRow(
        // The button's own padding brings its label in line with the group's words.
        Modifier.fillMaxWidth().padding(start = 32.dp, end = 20.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            kept,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        TextButton(onClick = onErase, enabled = enabled) { Text(stringResource(erase)) }
    }
}

/** How much of the map is kept, and "Clear stored maps", which asks first. */
@Composable
internal fun StoredMaps(kept: String, onClear: () -> Unit) {
    var asking by rememberSaveable { mutableStateOf(false) }
    KeptRow(kept, R.string.clear_stored_maps) { asking = true }
    if (asking) {
        ClearQuestion(onDismiss = { asking = false }) {
            asking = false
            onClear()
        }
    }
}

/** Asks before the viewed maps are cleared. */
@Composable
internal fun ClearQuestion(onDismiss: () -> Unit, onClear: () -> Unit) {
    EraseQuestion(R.string.clear_title, R.string.clear_body, R.string.clear, onDismiss, onClear)
}
