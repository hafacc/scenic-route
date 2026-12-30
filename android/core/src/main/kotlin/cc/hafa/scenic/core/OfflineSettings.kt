package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.RegionDownload
import cc.hafa.scenic.core.ffi.StoreInterface
import kotlin.math.roundToLong

private const val MIB = 1024.0 * 1024.0

/**
 * One "Offline maps" choice: the store's coverage id, its label and its detail.
 * @property id The store's coverage id.
 * @property label Its label.
 * @property detail Its detail.
 */
data class CoverageChoice(val id: String, val label: String, val detail: String)

/** The four choices, as the web's `S/settings/offline.ts` words them. */
val COVERAGE_CHOICES = listOf(
    CoverageChoice("recent", "Recent areas only", "about 250 MB"),
    CoverageChoice("city", "One city", "about 500 MB"),
    CoverageChoice("both", "Two cities", "about 1 GB"),
    CoverageChoice("unlimited", "Everything I look at", "as much as your device allows"),
)

/** Whole megabytes (MiB) for a download's labels. */
fun megabytes(bytes: ULong): Long = (bytes.toDouble() / MIB).roundToLong()

/** The usage line under the choices for the store's `usageText`. */
fun usageLine(usageText: String?): String = usageText?.let { "$it kept" } ?: "Nothing kept yet"

/** What the download job is doing for a region. */
sealed interface DownloadJob {
    /** No job is queued or running. */
    data object Idle : DownloadJob

    /**
     * Queued: until the network it may use ([wifiOnly]: Wi-Fi) is there, or, when [networkReady]
     * says it is, until the system runs it again (a retry's delay, or a restart after the app was stopped).
     * @property update Whether the region was downloaded before.
     */
    data class Waiting(val update: Boolean, val wifiOnly: Boolean, val networkReady: Boolean = false) : DownloadJob

    /**
     * Fetching: [done] of [total] bytes ([total] null until the sizes are known).
     * @property update Whether the region was downloaded before.
     */
    data class Running(val update: Boolean, val done: ULong, val total: ULong?) : DownloadJob
}

/** One "Downloaded regions" row: its detail line, its bar (null for none) and what can be done. */
data class RegionRow(
    /** The line under the region's name. */
    val detail: String,
    /** A determinate bar's fraction, while downloading. */
    val progress: Float? = null,
    /** Tapping starts a download. */
    val canDownload: Boolean = false,
    /** A "Cancel" action stops the job. */
    val canCancel: Boolean = false,
    /** A "Remove download" action unpins the region. */
    val canRemove: Boolean = false,
)

/**
 * A region's row from its download record (null when it was never downloaded), the job's state
 * and the summed size of its download (null until the size pass answers).
 */
fun regionRow(record: RegionDownload?, job: DownloadJob, size: ULong?): RegionRow =
    when (job) {
        is DownloadJob.Running -> runningRow(job)
        is DownloadJob.Waiting -> waitingRow(job)
        DownloadJob.Idle -> when {
            record == null ->
                RegionRow(size?.let { "Download · about ${megabytes(it)} MB" } ?: "Download", canDownload = true)
            record.complete -> RegionRow("Downloaded · ${megabytes(record.bytes)} MB", canRemove = true)
            // No job holds it: an update was stopped or gave up, so tapping finishes it.
            else -> RegionRow(
                "Partly downloaded · ${megabytes(record.bytes)} MB · tap to finish",
                canDownload = true,
                canRemove = true,
            )
        }
    }

private fun runningRow(job: DownloadJob.Running): RegionRow {
    val total = job.total
    return when {
        job.update -> RegionRow("Updating…", canRemove = true)
        total == null || total == 0UL -> RegionRow("Downloading…", progress = 0f, canCancel = true)
        else -> RegionRow(
            "${megabytes(job.done)} of ${megabytes(total)} MB",
            progress = (job.done.toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f),
            canCancel = true,
        )
    }
}

private fun waitingRow(job: DownloadJob.Waiting): RegionRow =
    when {
        !job.update -> {
            val detail = when {
                job.networkReady -> "Resuming…"
                job.wifiOnly -> "Waiting for Wi-Fi"
                else -> "Waiting for a connection"
            }
            RegionRow(detail, progress = 0f, canCancel = true)
        }
        job.wifiOnly && !job.networkReady -> RegionRow("Update waiting for Wi-Fi", canRemove = true)
        else -> RegionRow("Updating…", canRemove = true)
    }

/** The question asked before a download over a metered network. */
fun cellularQuestion(size: ULong?): String =
    size?.let { "Download about ${megabytes(it)} MB over cellular?" } ?: "Download over cellular?"

/**
 * The "Offline maps" section's state over the store: the coverage chosen and the usage line, read
 * by [reread] and again after each change.
 */
class OfflineSettings(private val store: StoreInterface) {
    /** The coverage id in force; null until [reread]. */
    var coverage: String? = null
        private set

    /** "{size} kept" or "Nothing kept yet"; empty until [reread]. */
    var usage: String = ""
        private set

    /** Saves a coverage choice, which evicts down to its cap at once. */
    fun choose(id: String) {
        store.setCoverage(id)
        reread()
    }

    /** "Clear stored maps": the viewed files, never the routing data or downloaded regions. */
    fun clear() {
        store.clearViewed()
        reread()
    }

    /** Reads the coverage and the usage line, which scans the store: call it off the main thread. */
    fun reread() {
        coverage = store.coverage()
        usage = usageLine(store.usageText())
    }
}
