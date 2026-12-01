package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.DataFiles
import cc.hafa.scenic.core.ffi.DownloadCancel
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.RegionBounds
import cc.hafa.scenic.core.ffi.RegionInfo
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.Store
import cc.hafa.scenic.core.ffi.dataIndexUrls
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import java.io.File
import java.io.IOException
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertFailsWith
import kotlin.test.assertNull
import kotlin.test.assertTrue

private const val BASE = "https://data.example/"
private const val TILE = "https://api.protomaps.com/tiles/v4/14/4087/6282.mvt?key=k"

/** A server answering from a map of URLs, recording each request; an unknown URL is a 404. */
private class Answering(private val files: Map<String, ByteArray>) : Interceptor {
    val asked = mutableListOf<Request>()
    var down = false

    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        asked += request
        if (down) throw IOException("unreachable")
        val body = files[request.url.toString()]
        return Response.Builder()
            .request(request)
            .protocol(Protocol.HTTP_1_1)
            .code(if (body == null) 404 else 200)
            .message("")
            .body((if (request.method == "HEAD") ByteArray(0) else body ?: ByteArray(0)).toResponseBody())
            .header("Content-Length", (body?.size ?: 0).toString())
            .build()
    }
}

private fun noOverlays(): Overlays {
    val repository = File(System.getProperty("scenic.repository"))
    val none = object : DataFiles {
        override fun read(path: String): ByteArray? = null
    }
    return Overlays(none, emptyList(), repository.resolve("shared/tree-cover-manifest.json").readBytes())
}

private fun transport(server: Answering, offline: () -> Boolean = { false }) =
    OkHttpTransport(OkHttpClient.Builder().addInterceptor(server).build(), offline)

/** The offline store's OkHttp transport, alone and under the store. */
class OkHttpTransportTest {
    @Test
    fun getAnswersTheStatusAndBodyAndAddsTheOriginToProtomapsAlone() {
        val server = Answering(mapOf(TILE to byteArrayOf(7), "${BASE}a" to byteArrayOf(1, 2)))
        val transport = transport(server)
        val tile = transport.get(TILE, 3000u)
        assertEquals(200, tile.status.toInt())
        assertContentEquals(byteArrayOf(7), tile.body)
        assertEquals(404, transport.get("${BASE}b", 3000u).status.toInt())
        assertContentEquals(byteArrayOf(1, 2), transport.get("${BASE}a", 3000u).body)
        assertEquals(BASEMAP_ORIGIN, server.asked[0].header("Origin"))
        assertNull(server.asked[1].header("Origin"))
    }

    @Test
    fun aDroppedConnectionIsAFetchError() {
        val server = Answering(emptyMap()).apply { down = true }
        assertFailsWith<ScenicException.Fetch> { transport(server).get("${BASE}a", 3000u) }
        var offline = true
        val switched = transport(Answering(mapOf("${BASE}a" to byteArrayOf(1)))) { offline }
        assertFailsWith<ScenicException.Fetch> { switched.get("${BASE}a", 3000u) }
        assertNull(switched.size("${BASE}a"))
        offline = false
        assertEquals(200, switched.get("${BASE}a", 3000u).status.toInt())
    }

    @Test
    fun downloadWritesTheFileAndReportsItsLength() {
        val bytes = ByteArray(600_000) { (it % 251).toByte() }
        val server = Answering(mapOf("${BASE}big" to bytes))
        val transport = transport(server)
        val to = Files.createTempFile("scenic-download", ".part").toFile()
        val heard = mutableListOf<Pair<ULong, ULong?>>()
        val listener = object : ProgressListener {
            override fun progress(path: String, received: ULong, total: ULong?) {
                heard += received to total
            }
        }
        assertEquals(200, transport.download("${BASE}big", to.path, listener, DownloadCancel()).toInt())
        assertContentEquals(bytes, to.readBytes())
        assertEquals(600_000UL to 600_000UL, heard.last())
        assertTrue(heard.size > 1)
        assertEquals(404, transport.download("${BASE}none", to.path, null, DownloadCancel()).toInt())
        assertEquals(600_000UL, transport.size("${BASE}big"))
        assertEquals("HEAD", server.asked.last().method)
        assertEquals("identity", server.asked.last().header("Accept-Encoding"))
        assertNull(transport.size("${BASE}none"))
        to.delete()
    }

    @Test
    fun aCancelledDownloadStopsAndLeavesNothing() {
        val bytes = ByteArray(2_000_000) { (it % 251).toByte() }
        val transport = transport(Answering(mapOf("${BASE}big" to bytes)))
        val to = Files.createTempFile("scenic-download", ".part").toFile()
        val cancel = DownloadCancel()
        val listener = object : ProgressListener {
            override fun progress(path: String, received: ULong, total: ULong?) = cancel.cancel()
        }
        assertFailsWith<ScenicException.Cancelled> { transport.download("${BASE}big", to.path, listener, cancel) }
        assertFalse(to.exists())
    }

    @Test
    fun theStoreReadsThroughTheTransportOnceAndServesTheBasemapFromDisk() {
        val root = Files.createTempDirectory("scenic-store").toFile()
        val unitMap = """{"base": "$BASE", "units": {"landmarks/stl.bin": "h1"}}""".toByteArray()
        val server = Answering(
            dataIndexUrls().associateWith { unitMap } + mapOf(
                "${BASE}live/feeds.json" to """{"feeds": {}}""".toByteArray(),
                "${BASE}d/h1/landmarks/stl.bin" to byteArrayOf(1, 2, 3),
                TILE to byteArrayOf(9),
            ),
        )
        var offline = false
        // St. Louis, which the tile at zoom 14 lies over.
        val region = RegionInfo("stl", RegionBounds(38.4, -90.5, 38.9, -89.9), emptyList(), "America/Chicago", false)
        val store = Store.open(File(root, "store").path, transport(server) { offline }, listOf(region))
        assertContentEquals(byteArrayOf(1, 2, 3), store.read("landmarks/stl.bin"))
        assertNull(store.read("art/stl.bin"))
        val hook = LocalTiles(noOverlays(), { null }, 1u, store::basemapTile)
        assertEquals(200, hook.basemapAnswer(TILE.toHttpUrl()).status)
        offline = true
        assertContentEquals(byteArrayOf(1, 2, 3), store.read("landmarks/stl.bin"))
        val again = hook.basemapAnswer(TILE.toHttpUrl())
        assertContentEquals(byteArrayOf(9), again.body)
        assertEquals(1, server.asked.count { it.url.toString() == "${BASE}d/h1/landmarks/stl.bin" })
        assertEquals(1, server.asked.count { it.url.toString() == TILE })
        // Off the region: straight to the network, which is down.
        var loaded: Boolean? = null
        val far = LocalTiles(noOverlays(), { null }, 1u, store::basemapTile, { loaded = it })
        assertEquals(502, far.basemapAnswer("https://api.protomaps.com/tiles/v4/14/0/0.mvt?key=k".toHttpUrl()).status)
        assertEquals(false, loaded)
        store.close()
        root.deleteRecursively()
    }
}
