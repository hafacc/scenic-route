package cc.hafa.scenic

import android.util.Log
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.ScenicException
import kotlin.concurrent.thread

private const val RUNS = 15
private const val NANOS_PER_MILLI = 1e6
private const val TAG = "overlay-bench"

/** A tile of a style source to time. */
private data class BenchTile(val source: String, val zoom: UInt, val tileX: UInt, val tileY: UInt)

private fun tiles(source: String, vararg zxy: Triple<Int, Int, Int>): List<BenchTile> =
    zxy.map { (zoom, tileX, tileY) -> BenchTile(source, zoom.toUInt(), tileX.toUInt(), tileY.toUInt()) }

// The golden tiles (shared/fixtures/*/tiles.json and vectors/tiles.json), plus the genus wash at
// z13 to z16 over Prospect Park.
private val BENCH = listOf(
    tiles("commercial", Triple(14, 4822, 6165), Triple(16, 19291, 24661)),
    tiles(
        "genus",
        Triple(12, 1203, 1542), Triple(15, 8170, 12557), Triple(17, 21073, 50673),
        Triple(13, 2412, 3081), Triple(14, 4825, 6162), Triple(15, 9651, 12325), Triple(16, 19302, 24651),
    ),
    tiles("pollen", Triple(11, 510, 785), Triple(13, 2043, 3141), Triple(12, 1206, 1539), Triple(16, 19302, 24622)),
    tiles("tree-cover-pyramid", Triple(11, 603, 769), Triple(15, 9651, 12311), Triple(13, 1309, 3166)),
    tiles("tree-dots", Triple(13, 2412, 3078), Triple(13, 1310, 3166), Triple(13, 2042, 3141)),
    tiles(
        "tree-cover",
        Triple(12, 1206, 1539), Triple(12, 1207, 1540), Triple(12, 655, 1583), Triple(12, 1021, 1570),
    ),
).flatten()

/** Times every local raster and vector source's tiles for the `bench` launch option. */
object OverlayBench {
    /**
     * Runs on its own thread and logs, under the tag `overlay-bench`, each tile's first (cold) time
     * and the median of 15 more, at pixel ratios 2 and 1; vector sources have no ratio, so once.
     */
    fun run(overlays: Overlays, ratio: UInt) {
        thread(name = TAG) {
            Log.i(TAG, "source z/x/y ratio: median ms, first ms, bytes (screen ratio $ratio)")
            for (tile in BENCH) {
                val raster = tile.source in RASTER
                for (tileRatio in if (raster) listOf(2u, 1u) else listOf(1u)) {
                    time(overlays, tile, tileRatio)
                }
            }
            Log.i(TAG, "done")
        }
    }

    private val RASTER = setOf("commercial", "genus", "pollen", "tree-cover-pyramid")

    private fun time(overlays: Overlays, tile: BenchTile, ratio: UInt) {
        val source = tile.source
        val (zoom, tileX, tileY) = Triple(tile.zoom, tile.tileX, tile.tileY)
        try {
            val cold = System.nanoTime()
            val bytes = overlays.tile(source, zoom, tileX, tileY, false, ratio)
            val first = System.nanoTime() - cold
            val times = List(RUNS) {
                val started = System.nanoTime()
                overlays.tile(source, zoom, tileX, tileY, false, ratio)
                System.nanoTime() - started
            }.sorted()
            Log.i(
                TAG,
                "$source $zoom/$tileX/$tileY $ratio: ${"%.2f".format(times[RUNS / 2] / NANOS_PER_MILLI)}, " +
                    "${"%.2f".format(first / NANOS_PER_MILLI)}, ${bytes?.size ?: 0}",
            )
        } catch (error: ScenicException) {
            Log.e(TAG, "$source $zoom/$tileX/$tileY $ratio: ${error.message}")
        }
    }
}
