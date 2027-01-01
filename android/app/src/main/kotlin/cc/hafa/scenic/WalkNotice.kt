package cc.hafa.scenic

import android.Manifest
import android.app.Activity
import android.app.NotificationManager
import android.content.Intent
import android.content.pm.PackageManager
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import cc.hafa.scenic.core.NoticeStep
import cc.hafa.scenic.core.noticeStep
import cc.hafa.scenic.core.refusalOpensPage

/**
 * The button "Show a notification while walking": what the notice of a walk being remembered lacks,
 * and the ask or the system's page for it. Walks are remembered whether or not the notice shows.
 */
@Stable
internal class WalkNotice(private val activity: Activity, private val permissions: WalkPermissions) {
    private val notifications = activity.getSystemService(NotificationManager::class.java)
    private var explained = false
    private var step by mutableStateOf(read())

    /** Whether the notice can't be seen, read again on each return to the screen. */
    val hidden get() = step != null

    /** Asks for notifications. */
    lateinit var permission: ActivityResultLauncher<String>

    /** The button: asks for the permission, or opens the page that has the choice. */
    fun allow() {
        refresh()
        when (step) {
            NoticeStep.ASK -> {
                explained = explains()
                permission.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
            NoticeStep.OPEN_APP -> open(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
            NoticeStep.OPEN_CHANNEL -> open(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS) {
                putExtra(Settings.EXTRA_CHANNEL_ID, RECORD_CHANNEL)
            }
            null -> Unit
        }
    }

    /** The permission dialog answered or closed, or Android refused without showing it. */
    fun answered(granted: Boolean) {
        if (granted) {
            allow()
        } else {
            val page = refusalOpensPage(permissions.notificationsAnswered(activity), explained, explains())
            permissions.answerNotifications()
            if (page) open(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
        }
    }

    /** Reads what the system shows again. */
    fun refresh() {
        step = read()
    }

    private fun read(): NoticeStep? {
        val permission = ContextCompat.checkSelfPermission(activity, Manifest.permission.POST_NOTIFICATIONS)
        return noticeStep(
            permitted = permission == PackageManager.PERMISSION_GRANTED,
            enabled = notifications.areNotificationsEnabled(),
            blocked = recordChannel(activity).importance == NotificationManager.IMPORTANCE_NONE,
        )
    }

    private fun explains() = activity.shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS)

    private fun open(page: String, more: Intent.() -> Unit = {}) {
        activity.startActivity(Intent(page).putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName).apply(more))
    }
}

/** The notice's button, with its permission dialog, read again each time the screen resumes. */
@Composable
internal fun rememberWalkNotice(activity: Activity, permissions: WalkPermissions): WalkNotice {
    val notice = remember { WalkNotice(activity, permissions) }
    notice.permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        notice.answered(it)
    }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { notice.refresh() }
    return notice
}
