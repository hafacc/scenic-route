package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.WindowInfo
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Where the trip's panel stands by the window's width, and that a side panel put down stays down over a resize. */
@RunWith(AndroidJUnit4::class)
class PanelStateTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var width by mutableStateOf(411.dp)
    private lateinit var panel: PanelState

    private fun show() {
        val session = MapSession()
        compose.setContent {
            val pixels = with(LocalDensity.current) { width.roundToPx() }
            val window = object : WindowInfo {
                override val isWindowFocused = true
                override val containerSize = IntSize(pixels, pixels)
            }
            CompositionLocalProvider(LocalSession provides session, LocalWindowInfo provides window) {
                panel = rememberPanelState()
            }
        }
    }

    private fun sideAt(window: Dp): Dp? {
        width = window
        compose.waitForIdle()
        return panel.sideWidth
    }

    @Test
    fun aWideWindowHasThePanelAtItsSide() {
        show()
        assertEquals(null, sideAt(411.dp))
        assertEquals(null, sideAt(599.dp))
        assertEquals(320f, sideAt(600.dp)?.value ?: 0f, 0.5f)
        assertEquals(329f, sideAt(673.dp)?.value ?: 0f, 0.5f)
        assertEquals(448f, sideAt(800.dp)?.value ?: 0f, 0.5f)
        assertEquals(448f, sideAt(1280.dp)?.value ?: 0f, 0.5f)
        assertEquals(with(compose.density) { 464.dp.roundToPx() }, panel.covers)
    }

    @Test
    fun aSidePanelPutDownStaysDownOverAResize() {
        show()
        sideAt(800.dp)
        assertFalse(panel.minimized)
        runBlocking { panel.lower() }
        assertTrue(panel.minimized)
        sideAt(411.dp)
        sideAt(1280.dp)
        assertTrue(panel.minimized)
        runBlocking { panel.raise() }
        assertFalse(panel.minimized)
    }
}
