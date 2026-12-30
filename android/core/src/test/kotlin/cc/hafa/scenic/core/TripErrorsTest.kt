package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.TripEnd as FfiTripEnd
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import java.io.File

// The four red lines of design 2.5, from the core's plan errors.
class TripErrorsTest {
    private val regions =
        Regions.parse(File(System.getProperty("scenic.repository"), "shared/fixtures/cities.json").readText())
    private val sf = regions.region("sf")!!

    @Test
    fun eachFailureSaysItsLine() {
        assertEquals(
            "That point is outside the Bay Area, and a route cannot leave it.",
            tripErrorMessage(ScenicException.OutsideRegion(FfiTripEnd.DESTINATION), sf),
        )
        assertEquals(TOO_FAR_MESSAGE, tripErrorMessage(ScenicException.StartTooFar(), sf))
        assertEquals(TOO_FAR_MESSAGE, tripErrorMessage(ScenicException.DestTooFar(), sf))
        assertEquals(NO_CONNECTION_MESSAGE, tripErrorMessage(ScenicException.Disconnected(), sf))
        assertEquals(ROUTING_FAILED_MESSAGE, tripErrorMessage(ScenicException.Fetch("routing/sf.bin", "offline"), sf))
        assertEquals(ROUTING_FAILED_MESSAGE, tripErrorMessage(ScenicException.Decode("cut short"), sf))
        assertEquals(ROUTING_FAILED_MESSAGE, tripErrorMessage(ScenicException.TooNew("GRPH", 13u, 12u), sf))
    }

    @Test
    fun anOvertakenPlanSaysNothing() {
        assertNull(tripErrorMessage(ScenicException.Cancelled(), sf))
    }
}
