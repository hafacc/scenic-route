package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.DataFiles
import cc.hafa.scenic.core.ffi.Overlays
import okhttp3.HttpUrl.Companion.toHttpUrl
import org.junit.jupiter.api.Assumptions.assumeTrue
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val repository = File(System.getProperty("scenic.repository"))
private val regions = Regions.parse(repository.resolve("shared/fixtures/cities.json").readText())

/** A deploy with no data files. */
private object NoFiles : DataFiles {
    override fun read(path: String): ByteArray? = null
}

private fun localTiles(): LocalTiles =
    LocalTiles(
        Overlays(
            NoFiles,
            regions.cities.map { it.info() },
            repository.resolve("shared/tree-cover-manifest.json").readBytes(),
        ),
        { path -> repository.resolve("shared/basemap/fonts/$path").takeIf { it.isFile }?.readBytes() },
        2u,
    )

/** The local tile hook over the core, and the shared region list. */
class LocalTilesTest {
    @Test
    fun regionsReadTheSharedList() {
        assertEquals(listOf("nyc", "sf", "stl", "phl"), regions.cities.map { it.id })
        assertEquals(13.0, regions.cityZoom)
    }

    @Test
    fun regionInfoCarriesTheSharedFields() {
        val nyc = regions.region("nyc")!!.info()
        assertEquals("America/New_York", nyc.timeZone)
        assertEquals(false, nyc.evergreen)
        assertEquals(true, regions.region("sf")!!.info().evergreen)
        assertEquals("America/Chicago", regions.region("stl")!!.timeZone)
    }

    @Test
    fun overlaysAreBoundedByTheRegionsOfferingThem() {
        val tiles = localTiles()
        // The Bay Area has no commercial layer; an unknown source is empty too.
        for (path in listOf("light/commercial/14/2617/6333", "light/nonesuch/15/9651/12311")) {
            assertEquals(204, tiles.answer("https://$LOCAL_HOST/$path".toHttpUrl()).status)
        }
    }

    @Test
    fun geoJsonIsEmptyWhereTheDataHasNone() {
        val tiles = localTiles()
        assertEquals(204, tiles.answer("https://$LOCAL_HOST/geojson/nyc/sheds.json".toHttpUrl()).status)
        // Answered by the core whatever the version; a region without the overlay is empty too.
        assertEquals(204, tiles.answer("https://$LOCAL_HOST/geojson/nyc/landmarks.json?v=4".toHttpUrl()).status)
        assertEquals(204, tiles.answer("https://$LOCAL_HOST/geojson/stl/ferries.json".toHttpUrl()).status)
        // Not a path the hook serves.
        assertEquals(404, tiles.answer("https://$LOCAL_HOST/geojson/nyc/sheds".toHttpUrl()).status)
        assertEquals(404, tiles.answer("https://$LOCAL_HOST/light/canopy/z/1/2".toHttpUrl()).status)
    }

    // The deploy's own data where this checkout has it (SCENIC_PUBLIC_DIR or web/public).
    @Test
    fun geoJsonComesFromTheCore() {
        val public = System.getenv("SCENIC_PUBLIC_DIR")?.let(::File) ?: repository.resolve("web/public")
        assumeTrue(public.resolve("landmarks/sf.bin").isFile)
        val tiles = LocalTiles(
            Overlays(
                object : DataFiles {
                    override fun read(path: String): ByteArray? =
                        public.resolve(path).takeIf { it.isFile }?.readBytes()
                },
                regions.cities.map { it.info() },
                repository.resolve("shared/tree-cover-manifest.json").readBytes(),
            ),
            { null },
            2u,
        )
        val answer = tiles.answer("https://$LOCAL_HOST/geojson/sf/landmarks.json?v=2".toHttpUrl())
        assertEquals(200, answer.status)
        assertEquals("application/geo+json", answer.type)
        assertTrue(answer.body!!.decodeToString().startsWith("{"))
    }

    @Test
    fun glyphsComeFromTheBundleOrEmpty() {
        val tiles = localTiles()
        val shipped = tiles.answer("https://$LOCAL_HOST/fonts/Noto%20Sans%20Regular/0-255.pbf".toHttpUrl())
        assertEquals(200, shipped.status)
        assertTrue(shipped.body!!.size > 1000)
        val missing = tiles.answer("https://$LOCAL_HOST/fonts/Noto%20Sans%20Regular/19968-20223.pbf".toHttpUrl())
        assertEquals(200, missing.status)
        assertEquals(0, missing.body!!.size)
    }
}
