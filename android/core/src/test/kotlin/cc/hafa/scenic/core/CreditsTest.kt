package cc.hafa.scenic.core

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val repository = File(System.getProperty("scenic.repository"))

/** The credits read from the shared fixture: a region's sources, then the shared ones. */
class CreditsTest {
    private val credits = Credits.parse(repository.resolve("shared/fixtures/credits.json").readText())

    @Test
    fun aRegionListsItsOwnSourcesThenTheSharedOnes() {
        val nyc = credits.sources("nyc")
        assertEquals("Tree pollen", nyc.first().label)
        assertEquals(credits.shared, nyc.takeLast(credits.shared.size))
        assertEquals(credits.shared, credits.sources("nowhere"))
    }

    @Test
    fun aSourceWithALicenseFileLinksToTheSite() {
        val places = credits.shared.first { it.label == "Places" }
        assertEquals("https://scenic.hafa.cc/licenses/CDLA-Permissive-2.0.txt", places.licenseUrl)
        assertTrue(credits.shared.any { it.licenseUrl == null })
    }
}
