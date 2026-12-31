package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

/** The button for the notice of a walk being remembered. */
class NoticeStepTest {
    @Test
    fun aNoticeThatShowsNeedsNothing() {
        assertNull(noticeStep(permitted = true, enabled = true, blocked = false))
    }

    @Test
    fun aMissingPermissionIsAskedForFirst() {
        assertEquals(NoticeStep.ASK, noticeStep(permitted = false, enabled = false, blocked = false))
        assertEquals(NoticeStep.ASK, noticeStep(permitted = false, enabled = false, blocked = true))
    }

    @Test
    fun theAppsPageComesBeforeTheChannels() {
        assertEquals(NoticeStep.OPEN_APP, noticeStep(permitted = true, enabled = false, blocked = true))
        assertEquals(NoticeStep.OPEN_CHANNEL, noticeStep(permitted = true, enabled = true, blocked = true))
    }

    @Test
    fun theFirstUnexplainedRefusalDoesNothing() {
        assertFalse(refusalOpensPage(answered = false, before = false, after = false))
    }

    @Test
    fun anUnexplainedRefusalAfterAnyAnswerOpensThePage() {
        assertTrue(refusalOpensPage(answered = true, before = false, after = false))
    }

    @Test
    fun aRefusalExplainedBeforeOrAfterNeverOpensThePage() {
        for (answered in listOf(false, true)) {
            assertFalse(refusalOpensPage(answered, before = false, after = true), "first refusal, $answered")
            assertFalse(refusalOpensPage(answered, before = true, after = true), "closed after a refusal, $answered")
            assertFalse(refusalOpensPage(answered, before = true, after = false), "last refusal, $answered")
        }
    }
}
