package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.HttpReply
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.ScenicException
import okhttp3.HttpUrl
import okhttp3.Interceptor
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody

/** The host the style's local URLs name: overlays drawn by the core and the bundled glyphs. */
const val LOCAL_HOST = "local.scenic.invalid"

/** The site's origin, which the published Protomaps key allows; Protomaps rejects no origin. */
const val BASEMAP_ORIGIN = "https://scenic.hafa.cc"

private const val OK = 200
private const val NO_CONTENT = 204
private const val NOT_FOUND = 404
private const val BAD_GATEWAY = 502
private const val TILE_PARTS = 5
private const val FONT_PARTS = 3
private const val GEOJSON_PARTS = 3
private const val JSON_SUFFIX = ".json"
private const val PROTOBUF = "application/x-protobuf"

/**
 * What a local URL answers: a status and, for a 200, the body and its content type.
 * @property status The HTTP status.
 * @property body The body, for a 200.
 * @property type The body's content type.
 */
data class LocalAnswer(val status: Int, val body: ByteArray?, val type: String? = null)

private val PNG_SIGNATURE = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)

/**
 * Answers the map's requests to [LOCAL_HOST] and [PROTOMAPS_HOST] inside MapLibre's OkHttp client.
 *
 * The style in `shared/basemap/` names `https://local.scenic.invalid/<theme>/<source>/{z}/{x}/{y}`
 * for tiled overlays, `…/geojson/<region>/<source>.json` for GeoJSON ones and
 * `…/fonts/{fontstack}/{range}.pbf` for glyphs; a query string (`?v=N`, to refetch) is ignored.
 * [fonts] reads one bundled glyph file by its path under `fonts/`; [ratio] is the screen's pixel
 * ratio, held to 1 or 2; [timed] hears how long each answer took, or why it failed.
 * Protomaps requests go to [basemap] (the offline store's `basemapTile`), and [basemapLoaded] hears
 * whether each answered.
 */
class LocalTiles(
    private val overlays: Overlays,
    private val fonts: (String) -> ByteArray?,
    private val ratio: UInt,
    private val basemap: (String) -> HttpReply = { HttpReply(NOT_FOUND.toUShort(), ByteArray(0)) },
    private val basemapLoaded: (Boolean) -> Unit = {},
    private val timed: (String, Long) -> Unit = { _, _ -> },
) : Interceptor {
    /** What [url] answers. */
    fun answer(url: HttpUrl): LocalAnswer {
        val parts = url.pathSegments
        return when {
            parts.size == FONT_PARTS && parts[0] == "fonts" -> {
                // A range we don't ship answers an empty glyph set, so labels draw with what there is.
                val glyphs = parts[1].split(",").firstNotNullOfOrNull { fonts("${it.trim()}/${parts[2]}") }
                LocalAnswer(OK, glyphs ?: ByteArray(0), PROTOBUF)
            }
            parts.size == GEOJSON_PARTS && parts[0] == "geojson" && parts[2].endsWith(JSON_SUFFIX) ->
                features(parts[1], parts[2].removeSuffix(JSON_SUFFIX))
            parts.size == TILE_PARTS -> tile(parts)
            else -> LocalAnswer(NOT_FOUND, null)
        }
    }

    /** What the basemap tile at [url] answers, from the store or the network. */
    fun basemapAnswer(url: HttpUrl): LocalAnswer {
        val answer = try {
            val reply = basemap(url.toString())
            val status = reply.status.toInt()
            LocalAnswer(status, reply.body.takeIf { status == OK }, PROTOBUF)
        } catch (error: ScenicException) {
            timed("basemap ${url.encodedPath} failed: ${error.message}", 0)
            LocalAnswer(BAD_GATEWAY, null)
        }
        // A 404 or 204 is ground Protomaps has no tile for, not a failure to reach it; any other
        // refusal (a rejected key, a rate limit) is one, as on the web.
        basemapLoaded(answer.status == OK || answer.status == NO_CONTENT || answer.status == NOT_FOUND)
        return answer
    }

    private fun tile(parts: List<String>): LocalAnswer {
        val source = parts[1]
        val zoom = parts[2].toUIntOrNull()
        val tileX = parts[3].toUIntOrNull()
        val tileY = parts[4].toUIntOrNull()
        if (zoom == null || tileX == null || tileY == null) return LocalAnswer(NOT_FOUND, null)
        if (!overlays.knows(source)) timed("no overlay draws the source $source", 0)
        val started = System.nanoTime()
        return try {
            val bytes = overlays.tile(source, zoom, tileX, tileY, parts[0] == "dark", ratio)
            timed("$source $zoom/$tileX/$tileY", System.nanoTime() - started)
            when {
                bytes == null -> LocalAnswer(NO_CONTENT, null)
                bytes.size >= PNG_SIGNATURE.size && bytes.copyOf(PNG_SIGNATURE.size).contentEquals(PNG_SIGNATURE) ->
                    LocalAnswer(OK, bytes, "image/png")
                else -> LocalAnswer(OK, bytes, PROTOBUF)
            }
        } catch (error: ScenicException) {
            timed("$source $zoom/$tileX/$tileY failed: ${error.message}", System.nanoTime() - started)
            LocalAnswer(BAD_GATEWAY, null)
        }
    }

    private fun features(region: String, source: String): LocalAnswer {
        if (!overlays.knows(source)) timed("no overlay draws the source $source", 0)
        val started = System.nanoTime()
        return try {
            val bytes = overlays.features(source, region)
            timed("$source in $region", System.nanoTime() - started)
            if (bytes == null) LocalAnswer(NO_CONTENT, null) else LocalAnswer(OK, bytes, "application/geo+json")
        } catch (error: ScenicException) {
            timed("$source in $region failed: ${error.message}", System.nanoTime() - started)
            LocalAnswer(BAD_GATEWAY, null)
        }
    }

    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        val answer = when (request.url.host) {
            LOCAL_HOST -> answer(request.url)
            PROTOMAPS_HOST -> basemapAnswer(request.url)
            else -> return chain.proceed(request)
        }
        val (status, body, type) = answer
        return Response.Builder()
            .request(request)
            .protocol(Protocol.HTTP_1_1)
            .code(status)
            .message(if (status == OK) "OK" else "")
            .header("Cache-Control", "no-store")
            .body((body ?: ByteArray(0)).toResponseBody(type?.toMediaType()))
            .build()
    }
}
