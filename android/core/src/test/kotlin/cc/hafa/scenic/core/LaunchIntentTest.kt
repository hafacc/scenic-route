package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNotNull
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class LaunchIntentTest {
    private val link = "https://scenic.hafa.cc/#to=40.7527,-73.9772&city=nyc"

    @Test
    fun aTappedLinkOrSharedTextIsHandedOver() {
        assertNotNull(Handed.read(link, null, null, fromHistory = false).link)
        val text = Handed.read(null, "100 Main St", "Home", fromHistory = false)
        assertEquals(SharedText("100 Main St", "Home"), text.shared)
        assertNull(text.link)
    }

    @Test
    fun aSharedLinkOpensAsALink() {
        val shared = Handed.read(null, link, null, fromHistory = false)
        assertNotNull(shared.link)
        assertNull(shared.shared)
    }

    @Test
    fun aRelaunchFromRecentsHandsNothingAgain() {
        assertEquals(Handed(null, null), Handed.read(link, null, null, fromHistory = true))
        assertEquals(Handed(null, null), Handed.read(null, "100 Main St", null, fromHistory = true))
    }
}
