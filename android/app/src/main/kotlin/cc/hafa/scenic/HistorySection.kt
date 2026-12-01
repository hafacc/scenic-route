package cc.hafa.scenic

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import cc.hafa.scenic.core.WalkAccess
import cc.hafa.scenic.core.WalkAsk
import cc.hafa.scenic.core.disclosureNext
import cc.hafa.scenic.core.walksCountLine

// Both, so the dialog offers "Approximate" as the map's own ask does; only precise counts here.
private val LOCATION_ASK = arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)

/**
 * The History section's state: what the phone allows, and the flow "Remember where I walk" starts:
 * the location, the disclosure, physical activity, "Allow all the time" and notifications, in that
 * order, stopping at the first refusal, which leaves walks remembered only with the app open.
 */
@Stable
internal class HistoryState(private val app: ScenicApplication, private val activity: Activity) {
    private val memory = app.walkMemory
    private val permissions = app.walkPermissions
    private val steps = ArrayDeque<WalkAsk>()
    private var asking: String? = null

    // Whether Android offered its explanation before the ask: a refusal then, with none after, is its last.
    private var explained = false

    /** What the phone allows the switch, read again on each return to the screen. */
    var access by mutableStateOf(permissions.access())
        private set

    /** Whether the disclosure is open. */
    var disclosing by mutableStateOf(false)
        private set

    /** Whether "Forget my walks" is asking first. */
    var forgetting by mutableStateOf(false)

    /** Whether the last Forget left the walks in place. */
    var forgetFailed by mutableStateOf(false)
        private set

    /** Asks for one permission. */
    lateinit var permission: ActivityResultLauncher<String>

    /** Asks for the location. */
    lateinit var location: ActivityResultLauncher<Array<String>>

    /** The switch: it always turns on, then the flow asks for what it lacks. */
    fun turn(on: Boolean) {
        memory.turn(on)
        if (on) start()
    }

    /** Starts the flow over, as "Allow all the time" does. */
    fun start() {
        access = permissions.access()
        steps.clear()
        steps.addAll(access.asks())
        next()
    }

    /** The disclosure closed: [go] for Continue. */
    fun disclosed(go: Boolean) {
        disclosing = false
        if (go) next() else finish()
    }

    /** A permission dialog answered; a refusal Android will not ask again opens the app's settings next time. */
    fun answered(granted: Boolean) {
        val name = asking
        asking = null
        if (granted) {
            next()
        } else {
            if (name != null && explained && !activity.shouldShowRequestPermissionRationale(name)) {
                permissions.block(name)
            }
            finish()
        }
    }

    /** Forgets every walk, saying so if the file could not be emptied. */
    fun forget() {
        forgetting = false
        forgetFailed = false
        memory.forget { activity.runOnUiThread { forgetFailed = true } }
    }

    /** Reads what the phone allows again, and listens for walking as that says. */
    fun refresh() {
        access = permissions.access()
        memory.sync()
    }

    private fun next() {
        when (steps.removeFirstOrNull()) {
            null -> finish()
            WalkAsk.LOCATION -> ask(Manifest.permission.ACCESS_FINE_LOCATION) { location.launch(LOCATION_ASK) }
            WalkAsk.DISCLOSURE -> disclosing = true
            WalkAsk.ACTIVITY -> ask(Manifest.permission.ACTIVITY_RECOGNITION) { permission.launch(it) }
            WalkAsk.BACKGROUND -> ask(Manifest.permission.ACCESS_BACKGROUND_LOCATION) { permission.launch(it) }
            WalkAsk.NOTIFICATIONS -> ask(Manifest.permission.POST_NOTIFICATIONS) { permission.launch(it) }
        }
    }

    private fun ask(name: String, launch: (String) -> Unit) {
        if (permissions.blocked(name)) {
            val page = Uri.fromParts("package", app.packageName, null)
            activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, page))
            finish()
        } else {
            asking = name
            explained = activity.shouldShowRequestPermissionRationale(name)
            launch(name)
        }
    }

    private fun finish() {
        steps.clear()
        refresh()
    }
}

/** The History section's state, with its permission dialogs, read again each time the screen resumes. */
@Composable
internal fun rememberHistory(app: ScenicApplication): HistoryState {
    val activity = checkNotNull(LocalActivity.current) { "Settings outside an activity" }
    val history = remember { HistoryState(app, activity) }
    history.permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        history.answered(it)
    }
    history.location = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        history.answered(it[Manifest.permission.ACCESS_FINE_LOCATION] == true)
    }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { history.refresh() }
    return history
}

/**
 * The History section, as the web's: the caption, "Remember where I walk" with the line saying
 * whether walks are remembered with the app closed, and the count with "Forget my walks".
 */
internal fun LazyListScope.historyItems(history: HistoryState, memory: WalkMemory) {
    item { Heading(stringResource(R.string.history)) }
    item {
        Text(
            stringResource(R.string.history_caption),
            Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    item {
        val on by memory.on.collectAsState()
        val closed = history.access.inBackground
        ListItem(
            supportingContent = if (on) {
                { Text(stringResource(rememberingLine(history.access))) }
            } else {
                null
            },
            trailingContent = { Switch(checked = on, onCheckedChange = null) },
            modifier = Modifier.toggleable(value = on, role = Role.Switch, onValueChange = history::turn),
        ) { Text(stringResource(R.string.remember_walks)) }
        // Without Play services the phone cannot say when its owner walks, so there is nothing to allow.
        if (on && !closed && history.access.playServices) {
            OutlinedButton(onClick = history::start, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp)) {
                Text(stringResource(R.string.allow_all_the_time))
            }
        }
    }
    item {
        val count by memory.count.collectAsState()
        val waiting by memory.waiting.collectAsState()
        KeptRow(walksCountLine(count), R.string.forget_walks, enabled = count > 0 || waiting > 0) {
            history.forgetting = true
        }
    }
    if (history.forgetFailed) {
        item {
            Text(
                stringResource(R.string.forget_failed),
                Modifier.padding(horizontal = 16.dp),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
    }
    item { HorizontalDivider(Modifier.padding(top = 12.dp)) }
}

// The line under the switch while it is on.
private fun rememberingLine(access: WalkAccess): Int =
    when {
        !access.location -> R.string.remembering_off
        access.inBackground -> R.string.remembering_closed
        else -> R.string.remembering_open
    }

/** The in-app disclosure Google Play requires before the background location ask, while the flow shows it. */
@Composable
internal fun HistoryDisclosure(history: HistoryState) {
    if (!history.disclosing) return
    AlertDialog(
        onDismissRequest = { history.disclosed(false) },
        title = { Text(stringResource(R.string.disclosure_title)) },
        text = { Text(stringResource(R.string.disclosure_body) + "\n\n" + disclosureNext(history.access)) },
        confirmButton = {
            TextButton(onClick = { history.disclosed(true) }) { Text(stringResource(R.string.disclosure_continue)) }
        },
        dismissButton = {
            TextButton(onClick = { history.disclosed(false) }) { Text(stringResource(R.string.disclosure_not_now)) }
        },
    )
}

/** Asks before the walks are forgotten, once "Forget my walks" is tapped. */
@Composable
internal fun ForgetQuestion(history: HistoryState) {
    if (!history.forgetting) return
    EraseQuestion(
        R.string.forget_title,
        R.string.forget_body,
        R.string.forget,
        onDismiss = { history.forgetting = false },
        onErase = history::forget,
    )
}
