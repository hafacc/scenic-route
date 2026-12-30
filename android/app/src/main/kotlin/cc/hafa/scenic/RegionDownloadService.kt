package cc.hafa.scenic

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.job.JobParameters
import android.app.job.JobService
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import android.util.Log
import cc.hafa.scenic.core.DownloadJob
import cc.hafa.scenic.core.ffi.DownloadCancel
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.regionRow
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

private const val CHANNEL = "downloads"
private const val ACTION_CANCEL = "cc.hafa.scenic.action.CANCEL_DOWNLOAD"
// The notification is redrawn at most this often.
private const val NOTIFY_EVERY_MS = 1000L
private const val PERCENT = 100

/**
 * Runs a first download the person started, as a user-initiated data transfer job: the system
 * lets it run past a background job's few minutes, for as long as the download takes, while its
 * notification shows the progress and a Cancel that forgets the download, as the settings' Cancel
 * does. A stop by the system (the network gone, say) runs it again later; one by the person, from
 * the notification or the system's running apps list, forgets it.
 */
// Its jobs are scheduled in a namespace of their own, so their ids never meet WorkManager's.
@SuppressLint("SpecifyJobSchedulerIdRange")
class RegionDownloadService : JobService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val running = ConcurrentHashMap<Int, Pair<Job, DownloadCancel>>()

    override fun onStartJob(params: JobParameters): Boolean {
        val region = params.extras.getString(REGION) ?: return false
        val wifiOnly = params.extras.getBoolean(WIFI_ONLY)
        val app = application as ScenicApplication
        setNotification(params, region, null)
        val cancel = DownloadCancel()
        // Started once it is in `running`, which says whether it still runs.
        val job = scope.launch(start = CoroutineStart.LAZY) {
            var notifiedAt = 0L
            val reschedule = try {
                app.start()
                val folder = File(noBackupFilesDir, "downloads/transfer-${params.jobId}")
                val fetch = RegionFetch(app, region, folder, cancel, { !running.containsKey(params.jobId) }) {
                    val transfer = Transfer(wifiOnly, running = true, it.done, it.total, it.landed)
                    Downloads.transferState.update { all -> all + (region to transfer) }
                    val at = SystemClock.elapsedRealtime()
                    if (at - notifiedAt >= NOTIFY_EVERY_MS) {
                        notifiedAt = at
                        setNotification(params, region, it)
                    }
                }
                fetch.run(measure = true)
                false
            } catch (error: ScenicException) {
                // A stop cancels the file being fetched, which ends here too.
                if (running.containsKey(params.jobId)) Log.w(STORE_TAG, "download $region stopped: ${error.message}")
                true
            }
            // A stopped job is ended by onStopJob, which says whether it runs again.
            if (running.remove(params.jobId) != null) {
                Downloads.transferState.update { it - region }
                jobFinished(params, reschedule)
            }
        }
        running[params.jobId] = job to cancel
        job.start()
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean {
        running.remove(params.jobId)?.let { (job, cancel) ->
            cancel.cancel()
            job.cancel()
        }
        val region = params.extras.getString(REGION)
        val byPerson = params.stopReason == JobParameters.STOP_REASON_USER
        val byApp = params.stopReason == JobParameters.STOP_REASON_CANCELLED_BY_APP
        if (region != null && byPerson) {
            // Not in `scope`, which ends with the service.
            val app = application as ScenicApplication
            CoroutineScope(Dispatchers.IO).launch {
                app.start()
                Downloads.remove(app, region)
            }
        } else if (region != null && !byApp) {
            // Queued again until the system runs it.
            Downloads.transferState.update { it + (region to Transfer(params.extras.getBoolean(WIFI_ONLY))) }
        }
        return !byPerson && !byApp
    }

    // OkHttp follows the default network on its own.
    override fun onNetworkChanged(params: JobParameters) = Unit

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun setNotification(params: JobParameters, region: String, progress: FetchProgress?) {
        setNotification(
            params,
            params.jobId,
            notification(region, progress),
            JOB_END_NOTIFICATION_POLICY_REMOVE,
        )
    }

    private fun notification(region: String, progress: FetchProgress?): Notification {
        val notifications = getSystemService(NotificationManager::class.java)
        notifications.createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.download_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val app = application as ScenicApplication
        val name = app.regions.cities.firstOrNull { it.id == region }?.name ?: region
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).setAction(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val cancel = PendingIntent.getBroadcast(
            this,
            region.hashCode(),
            Intent(this, DownloadCancelReceiver::class.java).setAction(ACTION_CANCEL).putExtra(REGION, region),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val cancelAction = Notification.Action.Builder(null, getString(R.string.cancel), cancel).build()
        val builder = Notification.Builder(this, CHANNEL)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setColor(NOTIFICATION_TEAL)
            .setShowWhen(false)
            .setContentTitle(getString(R.string.downloading_region, name))
            .setContentIntent(open)
            .addAction(cancelAction)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setCategory(Notification.CATEGORY_PROGRESS)
        val row = progress?.let { regionRow(null, DownloadJob.Running(false, it.done, it.total), null) }
        val fraction = row?.progress?.takeIf { progress.total != null && progress.total > 0uL }
        if (fraction == null) {
            builder.setProgress(0, 0, true)
        } else {
            builder.setProgress(PERCENT, (fraction * PERCENT).toInt(), false)
        }
        row?.let { builder.setContentText(it.detail) }
        return builder.build()
    }
}

/** The download notification's Cancel: stops the region's job and forgets its download. */
class DownloadCancelReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val region = intent.getStringExtra(REGION) ?: return
        val app = context.applicationContext as ScenicApplication
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                app.start()
                Downloads.remove(app, region)
            } finally {
                pending.finish()
            }
        }
    }
}
