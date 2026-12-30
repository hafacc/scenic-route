package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.io.File

// The link rules of design 2.10 and 2.11 (shell-logic.ts:frameLink), read and written by the core.
class TripLinkTest {
    private val regions =
        Regions.parse(File(System.getProperty("scenic.repository"), "shared/fixtures/cities.json").readText())
    private val nyc = regions.region("nyc")!!
    private val stl = regions.region("stl")!!
    private val unionSquare = GeoPoint(40.7359, -73.9911)

    private fun parse(url: String) = checkNotNull(TripLink.parse(url)) { url }

    @Test
    fun aLinkReadsItsPlacesAndRegion() {
        val link = parse("https://scenic.hafa.cc/#from=40.7359,-73.9911&to=41.2000,-73.9000&city=nyc")
        assertEquals(unionSquare, link.from)
        assertEquals(GeoPoint(41.2, -73.9), link.to)
        assertEquals(nyc, link.region(regions))
        assertTrue(link.placesTheMap)
        val pin = parse("#pin=40.7527,-73.9772")
        assertEquals(nyc, pin.region(regions))
        assertNotNull(pin.pin)
        val camera = parse("#at=40.7359,-73.9911,15&lens=rain")
        assertEquals(unionSquare, camera.at)
        assertEquals(15.0, camera.atZoom)
        assertEquals("rain", camera.lens)
        assertNull(camera.region(regions))
        assertNull(parse("#from=91,0&to=1,2").from)
        assertFalse(parse("#city=sf").placesTheMap)
    }

    @Test
    fun theRegionComesFromTheCityThenTheDestinationThenThePin() {
        assertEquals(stl, parse("#to=40.74,-73.98&city=stl").region(regions))
        assertEquals(stl, parse("#to=38.6362,-90.2330&pin=40.75,-73.97").region(regions))
        assertEquals(nyc, parse("#pin=40.75,-73.97").region(regions))
        assertNull(parse("#lens=rain").region(regions))
    }

    @Test
    fun onlyALinkWithItsOwnCameraKeepsTheLandingRouteFromBeingFramed() {
        val framed = parse("#to=40.7420,-73.9800&at=40.7359,-73.9911,15&city=nyc")
        assertEquals(GeoPoint(40.742, -73.98), framed.preframedDest)
        assertNull(parse("#to=40.7420,-73.9800&city=nyc").preframedDest)
    }

    @Test
    fun aLinksSwitchesOverrideTheStoredOnesItNames() {
        val stored = Toggles(sun = Sun.SUN, hills = Hills.SOME, ferries = false)
        val link = parse("#to=40.74,-73.98&sun=shade&city=nyc")
        assertEquals(Toggles(sun = Sun.SHADE, hills = Hills.SOME, ferries = false), link.toggles(stored))
        assertTrue(link.namesToggles)
        assertEquals(stored, parse("#to=40.74,-73.98").toggles(stored))
    }

    @Test
    fun aChosenCardTheTreesAndSharedTextAreRead() {
        val link = parse("#to=40.74,-73.98&alt=2&lens=pollen&pollen-off=oak,birch&q=Katz%27s")
        assertEquals(2, link.alt)
        assertEquals(setOf("oak", "birch"), link.pollenOff)
        assertEquals("Katz's", link.query)
    }

    @Test
    fun otherSitesAndBareTextAreNotLinks() {
        assertNull(TripLink.parse("https://example.com/#to=40.74,-73.98"))
        assertNull(TripLink.parse("union sq"))
        assertNull(TripLink.parse("https://scenic.hafa.cc/"))
    }

    @Test
    fun aSharedViewRoundTrips() {
        val state = ShareState(
            from = unionSquare,
            to = GeoPoint(40.742, -73.98),
            pin = null,
            lens = "rain",
            alt = 1,
            toggles = Toggles(),
            at = GeoPoint(40.738, -73.985),
            atZoom = 15.0,
            region = "nyc",
            pollenOff = emptySet(),
        )
        val link = shareLink(state, pricesPollen = false)
        assertEquals(
            "https://scenic.hafa.cc/#from=40.7359,-73.9911&to=40.742,-73.98&lens=rain&alt=1&sun=neutral" +
                "&hills=any&ferries=1&at=40.738,-73.985,15&city=nyc",
            link,
        )
        val back = parse(link)
        assertEquals(state.from, back.from)
        assertEquals(state.to, back.to)
        assertEquals(1, back.alt)
        assertEquals("rain", back.lens)
        assertEquals(nyc, back.region(regions))
    }

    @Test
    fun aViewWithNothingChosenLeavesTheDefaultsOut() {
        val state = ShareState(
            from = null,
            to = null,
            pin = GeoPoint(40.7527, -73.9772),
            lens = "naturalist",
            alt = null,
            toggles = Toggles(),
            at = GeoPoint(40.7527, -73.9772),
            atZoom = 16.0,
            region = "nyc",
            pollenOff = setOf("oak"),
        )
        assertEquals(
            "https://scenic.hafa.cc/#pin=40.7527,-73.9772&at=40.7527,-73.9772,16&city=nyc",
            shareLink(state, false),
        )
    }
}
