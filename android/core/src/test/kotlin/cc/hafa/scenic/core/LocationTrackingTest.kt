package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class LocationTrackingTest {
    private val front = TrackingInputs(permitted = true, shown = true, following = false, walking = false)

    @Test
    fun theMapOnScreenTracksPreciselyOnlyWhileFollowing() {
        assertEquals(Tracking.IDLE, front.tracking)
        assertEquals(Tracking.PRECISE, front.copy(following = true).tracking)
    }

    @Test
    fun rememberingWalksAsksForPreciseFixesOnlyWithTheMapOnScreen() {
        val remembering = front.copy(remembering = true)
        assertEquals(Tracking.PRECISE, remembering.tracking)
        assertEquals(Tracking.OFF, remembering.copy(shown = false).tracking)
        assertEquals(Tracking.OFF, remembering.copy(permitted = false).tracking)
    }

    @Test
    fun openDirectionsKeepTrackingInTheBackground() {
        assertEquals(Tracking.WALK, front.copy(walking = true).tracking)
        assertEquals(Tracking.WALK, front.copy(walking = true, shown = false).tracking)
    }

    @Test
    fun closedDirectionsStopTrackingInTheBackground() {
        assertEquals(Tracking.OFF, front.copy(shown = false).tracking)
        assertEquals(Tracking.OFF, front.copy(shown = false, following = true).tracking)
    }

    @Test
    fun noPermissionTracksNothing() {
        val refused = front.copy(permitted = false)
        assertEquals(Tracking.OFF, refused.tracking)
        assertEquals(Tracking.OFF, refused.copy(walking = true, following = true).tracking)
    }

    @Test
    fun theServiceStartsOnlyInFrontAndStopsWithTheWalk() {
        assertTrue(servesWalk(Tracking.WALK, inFront = true, serving = false))
        assertFalse(servesWalk(Tracking.WALK, inFront = false, serving = false))
        assertTrue(servesWalk(Tracking.WALK, inFront = false, serving = true))
        assertFalse(servesWalk(Tracking.PRECISE, inFront = true, serving = true))
        assertFalse(servesWalk(Tracking.OFF, inFront = false, serving = true))
    }
}
