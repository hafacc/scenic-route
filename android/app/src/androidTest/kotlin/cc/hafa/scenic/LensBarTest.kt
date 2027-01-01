package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.requiredWidth
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import cc.hafa.scenic.core.Lens
import cc.hafa.scenic.core.Toggles
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val BAR = "bar"
private const val CLOSE = "close"

/** The lens row, whose chosen lens is named only with no trip open. */
@RunWith(AndroidJUnit4::class)
class LensBarTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var width by mutableStateOf(411.dp)
    private var buttons by mutableStateOf(0)

    private fun show() {
        val names = listOf("Naturalist", "Rain", "Historic", "Street life")
        val lenses = names.map { Lens(it.lowercase(), it, "#0D9488", emptyList(), emptyList(), seasonal = false) }
        val offered = SwitchesOffered(shade = true, hill = true, familiar = true, ferry = false)
        compose.setContent {
            ScenicTheme(dark = false) {
                Box(Modifier.requiredWidth(width).testTag(BAR)) {
                    val state = LensBarState(lenses, "naturalist", offered, Toggles(), onLens = {}, onToggles = {})
                    val trip: (@Composable () -> Unit)? = if (buttons == 0) null else ({
                        Row(Modifier.testTag(CLOSE)) { repeat(buttons) { Box(Modifier.size(40.dp, 48.dp)) } }
                    })
                    LensBar(state, dark = false, end = trip)
                }
            }
        }
    }

    private fun assertRow(screen: Dp, buttons: Int, named: Boolean) {
        width = screen
        this.buttons = buttons
        val name = compose.onNodeWithText("Naturalist", useUnmergedTree = true)
        if (named) name.assertIsDisplayed() else name.assertDoesNotExist()
        compose.onNodeWithContentDescription("Naturalist").assertIsSelected()
        val last = compose.onNodeWithContentDescription("Street life").getUnclippedBoundsInRoot()
        val switch = compose.onNodeWithContentDescription("Sun and shade ignored").getUnclippedBoundsInRoot()
        assertTrue("the last lens is whole at $screen", last.right <= switch.left)
    }

    @Test
    fun theChosenLensIsNamedOnlyWithNoTripOpen() {
        show()
        assertRow(411.dp, buttons = 0, named = true)
        assertRow(411.dp, buttons = 1, named = false)
        assertRow(411.dp, buttons = 2, named = false)
        assertRow(393.dp, buttons = 2, named = false)
        assertRow(360.dp, buttons = 1, named = false)
        assertRow(360.dp, buttons = 2, named = false)
        // Wide enough for the name too.
        assertRow(800.dp, buttons = 2, named = false)
        assertRow(411.dp, buttons = 0, named = true)
    }

    @Test
    fun withNoTripTheNameStaysHoweverNarrow() {
        show()
        width = 300.dp
        compose.onNodeWithText("Naturalist", useUnmergedTree = true).assertExists()
    }

    @Test
    fun theLastButtonStands36DpFromTheEdge() {
        show()
        val familiar = compose.onNodeWithContentDescription("History ignored").getUnclippedBoundsInRoot()
        val edge = compose.onNodeWithTag(BAR).getUnclippedBoundsInRoot().right
        assertEquals(36f, (edge - (familiar.left + familiar.right) / 2).value, 1f)
        buttons = 2
        val close = compose.onNodeWithTag(CLOSE).getUnclippedBoundsInRoot()
        assertEquals(36f, (edge - (close.right - 20.dp)).value, 1f)
    }
}
