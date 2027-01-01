package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.assertTouchWidthIsEqualTo
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import cc.hafa.scenic.core.Region
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The map's buttons and the menu under the last of them. */
@RunWith(AndroidJUnit4::class)
class MapMenuTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var picked: Region? = null
    private var opened = emptyList<String>()

    @Before
    fun show() {
        val app = compose.activity.application as ScenicApplication
        val actions = MapControls(
            onRegion = { picked = it },
            onLocate = {},
            onShare = {},
            onSettings = { opened = opened + "settings" },
            onAbout = { opened = opened + "about" },
        )
        compose.setContent {
            ScenicTheme(dark = false) {
                Controls(app, app.regions.cities.first(), location = true, actions = actions, inRow = false)
            }
        }
    }

    @Test
    fun everyButtonTakesA48DpTouch() {
        for (label in listOf("Following your location", "Share a link to this view", "Menu")) {
            compose.onNodeWithContentDescription(label, useUnmergedTree = false)
                .assertTouchWidthIsEqualTo(48.dp)
                .assertTouchHeightIsEqualTo(48.dp)
        }
    }

    @Test
    fun settingsComesAfterEverythingButFeedback() {
        compose.onNodeWithContentDescription("Menu").performClick()
        val tops = listOf("Region", "About", "Settings", "Feedback").map { label ->
            compose.onNodeWithText(label, substring = true).getUnclippedBoundsInRoot().top
        }
        for ((above, below) in tops.zipWithNext()) {
            // Material's row is 44 dp in a 48 dp step; the pixels round.
            assertTrue(below - above > 47.5.dp)
        }
        compose.onNodeWithText("Theme").assertDoesNotExist()
        compose.onNodeWithText("Tell me about a problem or an idea").assertDoesNotExist()
    }

    @Test
    fun aRowClosesTheMenuAndOpensItsPage() {
        compose.onNodeWithContentDescription("Menu").performClick()
        compose.onNodeWithText("About").performClick()
        compose.onNodeWithText("About").assertDoesNotExist()
        compose.onNodeWithContentDescription("Menu").performClick()
        compose.onNodeWithText("Settings").performClick()
        assertEquals(listOf("about", "settings"), opened)
    }

    @Test
    fun pickingARegionAppliesItAndCloses() {
        compose.onNodeWithContentDescription("Menu").performClick()
        compose.onNodeWithText("New York City").assertIsDisplayed().performClick()
        compose.onNodeWithText("New York City").assertIsSelected()
        compose.onNodeWithText("Cancel").performClick()
        assertTrue(picked == null)
        compose.onNodeWithContentDescription("Menu").performClick()
        compose.onNodeWithText("New York City").performClick()
        compose.onNodeWithText("St. Louis").performClick()
        compose.onNodeWithText("Cancel").assertDoesNotExist()
        assertEquals("stl", picked?.id)
    }
}
