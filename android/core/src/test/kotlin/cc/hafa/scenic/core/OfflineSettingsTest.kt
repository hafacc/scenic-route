package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.DownloadItem
import cc.hafa.scenic.core.ffi.HttpReply
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.RegionDownload
import cc.hafa.scenic.core.ffi.StoreInterface
import cc.hafa.scenic.core.ffi.StoreStatus
import cc.hafa.scenic.core.ffi.StoreUsage
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

/** A store holding a coverage id and a usage text, recording what the settings ask of it. */
private class FakeStore : StoreInterface {
    val calls = mutableListOf<String>()
    var cap = "both"
    var text: String? = "340 MB"

    override fun coverage(): String = cap

    override fun setCoverage(id: String) {
        calls += "setCoverage $id"
        cap = id
        if (id == "recent") text = "250 MB"
    }

    override fun usageText(): String? = text

    override fun clearViewed() {
        calls += "clearViewed"
        text = null
    }

    override fun adopt(region: String, item: DownloadItem, file: String) = error("unused")
    override fun adoptPending(): StoreStatus = error("unused")
    override fun basemapTile(url: String): HttpReply = error("unused")
    override fun cancelDownloads(region: String) = error("unused")
    override fun downloadList(region: String, nowMs: Long): List<DownloadItem> = error("unused")
    override fun downloadSize(region: String, nowMs: Long): ULong? = error("unused")
    override fun downloads(): List<RegionDownload> = error("unused")
    override fun file(path: String, progress: ProgressListener?): String? = error("unused")
    override fun has(path: String): Boolean = error("unused")
    override fun pinRegion(region: String, wifiOnly: Boolean) = error("unused")
    override fun read(path: String): ByteArray? = error("unused")
    override fun refresh(nowMs: Long): StoreStatus = error("unused")
    override fun unpinRegion(region: String) = error("unused")
    override fun usage(): StoreUsage = error("unused")
}

private const val MB = 1_048_576UL

/** The "Offline maps" settings: the choices, the usage line and the download rows. */
class OfflineSettingsTest {
    @Test
    fun aCapChangeSavesItThroughTheStoreAndRereadsTheUsage() {
        val store = FakeStore()
        val settings = OfflineSettings(store)
        assertEquals(null, settings.coverage)
        settings.reread()
        assertEquals("both", settings.coverage)
        assertEquals("340 MB kept", settings.usage)
        settings.choose("recent")
        assertEquals(listOf("setCoverage recent"), store.calls)
        assertEquals("recent", settings.coverage)
        assertEquals("250 MB kept", settings.usage)
        settings.clear()
        assertEquals("Nothing kept yet", settings.usage)
        assertEquals("clearViewed", store.calls.last())
    }

    @Test
    fun theChoicesAreTheWebsFourWithTheirStoreIds() {
        assertEquals(listOf("recent", "city", "both", "unlimited"), COVERAGE_CHOICES.map { it.id })
        assertEquals("Everything I look at", COVERAGE_CHOICES.last().label)
        assertEquals("about 1 GB", COVERAGE_CHOICES[2].detail)
    }

    @Test
    fun regionRowsFollowTheRecordAndTheJob() {
        assertEquals("Download", regionRow(null, DownloadJob.Idle, null).detail)
        val offer = regionRow(null, DownloadJob.Idle, 15UL * MB + 1UL)
        assertEquals("Download · about 15 MB", offer.detail)
        assertTrue(offer.canDownload)
        val running = regionRow(null, DownloadJob.Running(false, 5UL * MB, 20UL * MB), 20UL * MB)
        assertEquals("5 of 20 MB", running.detail)
        assertEquals(0.25f, running.progress)
        assertTrue(running.canCancel)
        val done = regionRow(RegionDownload("stl", true, 14UL * MB, false), DownloadJob.Idle, null)
        assertEquals("Downloaded · 14 MB", done.detail)
        assertTrue(done.canRemove)
        assertNull(done.progress)
        val stale = RegionDownload("stl", false, 14UL * MB, true)
        val stopped = regionRow(stale, DownloadJob.Idle, null)
        assertEquals("Partly downloaded · 14 MB · tap to finish", stopped.detail)
        assertTrue(stopped.canDownload)
        assertTrue(stopped.canRemove)
        val waiting = DownloadJob.Waiting(update = true, wifiOnly = true)
        assertEquals("Update waiting for Wi-Fi", regionRow(stale, waiting, null).detail)
        assertEquals("Updating…", regionRow(stale, DownloadJob.Running(true, 0UL, null), null).detail)
        val onWifi = DownloadJob.Waiting(update = true, wifiOnly = true, networkReady = true)
        assertEquals("Updating…", regionRow(stale, onWifi, null).detail)
        assertEquals("Download about 22 MB over cellular?", cellularQuestion(22UL * MB))
    }

    @Test
    fun waitingRowSaysWhatTheJobWaitsFor() {
        val offline = DownloadJob.Waiting(update = false, wifiOnly = false)
        assertEquals("Waiting for a connection", regionRow(null, offline, null).detail)
        assertEquals("Waiting for Wi-Fi", regionRow(null, offline.copy(wifiOnly = true), null).detail)
        val retrying = regionRow(null, offline.copy(networkReady = true), null)
        assertEquals("Resuming…", retrying.detail)
        assertTrue(retrying.canCancel)
    }

    @Test
    fun usageLineSaysNothingKeptForNoText() {
        assertEquals("Nothing kept yet", usageLine(null))
        assertEquals("1.2 GB kept", usageLine("1.2 GB"))
    }
}
