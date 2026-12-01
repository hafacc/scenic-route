package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class RegionHeldTest {
    private class Router : AutoCloseable {
        var closed = 0

        override fun close() {
            closed += 1
        }
    }

    @Test
    fun aRegionSwitchClosesTheRouter() {
        val routers = RegionHeld<Router>()
        val nyc = Router()
        assertTrue(routers.enter("nyc"))
        assertTrue(routers.opened("nyc", nyc))
        assertFalse(routers.enter("nyc"))
        assertEquals(0, nyc.closed)
        assertTrue(routers.enter("sf"))
        assertEquals(1, nyc.closed)
        assertNull(routers.held)
    }

    @Test
    fun aRouterOpenedForARegionLeftIsClosedAtOnce() {
        val routers = RegionHeld<Router>()
        routers.enter("nyc")
        routers.enter("sf")
        val late = Router()
        assertFalse(routers.opened("nyc", late))
        assertEquals(1, late.closed)
        assertNull(routers.held)
    }

    @Test
    fun closingClosesTheRouterAndForgetsTheRegion() {
        val routers = RegionHeld<Router>()
        val nyc = Router()
        routers.enter("nyc")
        routers.opened("nyc", nyc)
        routers.close()
        assertEquals(1, nyc.closed)
        assertNull(routers.region)
        // One still opening when the session ended is not kept either.
        val late = Router()
        assertFalse(routers.opened("nyc", late))
        assertEquals(1, late.closed)
    }

    @Test
    fun theSameRouterAgainIsKeptOpen() {
        val routers = RegionHeld<Router>()
        val nyc = Router()
        routers.enter("nyc")
        routers.opened("nyc", nyc)
        routers.opened("nyc", nyc)
        assertSame(nyc, routers.held)
        assertEquals(0, nyc.closed)
    }
}
