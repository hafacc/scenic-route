package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.CancelListener
import cc.hafa.scenic.core.ffi.DownloadCancel
import cc.hafa.scenic.core.ffi.HttpReply
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.Transport
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.ResponseBody
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.util.concurrent.TimeUnit

/** The host Protomaps serves the basemap from; its requests carry the site's origin. */
const val PROTOMAPS_HOST = "api.protomaps.com"

private const val OK = 200
private const val BUFFER_BYTES = 64 * 1024
// A progress report at most every this many bytes, so a 40 MB graph doesn't call back per buffer.
private const val PROGRESS_EVERY_BYTES = 256L * 1024

/**
 * The offline store's way to the network, over OkHttp.
 *
 * Adds `Origin: https://scenic.hafa.cc` to Protomaps requests and to nothing else. While [offline]
 * answers true, every request fails as a dropped connection would, for the debug `offline` launch.
 */
class OkHttpTransport(
    private val client: OkHttpClient,
    private val offline: () -> Boolean = { false },
) : Transport {
    private fun request(url: String, method: String = "GET"): Request {
        val builder = Request.Builder().url(url).method(method, null)
        if (builder.build().url.host == PROTOMAPS_HOST) builder.header("Origin", BASEMAP_ORIGIN)
        return builder.build()
    }

    private fun fetchError(url: String, cause: IOException): ScenicException =
        ScenicException.Fetch(url, cause.message ?: cause.javaClass.simpleName).apply { initCause(cause) }

    private fun checkOnline(url: String) {
        if (offline()) throw ScenicException.Fetch(url, "offline")
    }

    override fun get(url: String, timeoutMs: UInt): HttpReply {
        checkOnline(url)
        val timed = client.newBuilder().callTimeout(timeoutMs.toLong(), TimeUnit.MILLISECONDS).build()
        return try {
            timed.newCall(request(url)).execute().use { response ->
                val body = if (response.code == OK) response.body?.bytes() ?: ByteArray(0) else ByteArray(0)
                HttpReply(response.code.toUShort(), body)
            }
        } catch (error: IOException) {
            throw fetchError(url, error)
        }
    }

    // A cancel stops the call at once; whatever it wrote is deleted and the download fails as Cancelled.
    override fun download(url: String, to: String, progress: ProgressListener?, cancel: DownloadCancel): UShort {
        checkOnline(url)
        val file = File(to)
        val call = client.newCall(request(url))
        cancel.onCancel(
            object : CancelListener {
                override fun cancel() = call.cancel()
            },
        )
        val status = try {
            call.execute().use { response ->
                val body = response.body
                if (response.code == OK && body != null) receive(url, body, file, progress)
                response.code.toUShort()
            }
        } catch (error: IOException) {
            file.delete()
            if (cancel.isCancelled()) throw ScenicException.Cancelled()
            throw fetchError(url, error)
        }
        if (cancel.isCancelled()) {
            file.delete()
            throw ScenicException.Cancelled()
        }
        return status
    }

    private fun receive(url: String, body: ResponseBody, file: File, progress: ProgressListener?) {
        val total = body.contentLength().takeIf { it >= 0 }?.toULong()
        val received = body.byteStream().use { input -> copy(input, file) { progress?.progress(url, it, total) } }
        progress?.progress(url, received, total ?: received)
    }

    // Copies `input` into `file`, telling `heard` the bytes so far every PROGRESS_EVERY_BYTES.
    private fun copy(input: InputStream, file: File, heard: (ULong) -> Unit): ULong {
        file.parentFile?.mkdirs()
        var received = 0L
        var reported = 0L
        file.outputStream().use { output ->
            val buffer = ByteArray(BUFFER_BYTES)
            var count = input.read(buffer)
            while (count >= 0) {
                output.write(buffer, 0, count)
                received += count
                if (received - reported >= PROGRESS_EVERY_BYTES) {
                    reported = received
                    heard(received.toULong())
                }
                count = input.read(buffer)
            }
        }
        return received.toULong()
    }

    override fun size(url: String): ULong? =
        if (offline()) {
            null
        } else {
            try {
                // The server names no length for a body it would compress, so ask for it as stored.
                val head = request(url, "HEAD").newBuilder().header("Accept-Encoding", "identity").build()
                client.newCall(head).execute().use { response ->
                    response.header("Content-Length")?.toULongOrNull()?.takeIf { response.code == OK }
                }
            } catch (_: IOException) {
                null
            }
        }
}
