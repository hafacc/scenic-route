package cc.hafa.scenic

import android.util.Log
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.ffi.PlaceRow
import cc.hafa.scenic.core.ffi.PlaceSearch
import cc.hafa.scenic.core.ffi.ProgressListener
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.SharedDestination
import cc.hafa.scenic.core.ffi.Store
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import cc.hafa.scenic.core.ffi.LatLng as FfiLatLng

/** Where a region's place index is: loading (with the fraction of its file fetched), ready, or failed. */
sealed interface PlaceIndex {
    /** Fetching or decoding; [fraction] of the file being fetched, null when unknown. */
    data class Loading(val fraction: Float?) : PlaceIndex

    /**
     * Ready to search.
     * @property search The region's place search.
     */
    data class Ready(val search: PlaceSearch) : PlaceIndex

    /** Could not be fetched or decoded; the next [PlaceSearches.load] tries again. */
    data object Failed : PlaceIndex
}

/**
 * The active region's place index, opened over the store off the main thread. Only one region's
 * is kept, as NYC's decodes into tens of megabytes; a switch closes the last one.
 */
class PlaceSearches(private val store: () -> Store) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val current = MutableStateFlow<Pair<String, PlaceIndex>?>(null)

    /** The region and its index state, null before the first load. */
    val state: StateFlow<Pair<String, PlaceIndex>?> = current

    /** Starts loading [region]'s index unless it is loading or ready. */
    @Synchronized
    fun load(region: String) {
        val (loaded, index) = current.value ?: (null to null)
        if (loaded == region && index !is PlaceIndex.Failed) return
        (index as? PlaceIndex.Ready)?.search?.close()
        current.value = region to PlaceIndex.Loading(null)
        scope.launch { open(region) }
    }

    /** [region]'s search, loading it if needed; null when it failed. */
    suspend fun await(region: String): PlaceSearch? {
        load(region)
        val settled = current.first { it == null || it.first != region || it.second !is PlaceIndex.Loading }
        return (settled?.takeIf { it.first == region }?.second as? PlaceIndex.Ready)?.search
    }

    /** The name of a dropped point in [region], or null when nothing is near or the index failed. */
    suspend fun reverseLabel(region: String, at: GeoPoint): String? {
        val search = await(region) ?: return null
        return withContext(Dispatchers.IO) { unlessClosed { search.reverseLabel(FfiLatLng(at.lat, at.lng)) } }
    }

    /** The rows for [text] in [region], ranked from [center]; null when the index failed. */
    suspend fun rows(region: String, text: String, center: GeoPoint): List<PlaceRow>? {
        val search = await(region) ?: return null
        return withContext(Dispatchers.IO) { unlessClosed { search.rows(text, FfiLatLng(center.lat, center.lng)) } }
    }

    /** What text shared from another app resolves to in [region], ranked from [center]; null when the index failed. */
    suspend fun resolveShared(region: String, text: String, title: String?, center: GeoPoint): SharedDestination? {
        val search = await(region) ?: return null
        return withContext(Dispatchers.IO) {
            unlessClosed { search.resolveShared(text, title, FfiLatLng(center.lat, center.lng)) }
        }
    }

    // Null when a region switch closed the search before the call reached it.
    private fun <T> unlessClosed(call: () -> T): T? =
        try {
            call()
        } catch (closed: IllegalStateException) {
            Log.d("ScenicSearch", "search closed: ${closed.message}")
            null
        }

    private fun open(region: String) {
        val listener = object : ProgressListener {
            override fun progress(path: String, received: ULong, total: ULong?) {
                val fraction = total?.takeIf { it > 0u }?.let { (received.toDouble() / it.toDouble()).toFloat() }
                publish(region, PlaceIndex.Loading(fraction))
            }
        }
        val next = try {
            PlaceIndex.Ready(PlaceSearch.open(store(), region, listener))
        } catch (error: ScenicException) {
            Log.w("ScenicSearch", "places for $region: ${error.message}")
            PlaceIndex.Failed
        }
        if (!publish(region, next)) (next as? PlaceIndex.Ready)?.search?.close()
    }

    // Lands only while the region is still the one asked for; false when it was left meanwhile.
    @Synchronized
    private fun publish(region: String, index: PlaceIndex): Boolean {
        val stillWanted = current.value?.first == region
        if (stillWanted) current.value = region to index
        return stillWanted
    }
}
