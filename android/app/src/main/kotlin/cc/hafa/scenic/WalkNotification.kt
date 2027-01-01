package cc.hafa.scenic

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent

private const val DIRECTIONS_CHANNEL = "walk"

/** The channel of the notification that says a walk is being remembered. */
internal const val RECORD_CHANNEL = "remembered-walks"

/** The channel [RECORD_CHANNEL] as the system has it, made if missing. */
internal fun recordChannel(context: Context): NotificationChannel =
    channel(context, RECORD_CHANNEL, R.string.record_channel)

private fun channel(context: Context, id: String, name: Int): NotificationChannel {
    val notifications = context.getSystemService(NotificationManager::class.java)
    val made = NotificationChannel(id, context.getString(name), NotificationManager.IMPORTANCE_LOW)
    notifications.createNotificationChannel(made)
    return notifications.getNotificationChannel(id) ?: made
}

/** The walk service's notification, for open [directions] or else for a walk being remembered. */
internal fun walkNotification(context: Context, directions: Boolean): Notification {
    val channel = if (directions) {
        channel(context, DIRECTIONS_CHANNEL, R.string.walk_channel)
    } else {
        recordChannel(context)
    }
    val open = PendingIntent.getActivity(
        context,
        0,
        Intent(context, MainActivity::class.java)
            .setAction(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER),
        PendingIntent.FLAG_IMMUTABLE,
    )
    val stop = PendingIntent.getService(
        context,
        0,
        Intent(context, WalkService::class.java).setAction(WalkService.ACTION_STOP),
        PendingIntent.FLAG_IMMUTABLE,
    )
    val title = if (directions) R.string.walk_following else R.string.walk_remembering
    val detail = if (directions) R.string.walk_detail else R.string.walk_remembering_detail
    return Notification.Builder(context, channel.id)
        .setSmallIcon(R.drawable.ic_directions_walk)
        .setColor(NOTIFICATION_TEAL)
        .setShowWhen(false)
        .setContentTitle(context.getString(title))
        .setContentText(context.getString(detail))
        .setContentIntent(open)
        .addAction(Notification.Action.Builder(null, context.getString(R.string.walk_stop), stop).build())
        .setOngoing(true)
        .setCategory(if (directions) Notification.CATEGORY_NAVIGATION else Notification.CATEGORY_SERVICE)
        .setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        .build()
}
