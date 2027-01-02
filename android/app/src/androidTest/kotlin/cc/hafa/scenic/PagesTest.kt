package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import cc.hafa.scenic.core.Region
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val WAIT_MS = 10_000L

/** About's list of every region, and the dialogs Settings picks from. */
@RunWith(AndroidJUnit4::class)
class PagesTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private lateinit var app: ScenicApplication
    private var closed = 0

    @Before
    fun start() {
        app = compose.activity.application as ScenicApplication
        app.start()
    }

    private fun scrollTo(text: String) {
        compose.onNode(hasScrollToNodeAction()).performScrollToNode(hasText(text))
    }

    private fun back() {
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        compose.waitForIdle()
    }

    private fun row(city: Region) = compose.onNode(hasText(city.name) and hasClickAction())

    @Test
    fun everyRegionStartsClosedAndStaysOpenUntilClosed() {
        compose.setContent { ScenicTheme(dark = false) { AboutScreen(app, onBack = { closed++ }) } }
        val cities = app.regions.cities
        for (city in cities) {
            scrollTo(city.name)
            row(city).assert(hasStateDescription("Collapsed"))
            compose.onNodeWithText(firstSource(city)).assertDoesNotExist()
        }
        for (city in cities) {
            scrollTo(city.name)
            row(city).performClick().assert(hasStateDescription("Expanded"))
            scrollTo(firstSource(city))
            compose.onNodeWithText(firstSource(city)).assertIsDisplayed()
        }
        for (city in cities) {
            scrollTo(firstSource(city))
            scrollTo(city.name)
            row(city).performClick().assert(hasStateDescription("Collapsed"))
            compose.onNodeWithText(firstSource(city)).assertDoesNotExist()
        }
        scrollTo("Privacy policy")
        assertEquals(0, closed)
        back()
        assertEquals(1, closed)
    }

    private fun firstSource(city: Region) = app.credits.regions.getValue(city.id).first().detail

    @Test
    fun theThemeIsPickedInADialog() {
        var theme by mutableStateOf(Theme.SYSTEM)
        compose.setContent {
            ScenicTheme(dark = false) { SettingsScreen(app, theme, onTheme = { theme = it }, onBack = {}) }
        }
        scrollTo("Theme")
        compose.onNodeWithText("Theme").performClick()
        compose.onNodeWithText("Dark").performClick()
        compose.onNodeWithText("Cancel").assertDoesNotExist()
        assertEquals(Theme.DARK, theme)
        compose.onNodeWithText("Theme").performClick()
        compose.onNode(hasText("Dark") and isSelectable()).assertIsSelected()
    }

    @Test
    fun theStorageLimitShowsTheChoiceInForce() {
        compose.setContent { ScenicTheme(dark = false) { SettingsScreen(app, Theme.SYSTEM, onTheme = {}, onBack = {}) } }
        scrollTo("Storage limit")
        compose.onNodeWithText("Storage limit").performClick()
        compose.onNodeWithText("One city").performClick()
        waitFor("One city · about 500 MB")
        compose.onNodeWithText("Storage limit").performClick()
        compose.onNodeWithText("Two cities").performClick()
        waitFor("Two cities · about 1 GB")
    }

    private fun waitFor(text: String) =
        compose.waitUntil(WAIT_MS) { compose.onAllNodes(hasText(text)).fetchSemanticsNodes().isNotEmpty() }
}
