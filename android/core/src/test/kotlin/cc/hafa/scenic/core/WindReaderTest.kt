package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.WindPoint
import cc.hafa.scenic.core.ffi.windPoints
import java.io.IOException
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

private const val HOUR = 3_600_000L

/** A weather service answering from a table, recording each URL asked. */
private class FakeWeather : WindTransport {
    val asked = mutableListOf<String>()
    var down = false
    val moved = mutableSetOf<String>()

    override fun get(url: String): Pair<Int, ByteArray> {
        asked += url
        if (down) throw IOException("offline")
        return when {
            "/points/" in url -> {
                val place = url.substringAfter("/points/")
                200 to """{"properties": {"forecastGridData": "https://grid.example/$place"}}""".toByteArray()
            }
            url in moved -> {
                moved.remove(url)
                404 to ByteArray(0)
            }
            else -> 200 to "grid $url".toByteArray()
        }
    }
}

/** How often and in what order the wind forecast is read. */
class WindReaderTest {
    private val points = windPoints("nyc")
    private var clock = 1_000_000L
    private val delivered = mutableListOf<Pair<String, String>>()

    private fun reader(weather: FakeWeather, dir: java.io.File) =
        WindReader(weather, dir, { id, grid -> delivered += id to grid.decodeToString() }, { clock })

    @Test
    fun aRegionsPointsAreReadTogetherAtMostHourly() {
        assertEquals(5, points.size)
        val dir = Files.createTempDirectory("scenic-wind").toFile()
        val weather = FakeWeather()
        val reader = reader(weather, dir)
        assertTrue(reader.request(points))
        assertEquals(points.map(WindPoint::id), delivered.map { it.first })
        assertEquals(10, weather.asked.size)
        assertEquals("https://api.weather.gov/points/40.7306,-73.9866", weather.asked[0])
        // Within the hour nothing is asked again; after it only the grids are.
        clock += HOUR - 1
        assertFalse(reader.request(points))
        assertEquals(10, weather.asked.size)
        clock += 1
        assertTrue(reader.request(points))
        assertEquals(15, weather.asked.size)
        assertTrue(weather.asked.drop(10).all { it.startsWith("https://grid.example/") })
        // A new launch keeps the grid URLs.
        clock += HOUR
        assertTrue(reader(weather, dir).request(points.take(1)))
        assertEquals(16, weather.asked.size)
        dir.deleteRecursively()
    }

    @Test
    fun aMovedGridIsLookedUpAgainOnce() {
        val dir = Files.createTempDirectory("scenic-wind").toFile()
        val weather = FakeWeather()
        reader(weather, dir).request(points.take(1))
        weather.moved += "https://grid.example/40.7306,-73.9866"
        clock += HOUR
        assertTrue(reader(weather, dir).request(points.take(1)))
        assertEquals(
            listOf(
                "https://grid.example/40.7306,-73.9866",
                "https://api.weather.gov/points/40.7306,-73.9866",
                "https://grid.example/40.7306,-73.9866",
            ),
            weather.asked.drop(2),
        )
        dir.deleteRecursively()
    }

    @Test
    fun aFailedReadIsTriedOnTheNextAsk() {
        val dir = Files.createTempDirectory("scenic-wind").toFile()
        val weather = FakeWeather()
        val reader = reader(weather, dir)
        weather.down = true
        assertFalse(reader.request(points))
        assertTrue(delivered.isEmpty())
        weather.down = false
        assertTrue(reader.request(points))
        assertEquals(5, delivered.size)
        dir.deleteRecursively()
    }

    @Test
    fun anUnexpectedErrorLeavesNoPointStuck() {
        val dir = Files.createTempDirectory("scenic-wind").toFile()
        var broken = true
        val reader = WindReader(FakeWeather(), dir, { id, grid ->
            check(!broken) { "deliver broke" }
            delivered += id to grid.decodeToString()
        }, { clock })
        kotlin.test.assertFailsWith<IllegalStateException> { reader.request(points) }
        broken = false
        assertTrue(reader.request(points))
        assertEquals(5, delivered.size)
        dir.deleteRecursively()
    }

    @Test
    fun aGridUrlCutShortIsLookedUpAgain() {
        val dir = Files.createTempDirectory("scenic-wind").toFile()
        val point = points.first()
        java.io.File(dir, "${point.id}.url").writeText("")
        val weather = FakeWeather()
        assertTrue(reader(weather, dir).request(listOf(point)))
        assertEquals("https://api.weather.gov/points/40.7306,-73.9866", weather.asked.first())
        dir.deleteRecursively()
    }
}
