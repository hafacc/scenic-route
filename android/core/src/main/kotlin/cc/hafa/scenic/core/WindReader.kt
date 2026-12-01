package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.WindPoint
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.IOException
import java.util.Locale

private const val OK = 200
private const val NOT_FOUND = 404
private const val HOUR_MS = 60L * 60 * 1000
private const val API = "https://api.weather.gov"

/** A plain GET: the status and the body. */
fun interface WindTransport {
    /** Fetches `url`; throws [IOException] when nothing answers. */
    fun get(url: String): Pair<Int, ByteArray>
}

/** GETs through OkHttp with its default headers alone. */
class OkHttpWindTransport(private val client: OkHttpClient) : WindTransport {
    override fun get(url: String): Pair<Int, ByteArray> =
        client.newCall(Request.Builder().url(url).build()).execute().use { response ->
            response.code to (response.body?.bytes() ?: ByteArray(0))
        }
}

/**
 * Reads the National Weather Service's hourly wind for the core's forecast points, as
 * `web/src/pollen/wind.ts` does and `wind_points`' doc comment asks.
 *
 * Each point's grid URL is looked up once at `/points/<lat>,<lng>` and kept in [gridUrls] (a
 * folder) for good; a grid that answers 404 is looked up again once. A region's points are read
 * together, each at most once an hour; a failed read keeps what was held and is tried again on the
 * next ask. Each grid read goes to [deliver], which throws to count the read as failed.
 */
class WindReader(
    private val transport: WindTransport,
    private val gridUrls: File,
    private val deliver: (pointId: String, grid: ByteArray) -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val readAt = mutableMapOf<String, Long>()
    private val reading = mutableSetOf<String>()

    /** Reads every point of `points` not read within the hour, on this thread; true if any landed. */
    fun request(points: List<WindPoint>): Boolean {
        val asked = now()
        val due = synchronized(this) {
            points.filter { point ->
                val last = readAt[point.id]
                val fresh = last != null && asked - last < HOUR_MS
                !fresh && point.id !in reading
            }.also { reading.addAll(it.map(WindPoint::id)) }
        }
        var landed = false
        // Released even when an unexpected error escapes, or the points could never be read again.
        try {
            for (point in due) {
                val read = try {
                    deliver(point.id, forecast(point))
                    true
                } catch (error: IOException) {
                    System.err.println("wind forecast unavailable for ${point.id}: ${error.message}")
                    false
                } catch (error: ScenicException) {
                    System.err.println("wind forecast unreadable for ${point.id}: ${error.message}")
                    false
                }
                synchronized(this) {
                    reading.remove(point.id)
                    if (read) readAt[point.id] = asked
                }
                landed = landed || read
            }
        } finally {
            synchronized(this) { reading.removeAll(due.map(WindPoint::id).toSet()) }
        }
        return landed
    }

    private fun stored(point: WindPoint): File = File(gridUrls, "${point.id}.url")

    private fun gridUrl(point: WindPoint): String {
        val file = stored(point)
        // A file cut short (the app killed mid-write) is looked up again rather than fetched as a URL.
        val kept = file.takeIf(File::isFile)?.readText()?.takeIf { it.startsWith("https://") }
        if (kept != null) return kept
        val lookup = String.format(Locale.ROOT, "%s/points/%.4f,%.4f", API, point.lat, point.lng)
        val (status, body) = transport.get(lookup)
        if (status != OK) throw IOException("weather.gov points: $status")
        val url = runCatching {
            Json.parseToJsonElement(body.decodeToString()).jsonObject["properties"]
                ?.jsonObject?.get("forecastGridData")?.jsonPrimitive?.content
        }.getOrNull()?.takeIf { it.startsWith("https://") } ?: throw IOException("weather.gov points: no grid forecast")
        gridUrls.mkdirs()
        val partial = File(gridUrls, "${point.id}.url.part")
        partial.writeText(url)
        partial.renameTo(file)
        return url
    }

    private fun forecast(point: WindPoint): ByteArray {
        var (status, body) = transport.get(gridUrl(point))
        if (status == NOT_FOUND) {
            stored(point).delete()
            val retried = transport.get(gridUrl(point))
            status = retried.first
            body = retried.second
        }
        if (status != OK) throw IOException("weather.gov grid: $status")
        return body
    }
}
