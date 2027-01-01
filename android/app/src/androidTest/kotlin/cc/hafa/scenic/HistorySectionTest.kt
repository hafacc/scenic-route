package cc.hafa.scenic

import android.Manifest
import android.location.Location
import androidx.activity.ComponentActivity
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import org.junit.After
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

private const val WAIT_MS = 10_000L

/**
 * The History section and the start of the switch's flow, on a phone where the location is allowed
 * but physical activity and "Allow all the time" are not yet.
 */
@RunWith(AndroidJUnit4::class)
class HistorySectionTest {
    @get:Rule
    val permissions: GrantPermissionRule = GrantPermissionRule.grant(
        Manifest.permission.ACCESS_FINE_LOCATION,
        Manifest.permission.ACCESS_COARSE_LOCATION,
    )

    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private lateinit var app: ScenicApplication

    @Before
    fun show() {
        app = compose.activity.application as ScenicApplication
        app.walkMemory.turn(false)
        compose.setContent {
            val history = rememberHistory(app)
            LazyColumn { historyItems(history, app.walkMemory) }
            HistoryDisclosure(history)
            ForgetQuestion(history)
        }
    }

    @After
    fun switchOff() {
        app.walkMemory.turn(false)
    }

    @Test
    fun withNothingRememberedForgetIsOff() {
        assumeTrue(app.walkMemory.count.value == 0 && app.walkMemory.waiting.value == 0)
        compose.onNodeWithText("Remember where I walk").assertIsDisplayed()
        compose.onNodeWithText("Nothing remembered yet").assertIsDisplayed()
        compose.onNodeWithText("Forget my walks").assertIsNotEnabled()
    }

    @Test
    fun theDisclosureComesBeforeTheAsksAndNotNowLeavesTheAppOpenOnly() {
        val access = app.walkPermissions.access()
        assumeTrue(access.playServices && !access.activity && !access.background)
        compose.onNodeWithText("Remember where I walk").performClick()
        compose.onNodeWithText("Remember walks with the app closed?").assertIsDisplayed()
        compose.onNodeWithText("Next, allow physical activity, then choose", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Not now").performClick()
        compose.onNodeWithText("Remember walks with the app closed?").assertDoesNotExist()
        compose.onNodeWithText("Remembering only while the app is\u00A0open.").assertIsDisplayed()
        compose.onNodeWithText("Allow all the time").assertIsDisplayed()
        compose.onNodeWithText("Show a notification while walking").assertDoesNotExist()
    }

    @Test
    fun forgettingAsksFirstAndCancelKeepsTheWalks() {
        assumeTrue(app.walkMemory.count.value == 0)
        app.walkMemory.turn(true)
        app.walkMemory.log(
            Location("test").apply {
                latitude = 40.7308
                longitude = -73.9973
                accuracy = 5f
                time = System.currentTimeMillis()
            },
            settle = false,
        )
        compose.waitUntil(WAIT_MS) { app.walkMemory.waiting.value > 0 }
        compose.onNodeWithText("Forget my walks").performClick()
        compose.onNodeWithText("Forget your walk history?").assertIsDisplayed()
        compose.onNodeWithText("This erases every street remembered on this device. It can't be undone.")
            .assertIsDisplayed()
        compose.onNodeWithText("Cancel").performClick()
        compose.onNodeWithText("Forget your walk history?").assertDoesNotExist()
        assertTrue(app.walkMemory.waiting.value > 0)

        compose.onNodeWithText("Forget my walks").performClick()
        compose.onNodeWithText("Forget").performClick()
        compose.waitUntil(WAIT_MS) { app.walkMemory.waiting.value == 0 }
        compose.onNodeWithText("Forget your walk history?").assertDoesNotExist()
        compose.onNodeWithText("Forget my walks").assertIsNotEnabled()
    }
}
