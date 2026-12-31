package cc.hafa.scenic.core

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

private val repository = File(System.getProperty("scenic.repository"))

/** The credits read from the shared fixture: each region's sources, and the shared ones. */
class CreditsTest {
    private val credits = Credits.parse(repository.resolve("shared/fixtures/credits.json").readText())

    @Test
    fun everyRegionListsItsOwnSourcesAndTheSharedOnesAreListedOnce() {
        val regions = Regions.parse(repository.resolve("shared/fixtures/cities.json").readText())
        assertEquals(regions.cities.map { it.id }.toSet(), credits.regions.keys)
        assertEquals("Tree pollen", credits.shared.first().label)
        for (sources in credits.regions.values) {
            assertTrue(sources.isNotEmpty() && sources.none { it in credits.shared })
        }
    }

    @Test
    fun aSourceWithALicenseFileLinksToTheSite() {
        val places = credits.shared.first { it.label == "Places" }
        assertEquals("https://scenic.hafa.cc/licenses/CDLA-Permissive-2.0.txt", places.licenseUrl)
        assertTrue(credits.shared.any { it.licenseUrl == null })
    }
}
