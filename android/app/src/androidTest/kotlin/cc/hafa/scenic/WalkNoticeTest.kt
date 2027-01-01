package cc.hafa.scenic

import android.Manifest
import android.accessibilityservice.AccessibilityService
import android.app.ActivityManager
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationManager
import android.location.provider.ProviderProperties
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.Settings
import android.view.accessibility.AccessibilityNodeInfo
import androidx.activity.ComponentActivity
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.core.content.edit
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import cc.hafa.scenic.core.Movement
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

private const val WAIT_MS = 15_000L
private const val STEP_MS = 500L
private const val SETTLE_MS = 2000L
private const val BUTTON = "Show a notification while walking"
private const val PERMISSION = Manifest.permission.POST_NOTIFICATIONS

/**
 * "Show a notification while walking" and the notice it is for. In order of name, since taking the
 * permission back, once the last test has it, would end the app.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class WalkNoticeTest {
    @get:Rule
    val permissions: GrantPermissionRule = GrantPermissionRule.grant(
        Manifest.permission.ACCESS_FINE_LOCATION,
        Manifest.permission.ACCESS_COARSE_LOCATION,
        Manifest.permission.ACCESS_BACKGROUND_LOCATION,
        Manifest.permission.ACTIVITY_RECOGNITION,
    )

    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private val app get() = compose.activity.application as ScenicApplication
    private val locations get() = app.getSystemService(LocationManager::class.java)
    private val automation = InstrumentationRegistry.getInstrumentation().uiAutomation

    @Before
    fun show() {
        val denied = app.checkSelfPermission(PERMISSION) == PackageManager.PERMISSION_DENIED
        assumeTrue(denied && app.walkPermissions.access().playServices)
        assumeTrue(app.walkMemory.count.value == 0 && app.walkMemory.waiting.value == 0)
        shell("appops set ${app.packageName} android:mock_location allow")
        locations.addTestProvider(LocationManager.FUSED_PROVIDER, ProviderProperties.Builder().build())
        locations.setTestProviderEnabled(LocationManager.FUSED_PROVIDER, true)
        app.getSharedPreferences("walks", Context.MODE_PRIVATE).edit(commit = true) { remove(NOTIFICATIONS_ANSWERED) }
        app.walkMemory.turn(true)
        compose.setContent {
            val history = rememberHistory(app)
            LazyColumn { historyItems(history, app.walkMemory) }
        }
    }

    @After
    fun switchOff() {
        if (!app.walkMemory.on.value) return
        app.walkMemory.turn(false)
        locations.removeTestProvider(LocationManager.FUSED_PROVIDER)
        app.walkMemory.forget {}
        shell("appops set ${app.packageName} android:mock_location default")
    }

    @Test
    fun aPromptClosedOnceChangesNothingAndTwiceOpensTheAppsPage() {
        prompt()
        back()
        assertNoPage()
        prompt()
        automation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
        assertPage()
    }

    @Test
    fun afterTheLastRefusalItOpensTheAppsPage() {
        try {
            repeat(2) {
                prompt()
                press { "permission_deny" in it.viewIdResourceName.orEmpty() }
                waitUntil("the settings are back") { inFront() }
                compose.onNodeWithText(BUTTON).assertIsDisplayed()
            }
            compose.onNodeWithText(BUTTON).performClick()
            assertPage()
        } finally {
            shell("pm clear-permission-flags ${app.packageName} $PERMISSION user-set user-fixed")
        }
    }

    @Test
    fun notificationsTurnedOffBeforeAnyAnswerReachTheAppsPageByTheSecondTap() {
        shell("pm set-permission-flags ${app.packageName} $PERMISSION user-set user-fixed")
        try {
            compose.onNodeWithText(BUTTON).performClick()
            assertNoPage()
            compose.onNodeWithText(BUTTON).performClick()
            assertPage()
        } finally {
            shell("pm clear-permission-flags ${app.packageName} $PERMISSION user-set user-fixed")
        }
    }

    @Test
    fun nothingIsOfferedWithTrackingOff() {
        compose.onNodeWithText(BUTTON).assertIsDisplayed()
        compose.runOnUiThread { app.walkMemory.turn(false) }
        compose.onNodeWithText(BUTTON).assertDoesNotExist()
        compose.runOnUiThread { app.walkMemory.turn(true) }
    }

    @Test
    fun onceAllowedItGoesUntilTheChannelIsBlocked() {
        val notices = app.getSystemService(NotificationManager::class.java)
        step(0)
        app.walkRecorder.moved(Movement.WALKING, SystemClock.elapsedRealtime())
        var steps = 0
        waitUntil("a fix is remembered") {
            steps += 1
            step(steps)
            app.walkMemory.waiting.value > 0
        }
        assertTrue(serviceInForeground())
        assertEquals(0, notices.activeNotifications.size)

        prompt()
        press { it.viewIdResourceName?.endsWith("permission_allow_button") == true }
        waitUntil("the settings are back") { inFront() }
        compose.onNodeWithText(BUTTON).assertDoesNotExist()
        app.walkRecorder.stop()
        waitUntil("the walk ends") { !serviceInForeground() }
        app.walkRecorder.moved(Movement.WALKING, SystemClock.elapsedRealtime())
        waitUntil("the notice shows") {
            notices.activeNotifications.any { it.notification.channelId == RECORD_CHANNEL }
        }

        compose.runOnUiThread { compose.activity.startActivity(channelPage()) }
        switchChannel(on = false)
        compose.onNodeWithText(BUTTON).assertIsDisplayed().performClick()
        switchChannel(on = true)
        compose.onNodeWithText(BUTTON).assertDoesNotExist()
    }

    private fun channelPage() =
        Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS)
            .putExtra(Settings.EXTRA_APP_PACKAGE, app.packageName)
            .putExtra(Settings.EXTRA_CHANNEL_ID, RECORD_CHANNEL)

    // Taps the switch on the channel's page, which leaves it [on] or not, and comes back.
    private fun switchChannel(on: Boolean) {
        waitUntil("the channel's page") { "com.android.settings/.SubSettings" in front() }
        // The app's own switch is still on the screen as the page comes up.
        press { it.isCheckable && it.packageName == "com.android.settings" }
        waitUntil("the channel is ${if (on) "on" else "off"}") {
            (recordChannel(app).importance != NotificationManager.IMPORTANCE_NONE) == on
        }
        back()
    }

    private fun assertNoPage() {
        // Long enough for a page wrongly opened to come up.
        SystemClock.sleep(SETTLE_MS)
        assertTrue(front(), inFront())
        compose.onNodeWithText(BUTTON).assertIsDisplayed()
    }

    private fun assertPage() {
        waitUntil("the app's notification page") { "AppNotificationSettings" in front() }
        back()
        compose.onNodeWithText(BUTTON).assertIsDisplayed()
    }

    // Taps the button, which brings up Android's prompt.
    private fun prompt() {
        compose.onNodeWithText(BUTTON).performClick()
        waitUntil("the permission dialog") {
            "GrantPermissionsActivity" in front() &&
                automation.rootInActiveWindow?.packageName?.endsWith("permissioncontroller") == true
        }
    }

    private fun back() {
        automation.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
        waitUntil("the settings are back") { inFront() }
    }

    // The activity on top, as the system names it; none between two.
    private fun front() =
        shell("dumpsys activity activities").lines().firstOrNull { "topResumedActivity" in it }.orEmpty()

    private fun inFront() = ComponentActivity::class.java.name in front()

    // Taps the first thing on the screen that is [wanted], or that holds it.
    private fun press(wanted: (AccessibilityNodeInfo) -> Boolean) {
        waitUntil("something to press") {
            var node = automation.rootInActiveWindow?.let { find(it, wanted) }
            while (node != null && !node.isClickable) node = node.parent
            node?.performAction(AccessibilityNodeInfo.ACTION_CLICK) == true
        }
    }

    private fun find(node: AccessibilityNodeInfo, wanted: (AccessibilityNodeInfo) -> Boolean): AccessibilityNodeInfo? =
        if (wanted(node)) {
            node
        } else {
            (0 until node.childCount).firstNotNullOfOrNull { index -> node.getChild(index)?.let { find(it, wanted) } }
        }

    // Moves the phone up a New York City street.
    private fun step(count: Int) {
        locations.setTestProviderLocation(
            LocationManager.FUSED_PROVIDER,
            Location(LocationManager.FUSED_PROVIDER).apply {
                latitude = 40.7308 + count * 0.00001
                longitude = -73.9973
                accuracy = 5f
                time = System.currentTimeMillis()
                elapsedRealtimeNanos = SystemClock.elapsedRealtimeNanos()
            },
        )
    }

    @Suppress("DEPRECATION") // still lists the app's own services
    private fun serviceInForeground(): Boolean {
        val manager = app.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        return manager.getRunningServices(Int.MAX_VALUE)
            .any { it.service.className == WalkService::class.java.name && it.foreground }
    }

    private fun waitUntil(what: String, done: () -> Boolean) {
        val end = SystemClock.elapsedRealtime() + WAIT_MS
        while (!done()) {
            assertTrue("timed out before $what", SystemClock.elapsedRealtime() < end)
            SystemClock.sleep(STEP_MS)
        }
    }

    private fun shell(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(automation.executeShellCommand(command)).use {
            it.readBytes().decodeToString()
        }
}
