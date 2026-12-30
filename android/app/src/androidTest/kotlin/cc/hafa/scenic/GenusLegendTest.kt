package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.click
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import cc.hafa.scenic.core.ffi.GenusRow
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The genus key folded to its mint row and back, over a map that takes any tap it misses. */
@RunWith(AndroidJUnit4::class)
class GenusLegendTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var trees by mutableStateOf(TreeChoice())
    private var mapTaps = 0
    private val key get() = compose.onNodeWithContentDescription("Genus colors")

    @Before
    fun show() {
        val rows = listOf("Oak", "Maple").mapIndexed { id, name -> GenusRow(id.toUByte(), name, "#d92847") }
        compose.setContent {
            Box(Modifier.fillMaxSize().clickable { mapTaps++ })
            Box(Modifier.padding(80.dp)) { LegendColumn { GenusLegend(rows, dark = false, trees) { trees = it } } }
        }
    }

    private fun assertState(state: String) {
        key.assert(SemanticsMatcher.expectValue(SemanticsProperties.StateDescription, state))
    }

    @Test
    fun aGenusSwitchedOffStaysOffOverAFold() {
        assertState("Expanded")
        compose.onNodeWithText("Oak").performClick()
        compose.onNodeWithText("Oak").assertIsOff()
        key.performClick()
        assertState("Collapsed")
        compose.onNodeWithText("Oak").assertDoesNotExist()
        compose.onNodeWithText("BY GENUS").assertExists()
        key.performClick()
        assertState("Expanded")
        compose.onNodeWithText("Oak").assertIsOff()
        compose.onNodeWithText("Maple").assertIsOn()
    }

    @Test
    fun bothStatesTakeTapsOver48Dp() {
        for (state in listOf("Expanded", "Collapsed", "Expanded", "Collapsed")) {
            assertState(state)
            key.assertHeightIsAtLeast(48.dp)
            val bottom = state == "Collapsed"
            key.performTouchInput { click(Offset(centerX, if (bottom) height - 2f else 2f)) }
        }
        assertState("Expanded")
        assertEquals(0, mapTaps)
    }
}
