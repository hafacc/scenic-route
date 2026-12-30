package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.io.File

// The cases of web/components/shell-logic.test.ts and web/src/lenses/selection.test.ts, plus the sheet's rules.
class TripEndpointsTest {
    private val regions =
        Regions.parse(File(System.getProperty("scenic.repository"), "shared/fixtures/cities.json").readText())
    private val nyc = regions.region("nyc")!!
    private val sf = regions.region("sf")!!
    private val unionSquare = GeoPoint(40.7359, -73.9911)
    private val bryantPark = GeoPoint(40.7536, -73.9832)
    private val ferryBuilding = GeoPoint(37.7955, -122.3937)
    private val denver = GeoPoint(39.7392, -104.9903)

    // About eleven meters per ten-thousandth of a degree of latitude.
    private fun north(point: GeoPoint, meters: Double) = GeoPoint(point.lat + meters / 111_320, point.lng)

    @Test
    fun aRouteStartsFromTheFixUntilAStartIsNamed() {
        val live = resolveStart(NO_START, null, unionSquare)
        assertEquals(unionSquare, live.point)
        assertEquals(bryantPark, resolveStart(live, bryantPark, unionSquare).point)
    }

    @Test
    fun aFewMetersDoNotMoveTheStartButWalkingOnDoes() {
        val first = resolveStart(NO_START, null, unionSquare)
        val nudged = resolveStart(first, null, north(unionSquare, 10.0))
        assertSame(first, nudged)
        val walked = resolveStart(nudged, null, north(unionSquare, 40.0))
        assertEquals(north(unionSquare, 40.0), walked.point)
    }

    @Test
    fun smallStepsAddUpToTheResnapDistance() {
        var held = resolveStart(NO_START, null, unionSquare)
        val origin = held.point
        for (meters in listOf(10.0, 20.0)) {
            held = resolveStart(held, null, north(unionSquare, meters))
            assertEquals(origin, held.point)
        }
        held = resolveStart(held, null, north(unionSquare, 30.0))
        assertEquals(north(unionSquare, 30.0), held.point)
    }

    @Test
    fun pinningTheLiveStartWhereItStandsKeepsTheSameStart() {
        val live = resolveStart(NO_START, null, unionSquare)
        val pinned = resolveStart(live, unionSquare.copy(), unionSquare)
        assertEquals(live.point, pinned.point)
        assertSame(pinned, resolveStart(pinned, unionSquare.copy(), bryantPark))
    }

    @Test
    fun clearingANamedStartGoesBackToTheFix() {
        val named = resolveStart(NO_START, unionSquare, null)
        assertEquals(north(unionSquare, 5.0), resolveStart(named, null, north(unionSquare, 5.0)).point)
    }

    @Test
    fun noFixAndNoNamedStartIsNoStart() {
        val live = resolveStart(NO_START, null, unionSquare)
        assertNull(resolveStart(live, null, null).point)
        assertSame(NO_START, resolveStart(NO_START, null, null))
    }

    @Test
    fun aDestinationWithALiveStartPinsIt() {
        assertEquals(unionSquare, liveStartToPin(bryantPark, null, unionSquare))
        assertNull(liveStartToPin(null, null, unionSquare))
        assertNull(liveStartToPin(bryantPark, unionSquare, bryantPark))
        assertNull(liveStartToPin(bryantPark, null, null))
    }

    @Test
    fun settlingPinsTheFixAsADroppedPinOnceADestinationExists() {
        val idle = TripEndpoints().settle(unionSquare)
        assertNull(idle.pinned)
        assertNull(idle.endpoints.manualStart)
        assertEquals(unionSquare, idle.endpoints.start)
        val trip = idle.endpoints.withDest(Place(bryantPark, "Bryant Park")).settle(unionSquare)
        assertEquals(unionSquare, trip.pinned)
        assertEquals(Place(unionSquare, DROPPED_PIN), trip.endpoints.manualStart)
        assertEquals(unionSquare to bryantPark, trip.endpoints.pair)
        // Pinned, the start no longer follows the fix.
        val walked = trip.endpoints.settle(north(unionSquare, 100.0))
        assertNull(walked.pinned)
        assertEquals(unionSquare, walked.endpoints.start)
    }

    @Test
    fun withNoFixADestinationWaitsForAStart() {
        val trip = TripEndpoints().withDest(Place(bryantPark, "Bryant Park")).settle(null)
        assertNull(trip.pinned)
        assertNull(trip.endpoints.pair)
        assertTrue(trip.endpoints.needsStart(hasFix = false))
        assertTrue(trip.endpoints.routing)
        assertNull(trip.endpoints.startText(hasFix = false))
        // The fix arriving is pinned.
        val located = trip.endpoints.settle(unionSquare)
        assertEquals(unionSquare, located.pinned)
        assertFalse(located.endpoints.needsStart(hasFix = true))
    }

    @Test
    fun clearingTheStartWithADestinationPinsTheNextFix() {
        val trip = TripEndpoints().withDest(Place(bryantPark, null)).withStart(Place(unionSquare, "Union Square"))
        val cleared = trip.clearStart()
        assertNull(cleared.manualStart)
        assertEquals("My location", cleared.startText(hasFix = true))
        assertEquals(ferryBuilding, cleared.settle(ferryBuilding).pinned)
    }

    @Test
    fun startTextIsTheNamedStartThenMyLocation() {
        val trip = TripEndpoints().withStart(Place(unionSquare, "Union Square"))
        assertEquals("Union Square", trip.startText(hasFix = true))
        assertEquals("My location", TripEndpoints().startText(hasFix = true))
        assertNull(TripEndpoints().startText(hasFix = false))
    }

    @Test
    fun swapExchangesStartAndDestination() {
        val start = Place(unionSquare, "Union Square")
        val dest = Place(bryantPark, "Bryant Park")
        val swapped = TripEndpoints().withStart(start).withDest(dest).swap()
        assertEquals(dest, swapped.manualStart)
        assertEquals(start, swapped.dest)
        // With a live start the destination becomes the start and the other end is asked for.
        val live = TripEndpoints().withDest(dest).swap()
        assertEquals(dest, live.manualStart)
        assertNull(live.dest)
    }

    @Test
    fun clearingTheDestinationKeepsTheCardOpenUntilClosed() {
        val trip = TripEndpoints().withDest(Place(bryantPark, null)).clearDest()
        assertTrue(trip.routing)
        assertFalse(trip.close().routing)
        assertFalse(TripEndpoints().routing)
    }

    @Test
    fun aNameLandsOnlyWhereItWasAskedFor() {
        val pin = Place(unionSquare, DROPPED_PIN)
        assertEquals(Place(unionSquare, "Union Square"), pin.relabeled(unionSquare, "Union Square"))
        val moved = Place(bryantPark, DROPPED_PIN)
        assertSame(moved, moved.relabeled(unionSquare, "Union Square"))
        assertNull(null.relabeled(unionSquare, "Union Square"))
        val trip = TripEndpoints().withDest(pin).relabel(TripEnd.DEST, unionSquare, "Union Square")
        assertEquals("Union Square", trip.dest?.label)
        assertNull(trip.relabel(TripEnd.START, unionSquare, "Union Square").manualStart)
    }

    @Test
    fun anEndOutsideTheRegionIsAnError() {
        val outside = TripEndpoints().withStart(Place(unionSquare, null)).withDest(Place(GeoPoint(41.2, -73.9), null))
        val settled = outside.settle(null).endpoints
        val message = "That point is outside New York City, and a route cannot leave it."
        assertEquals(message, settled.outsideError(nyc))
        assertEquals(
            "That point is outside the Bay Area, and a route cannot leave it.",
            TripEndpoints().withDest(Place(unionSquare, null)).outsideError(sf),
        )
        val inside = TripEndpoints().withStart(Place(unionSquare, null)).withDest(Place(bryantPark, null))
        assertNull(inside.settle(null).endpoints.outsideError(nyc))
    }

    @Test
    fun theFirstWalkAndAPinnedStartAreNotMoves() {
        val walk = EndpointsKey("40.80,-73.96", "40.77,-73.95")
        assertFalse(endpointsMoved(null, walk))
        assertFalse(endpointsMoved(EndpointsKey(null, walk.dest), walk))
        assertTrue(endpointsMoved(walk, walk.copy(dest = "40.71,-74.00")))
        assertTrue(endpointsMoved(walk, walk.copy(start = "40.71,-74.00")))
        assertTrue(endpointsMoved(walk, null))
        assertFalse(endpointsMoved(null, null))
    }

    @Test
    fun theKeyIgnoresNames() {
        val named = TripEndpoints().withDest(Place(bryantPark, DROPPED_PIN))
        assertEquals(named.key, named.relabel(TripEnd.DEST, bryantPark, "Bryant Park").key)
        assertNull(named.key?.start)
        assertNull(TripEndpoints().key)
    }

    @Test
    fun aTapOnFollowLocatesReleasesEngagesOrEnters() {
        assertEquals(FollowTap.LOCATE, tapFollow(true, null, false))
        assertEquals(FollowTap.LOCATE, tapFollow(false, null, false))
        assertEquals(FollowTap.RELEASE, tapFollow(true, unionSquare, true))
        assertEquals(FollowTap.ENGAGE, tapFollow(false, unionSquare, true))
        assertEquals(FollowTap.ENTER, tapFollow(false, ferryBuilding, false))
        assertEquals(FollowTap.ENTER, tapFollow(true, ferryBuilding, false))
    }

    @Test
    fun theFirstFixOpensTheMapOnTheReader() {
        val located = FirstFix(sf, ferryBuilding, LOCATED_ZOOM, follow = true)
        assertEquals(located, placeFirstFix(regions, ferryBuilding, false))
        val nearest = regions.nearest(denver)
        assertEquals(
            FirstFix(nearest, nearest.center, REGION_ZOOM, follow = false),
            placeFirstFix(regions, denver, false),
        )
        assertEquals(FirstFix(null, null, REGION_ZOOM, follow = false), placeFirstFix(regions, denver, true))
        assertNull(placeFirstFix(regions, ferryBuilding, true))
    }

    @Test
    fun regionsInViewOverlapTheScreen() {
        val manhattan = Bounds(40.70, -74.02, 40.80, -73.93)
        assertEquals(listOf(nyc), regions.inView(manhattan))
        assertTrue(regions.inView(Bounds(20.0, -130.0, 50.0, -60.0)).size > 1)
        assertTrue(nyc.contains(unionSquare))
        assertFalse(nyc.contains(ferryBuilding))
    }
}
