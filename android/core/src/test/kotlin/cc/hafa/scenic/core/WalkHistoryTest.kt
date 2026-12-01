package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

/** The History section's words and the switch's asks. */
class WalkHistoryTest {
    private val granted = WalkAccess(
        location = true,
        activity = true,
        background = true,
        notifications = true,
        playServices = true,
    )

    @Test
    fun theCountReadsAsTheWebsDoes() {
        assertEquals("Nothing remembered yet", walksCountLine(0))
        assertEquals("1 block remembered", walksCountLine(1))
        assertEquals("12 blocks remembered", walksCountLine(12))
    }

    @Test
    fun everyPermissionAndPlayServicesRememberInTheBackground() {
        assertTrue(granted.inBackground)
        assertEquals(emptyList<WalkAsk>(), granted.asks())
        for (refused in listOf(
            granted.copy(location = false),
            granted.copy(activity = false),
            granted.copy(background = false),
            granted.copy(notifications = false),
            granted.copy(playServices = false),
        )) {
            assertFalse(refused.inBackground, "$refused")
        }
    }

    @Test
    fun theFlowAsksLocationThenTheDisclosureThenActivityAllTheTimeAndNotifications() {
        val none = WalkAccess(
            location = false,
            activity = false,
            background = false,
            notifications = false,
            playServices = true,
        )
        assertEquals(
            listOf(WalkAsk.LOCATION, WalkAsk.DISCLOSURE, WalkAsk.ACTIVITY, WalkAsk.BACKGROUND, WalkAsk.NOTIFICATIONS),
            none.asks(),
        )
        // The disclosure comes back each time until both background asks are held.
        assertEquals(listOf(WalkAsk.DISCLOSURE, WalkAsk.BACKGROUND), granted.copy(background = false).asks())
        assertEquals(listOf(WalkAsk.NOTIFICATIONS), granted.copy(notifications = false).asks())
    }

    @Test
    fun withoutPlayServicesOnlyTheLocationIsAsked() {
        val noPlay = WalkAccess(
            location = false,
            activity = false,
            background = false,
            notifications = false,
            playServices = false,
        )
        assertEquals(listOf(WalkAsk.LOCATION), noPlay.asks())
        assertEquals(emptyList<WalkAsk>(), noPlay.copy(location = true).asks())
    }

    @Test
    fun theDisclosureSaysOnlyWhatComesNext() {
        val none = granted.copy(activity = false, background = false)
        assertEquals("Next, allow physical activity, then choose \"Allow all the time\".", disclosureNext(none))
        assertEquals("Next, allow physical activity.", disclosureNext(granted.copy(activity = false)))
        assertEquals("Next, choose \"Allow all the time\".", disclosureNext(granted.copy(background = false)))
    }

    @Test
    fun aFreshLastPlaceDecidesWhereAWalkStartsAndAStaleOneAsks() {
        assertEquals(StartPlace.INSIDE, startPlace(0, lastInRegion = true))
        assertEquals(StartPlace.OUTSIDE, startPlace(PLACE_FRESH_MS, lastInRegion = false))
        assertEquals(StartPlace.ASK, startPlace(PLACE_FRESH_MS + 1, lastInRegion = true))
        assertEquals(StartPlace.ASK, startPlace(null, lastInRegion = false))
    }
}
