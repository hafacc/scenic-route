package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** "Clear stored maps" asking before it clears. */
@RunWith(AndroidJUnit4::class)
class ClearStoredMapsTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun theButtonAsksAndCancelLeavesSettingsAsItWas() {
        val app = compose.activity.application as ScenicApplication
        app.start()
        compose.setContent {
            ScenicTheme(dark = false) { SettingsScreen(app, Theme.SYSTEM, onTheme = {}, onBack = {}) }
        }
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText("Clear stored maps"))
        compose.onNodeWithText("Clear stored maps").performClick()
        compose.onNodeWithText("Clear stored maps?").assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Clear stored maps?").assertDoesNotExist()
        compose.onNodeWithText("Clear stored maps").assertIsDisplayed()
    }

    @Test
    fun theButtonSharesARowWithWhatIsKept() {
        compose.setContent { ScenicTheme(dark = false) { StoredMaps("24 MB kept", onClear = {}) } }
        val kept = compose.onNodeWithText("24 MB kept").getUnclippedBoundsInRoot()
        val button = compose.onNodeWithText("Clear stored maps").getUnclippedBoundsInRoot()
        assertTrue(button.left >= kept.right)
        assertTrue(kept.top >= button.top && kept.bottom <= button.bottom)
    }

    @Test
    fun onlyClearClears() {
        var cleared = 0
        var dismissed = 0
        compose.setContent {
            ScenicTheme(dark = false) { ClearQuestion(onDismiss = { dismissed++ }, onClear = { cleared++ }) }
        }
        compose.onNodeWithText("Cancel").performClick()
        assertEquals(1 to 0, dismissed to cleared)
        compose.onNodeWithText("Clear").performClick()
        assertEquals(1 to 1, dismissed to cleared)
    }
}
