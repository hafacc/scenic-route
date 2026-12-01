package cc.hafa.scenic

import android.content.Intent
import android.graphics.Color
import android.os.Bundle
import android.view.ViewTreeObserver
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.core.net.toUri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import cc.hafa.scenic.core.TripLink
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val HOUR_MS = 60L * 60 * 1000

// The saved state's share link of the view on screen.
private const val VIEW_KEY = "view"

// How long Settings and About take to come and go over the map, and the share of the width they slide.
private const val FADE_IN_MS = 200
private const val FADE_OUT_MS = 150
private const val SLIDE_MS = 300
private const val SLIDE_SHARE = 6

/** What fills the screen: the map, or a full-screen destination over it. */
enum class Screen {
    /** The map with its controls. */
    MAP,

    /** Settings. */
    SETTINGS,

    /** About over the map. */
    ABOUT,
}

/** The app's one activity: the map, with Settings or About over it when open. */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val app = application as ScenicApplication
        val holder = ViewModelProvider(this)[SessionHolder::class.java]
        // After the process was stopped in the background, the view comes back as its share link would open it.
        val restored = savedInstanceState?.getString(VIEW_KEY)
            ?.takeIf { holder.session == null && !holder.replaced }
            ?.let(TripLink::parse)
        holder.replaced = false
        val asked = LaunchOptions.from(intent, applicationInfo)
        val launch = restored?.let { asked.copy(link = it, query = null, shared = null) } ?: asked
        app.offline = launch.offline
        launch.pointerFile?.let(app::usePointerFile)
        // The store opens off the main thread; the launch screen stays until it has.
        var opened = false
        val root = window.decorView
        root.viewTreeObserver.addOnPreDrawListener(object : ViewTreeObserver.OnPreDrawListener {
            override fun onPreDraw(): Boolean {
                if (opened) root.viewTreeObserver.removeOnPreDrawListener(this)
                return opened
            }
        })
        lifecycleScope.launch {
            withContext(Dispatchers.IO) { app.start() }
            app.startMap()
            // A rotation makes the activity again; the debug download starts with the launch only.
            launch.download?.takeIf { savedInstanceState == null }?.let { region ->
                lifecycleScope.launch(Dispatchers.IO) { Downloads.start(app, region, wifiOnly = false, update = false) }
            }
            show(app, launch, holder)
            opened = true
        }
    }

    private fun show(app: ScenicApplication, launch: LaunchOptions, holder: SessionHolder) {
        // A pinned time is read in the region opened on, a link's included.
        val opened = (launch.region ?: launch.link.city)?.let(app.regions::region)
        val zone = (opened ?: app.regions.cities.first()).timeZone
        val pinned = launch.epochMs(zone)
        launch.wind?.let { app.overlays.setWindOverride(it.fromDeg, it.speed) }
        if (launch.bench) OverlayBench.run(app.overlays, app.tileRatio)
        val session = holder.session ?: MapSession().also { holder.session = it }
        setContent {
            var theme by remember {
                mutableStateOf(launch.dark?.let { if (it) Theme.DARK else Theme.LIGHT } ?: app.themeStore.load())
            }
            val dark = theme.dark(isSystemInDarkTheme())
            // The status bar's icons follow the theme chosen, not the system's.
            LaunchedEffect(dark) {
                val bars = if (dark) {
                    SystemBarStyle.dark(Color.TRANSPARENT)
                } else {
                    SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
                }
                enableEdgeToEdge(bars, bars)
            }
            var screen by rememberSaveable { mutableStateOf(launch.screen) }
            var aboutRegion by rememberSaveable { mutableStateOf(opened?.id ?: app.regions.cities.first().id) }
            val epochMs = rememberClock(pinned)
            ScenicTheme(dark) {
                Box {
                    CompositionLocalProvider(LocalSession provides session) {
                        MapScreen(
                            app,
                            launch,
                            MapLook(dark, epochMs, theme),
                            ScreenActions(
                                onTheme = {
                                    theme = it
                                    app.themeStore.save(it)
                                },
                                onSettings = { screen = Screen.SETTINGS },
                                onAbout = {
                                    aboutRegion = it.id
                                    screen = Screen.ABOUT
                                },
                                onShare = ::share,
                                onLink = ::openLink,
                            ),
                            covered = screen != Screen.MAP,
                        )
                    }
                    Over(app, screen, aboutRegion) { screen = Screen.MAP }
                }
            }
        }
    }

    // A link or shared text arriving while the app runs replaces the view, as opening it fresh would.
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        if (intent.action == Intent.ACTION_VIEW || intent.action == Intent.ACTION_SEND) {
            setIntent(intent)
            replaceView()
        }
    }

    // The next activity opens on the intent alone: a new session, not the one on screen.
    private fun replaceView() {
        ViewModelProvider(this)[SessionHolder::class.java].replace()
        recreate()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        ViewModelProvider(this)[SessionHolder::class.java].session?.view?.invoke()?.let {
            outState.putString(VIEW_KEY, it)
        }
    }

    // The system share sheet with the link; its Copy is the web's "Link copied".
    private fun share(link: String) {
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, link)
        startActivity(Intent.createChooser(send, null))
    }

    // A link pasted into a search field opens as a tapped one would; the launch's debug options stay.
    private fun openLink(link: String) {
        setIntent(Intent(intent).setAction(Intent.ACTION_VIEW).setData(link.toUri()).apply { removeExtra("link") })
        replaceView()
    }

    override fun onStart() {
        super.onStart()
        // The pointers are re-read at launch and on each return to the front, at most hourly; the
        // fixes queued while the app was away are matched.
        val app = application as ScenicApplication
        lifecycleScope.launch(Dispatchers.IO) {
            app.refresh()
            app.walkMemory.front()
        }
    }

    override fun onResume() {
        super.onResume()
        (application as ScenicApplication).walkMemory.seen(inFront = true)
    }

    override fun onPause() {
        (application as ScenicApplication).walkMemory.seen(inFront = false)
        super.onPause()
    }
}

// Settings or About over the map, or nothing; each slides in from the end and back out.
@Composable
private fun Over(app: ScenicApplication, screen: Screen, aboutRegion: String, onClose: () -> Unit) {
    AnimatedContent(
        screen,
        Modifier.fillMaxSize(),
        transitionSpec = {
            val change = if (targetState == Screen.MAP) {
                EnterTransition.None togetherWith
                    fadeOut(tween(FADE_OUT_MS)) + slideOutHorizontally(tween(SLIDE_MS)) { it / SLIDE_SHARE }
            } else {
                fadeIn(tween(FADE_IN_MS)) + slideInHorizontally(tween(SLIDE_MS)) { it / SLIDE_SHARE } togetherWith
                    fadeOut(tween(FADE_OUT_MS))
            }
            change using null
        },
        label = "screen",
    ) { shown ->
        when (shown) {
            Screen.SETTINGS -> SettingsScreen(app, onClose)
            Screen.ABOUT -> AboutScreen(app, app.regions.region(aboutRegion), onClose)
            Screen.MAP -> Unit
        }
    }
}

// The instant the map draws: the pinned one, or the clock read again in the foreground and as each hour turns.
@Composable
private fun rememberClock(pinned: Long?): Long {
    var epochMs by remember { mutableLongStateOf(pinned ?: System.currentTimeMillis()) }
    if (pinned == null) {
        val lifecycle = LocalLifecycleOwner.current.lifecycle
        LaunchedEffect(lifecycle) {
            lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
                while (true) {
                    val now = System.currentTimeMillis()
                    epochMs = now
                    delay(HOUR_MS - now % HOUR_MS)
                }
            }
        }
    }
    return epochMs
}
