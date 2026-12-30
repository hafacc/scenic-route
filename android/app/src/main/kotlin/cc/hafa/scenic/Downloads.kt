package cc.hafa.scenic

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.os.PersistableBundle
import android.os.SystemClock
import android.util.Log
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkInfo
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import cc.hafa.scenic.core.DownloadJob
import cc.hafa.scenic.core.ffi.DownloadCancel
import cc.hafa.scenic.core.ffi.DownloadItem
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.ScenicException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

internal const val REGION = "region"
internal const val WIFI_ONLY = "wifiOnly"
private const val DONE = "done"
private const val TOTAL = "total"
private const val LANDED = "landed"
private const val TAG = "download"
private const val UPDATE_TAG = "download-update"
private const val WIFI_TAG = "download-wifi"
private const val OK = 200
// A progress report at most this often: a worker's goes through WorkManager's database, a
// transfer's redraws its notification.
private const val PROGRESS_EVERY_MS = 250L
// Runs of an update job before it gives up until the next refresh starts it again; a file the
// server refuses would otherwise retry forever.
private const val MAX_ATTEMPTS = 5
// The first downloads' own namespace, apart from the ids WorkManager gives its jobs.
private const val TRANSFER_NAMESPACE = "region-downloads"

/**
 * A first download the person started, as the settings show it: queued, or running with its
 * progress.
 * @property wifiOnly Whether it waits for Wi-Fi.
 * @property running Whether its job runs now.
 * @property done Bytes so far.
 * @property total Bytes in all, null until known.
 * @property landed Files handed to the store so far.
 */
data class Transfer(
    val wifiOnly: Boolean,
    val running: Boolean = false,
    val done: ULong = 0u,
    val total: ULong? = null,
    val landed: Int = 0,
)

/**
 * "Download this region": starting, stopping and reading the download jobs. A first download is a
 * user-initiated data transfer job ([RegionDownloadService]), which the system lets run as long as
 * the download takes, with a notification of its own; an update of a downloaded region is an
 * ordinary background job ([DownloadWorker]).
 */
object Downloads {
    /** The unique work name of a region's update job. */
    fun workName(region: String): String = "download-$region"

    /** The tag every update job carries, to watch them all at once. */
    const val ALL = TAG

    /** The first downloads queued or running, by region, as [RegionDownloadService] reports them. */
    internal val transferState = MutableStateFlow(emptyMap<String, Transfer>())

    /** The first downloads queued or running, by region. */
    val transfers: StateFlow<Map<String, Transfer>> = transferState

    // Held across pinning and scheduling, and across canceling and unpinning, so a Download and a
    // Remove never interleave into a region pinned, or a job queued, after its removal.
    private val pinLock = Any()

    /**
     * Marks the region downloaded with its network choice and queues its job: on Wi-Fi only when
     * [wifiOnly], else on any connection. [update] says the region was downloaded before. A first
     * download must start while the app is in front. The store may fetch a season table first, so
     * call it off the main thread.
     */
    fun start(context: Context, region: String, wifiOnly: Boolean, update: Boolean) {
        val app = context.applicationContext as ScenicApplication
        val scheduler = scheduler(app)
        synchronized(pinLock) {
            // A first download still under way fetches whatever an update would.
            if (update && scheduler.getPendingJob(jobId(region)) != null) return
            app.store.pinRegion(region, wifiOnly)
            if (update || !transfer(app, scheduler, region, wifiOnly)) enqueue(app, region, wifiOnly, update)
        }
    }

    // Schedules a first download as a user-initiated data transfer; false when the system refuses.
    private fun transfer(context: Context, scheduler: JobScheduler, region: String, wifiOnly: Boolean): Boolean {
        val network = if (wifiOnly) JobInfo.NETWORK_TYPE_UNMETERED else JobInfo.NETWORK_TYPE_ANY
        val job = JobInfo.Builder(jobId(region), ComponentName(context, RegionDownloadService::class.java))
            .setUserInitiated(true)
            .setRequiredNetworkType(network)
            .setExtras(
                PersistableBundle().apply {
                    putString(REGION, region)
                    putBoolean(WIFI_ONLY, wifiOnly)
                },
            )
            .build()
        val scheduled = try {
            scheduler.schedule(job) == JobScheduler.RESULT_SUCCESS
        } catch (refused: IllegalArgumentException) {
            Log.w(STORE_TAG, "download $region not scheduled: ${refused.message}")
            false
        } catch (refused: SecurityException) {
            Log.w(STORE_TAG, "download $region not scheduled: ${refused.message}")
            false
        }
        if (scheduled) transferState.update { it + (region to Transfer(wifiOnly)) }
        return scheduled
    }

    private fun enqueue(context: Context, region: String, wifiOnly: Boolean, update: Boolean) {
        val network = if (wifiOnly) NetworkType.UNMETERED else NetworkType.CONNECTED
        val request = OneTimeWorkRequestBuilder<DownloadWorker>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(network).build())
            .setInputData(workDataOf(REGION to region))
            .addTag(TAG)
            .addTag(regionTag(region))
            .apply {
                if (update) addTag(UPDATE_TAG)
                if (wifiOnly) addTag(WIFI_TAG)
            }
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(workName(region), ExistingWorkPolicy.KEEP, request)
    }

    /** Stops the region's job and forgets the download; its files fall back under the caps. */
    fun remove(context: Context, region: String) {
        synchronized(pinLock) {
            WorkManager.getInstance(context).cancelUniqueWork(workName(region))
            scheduler(context).cancel(jobId(region))
            transferState.update { it - region }
            // A file landing meanwhile stays unpinned: the store pins it only while the region is.
            (context.applicationContext as ScenicApplication).store.unpinRegion(region)
        }
    }

    /** Reads the first downloads the system still holds, as after the app's process was stopped. */
    fun reload(context: Context) {
        val pending = scheduler(context).allPendingJobs.mapNotNull { job ->
            job.extras.getString(REGION)?.let { it to job.extras.getBoolean(WIFI_ONLY) }
        }
        transferState.update { known ->
            pending.associate { (region, wifiOnly) -> region to (known[region] ?: Transfer(wifiOnly)) }
        }
    }

    /** How many files the job has handed to the store so far. */
    fun filesLanded(info: WorkInfo): Int = info.progress.getInt(LANDED, 0)

    /** The tag that names a job's region. */
    fun regionTag(region: String): String = "$TAG-region-$region"

    /**
     * What the unfinished job for [region] is doing, on the phone's [network] now: its first
     * download among [transfers], else its update job among [infos].
     */
    fun job(infos: List<WorkInfo>, transfers: Map<String, Transfer>, region: String, network: NetworkNow): DownloadJob {
        val transfer = transfers[region]
        val info = infos.firstOrNull { regionTag(region) in it.tags && !it.state.isFinished }
        val update = info != null && UPDATE_TAG in info.tags
        return if (transfer != null && transfer.running) {
            DownloadJob.Running(update = false, done = transfer.done, total = transfer.total)
        } else if (transfer != null) {
            val ready = if (transfer.wifiOnly) network.unmetered else network.connected
            DownloadJob.Waiting(update = false, wifiOnly = transfer.wifiOnly, networkReady = ready)
        } else if (info == null) {
            DownloadJob.Idle
        } else if (info.state == WorkInfo.State.RUNNING) {
            val total = info.progress.getLong(TOTAL, 0L)
            DownloadJob.Running(
                update = update,
                done = info.progress.getLong(DONE, 0L).toULong(),
                total = total.takeIf { it > 0 }?.toULong(),
            )
        } else {
            val wifiOnly = WIFI_TAG in info.tags
            val ready = if (wifiOnly) network.unmetered else network.connected
            DownloadJob.Waiting(update = update, wifiOnly = wifiOnly, networkReady = ready)
        }
    }
}

// The scheduler's view of the first downloads.
private fun scheduler(context: Context): JobScheduler =
    context.getSystemService(JobScheduler::class.java).forNamespace(TRANSFER_NAMESPACE)

// A region's first download job id.
private fun jobId(region: String): Int = region.hashCode()

/**
 * The phone's network: any connection, and an unmetered one (Wi-Fi).
 * @property connected Any validated connection.
 * @property unmetered An unmetered one (Wi-Fi).
 */
data class NetworkNow(val connected: Boolean, val unmetered: Boolean)

/** A download's progress: bytes done, bytes in all (null when not measured), files handed to the store. */
internal data class FetchProgress(val done: ULong, val total: ULong?, val landed: Int)

/** What one run of a region's download came to. */
internal enum class FetchOutcome {
    /** Every file listed was fetched. */
    FETCHED,

    /** The server refused some; the region stays incomplete. */
    REFUSED,

    /** The job was stopped. */
    STOPPED,
}

// What became of one file of a download.
private enum class FileOutcome { LANDED, FAILED, STOPPED }

/**
 * One run of a region's download: fetches what the store still lacks, one file at a time, into
 * [folder], and hands each to the store, which pins it; then adopts a waiting unit map. A stopped
 * or failed run resumes by running again, since files already on disk under the wanted hash are
 * not listed. [stopped] says the job was stopped; [report] hears the progress.
 */
@Suppress("LongParameterList") // the job's region, where it writes, and how it stops and reports
internal class RegionFetch(
    private val app: ScenicApplication,
    private val region: String,
    private val folder: File,
    private val cancel: DownloadCancel,
    private val stopped: () -> Boolean,
    private val report: (FetchProgress) -> Unit,
) {
    /**
     * Fetches the missing files. With [measure], a HEAD per file first gives the total; a retry
     * skips them and counts its bytes without one. Throws [ScenicException] when the store can't
     * list them.
     */
    fun run(measure: Boolean): FetchOutcome {
        val store = app.store
        val items = store.downloadList(region, System.currentTimeMillis())
        val held = store.downloads().firstOrNull { it.region == region }?.bytes ?: 0uL
        val total = if (measure) held + items.sumOf { app.transport.size(it.url) ?: 0uL } else null
        var done = held
        var landed = 0
        var failed = 0
        report(FetchProgress(done, total, landed))
        folder.mkdirs()
        try {
            for (item in items) {
                var fileBytes = 0uL
                val listener = progress(FetchProgress(done, total, landed)) { fileBytes = it }
                val outcome = fetchFile(item, File(folder, item.hash), listener)
                if (outcome == FileOutcome.STOPPED) return FetchOutcome.STOPPED
                if (outcome == FileOutcome.LANDED) landed += 1 else failed += 1
                done += fileBytes
                report(FetchProgress(done, total, landed))
            }
        } finally {
            folder.deleteRecursively()
        }
        val adopted = store.adoptPending()
        if (adopted.sweptFiles > 0u) Log.i(STORE_TAG, "swept ${adopted.sweptFiles} files ${adopted.sweptBytes}")
        val record = store.downloads().firstOrNull { it.region == region }
        if (record?.complete == true) {
            Log.i(STORE_TAG, "download $region complete ${record.bytes}")
        } else {
            Log.i(STORE_TAG, "download $region incomplete ${record?.bytes ?: 0u}")
        }
        return if (failed > 0) FetchOutcome.REFUSED else FetchOutcome.FETCHED
    }

    // Fetches one file into `temp` and hands it to the store, unless the job was stopped meanwhile.
    private fun fetchFile(item: DownloadItem, temp: File, listener: ProgressListener): FileOutcome {
        val status = if (stopped()) null else app.transport.download(item.url, temp.path, listener, cancel).toInt()
        return if (status == null || stopped()) {
            temp.delete()
            FileOutcome.STOPPED
        } else if (status == OK) {
            app.store.adopt(region, item, temp.path)
            FileOutcome.LANDED
        } else {
            Log.w(STORE_TAG, "download $region: ${item.path} answered HTTP $status")
            FileOutcome.FAILED
        }
    }

    // Hands this file's bytes so far to `onBytes`, and reports the job's, `before` plus them, at
    // most every PROGRESS_EVERY_MS.
    private fun progress(before: FetchProgress, onBytes: (ULong) -> Unit) =
        object : ProgressListener {
            private var reportedAt = 0L

            override fun progress(path: String, received: ULong, total: ULong?) {
                onBytes(received)
                val at = SystemClock.elapsedRealtime()
                if (at - reportedAt >= PROGRESS_EVERY_MS) {
                    reportedAt = at
                    report(before.copy(done = before.done + received))
                }
            }
        }
}

/**
 * Brings a downloaded region up to date in the background with [RegionFetch]; a refused file or a
 * failed run tries again later, up to [MAX_ATTEMPTS] runs, after which the next refresh starts it
 * again.
 */
class DownloadWorker(context: Context, parameters: WorkerParameters) : CoroutineWorker(context, parameters) {
    override suspend fun doWork(): Result =
        coroutineScope {
            val app = applicationContext as ScenicApplication
            val region = inputData.getString(REGION) ?: return@coroutineScope Result.failure()
            // Cancel and Remove stop the work's coroutine; this stops the file being fetched with it.
            val cancel = DownloadCancel()
            val watcher = launch {
                try {
                    awaitCancellation()
                } finally {
                    cancel.cancel()
                }
            }
            try {
                withContext(Dispatchers.IO) {
                    app.start()
                    // Each job its own folder, so a cancelled job and the next one never write the same file.
                    val folder = File(applicationContext.noBackupFilesDir, "downloads/$id")
                    val fetch = RegionFetch(app, region, folder, cancel, { isStopped }) { progress ->
                        setProgressAsync(
                            workDataOf(
                                DONE to progress.done.toLong(),
                                TOTAL to (progress.total?.toLong() ?: 0L),
                                LANDED to progress.landed,
                            ),
                        )
                    }
                    when (fetch.run(measure = runAttemptCount == 0)) {
                        FetchOutcome.FETCHED, FetchOutcome.STOPPED -> Result.success()
                        FetchOutcome.REFUSED -> again()
                    }
                }
            } catch (error: ScenicException) {
                Log.w(STORE_TAG, "download $region stopped: ${error.message}")
                again()
            } finally {
                watcher.cancel()
            }
        }

    private fun again(): Result = if (runAttemptCount + 1 < MAX_ATTEMPTS) Result.retry() else Result.failure()
}
