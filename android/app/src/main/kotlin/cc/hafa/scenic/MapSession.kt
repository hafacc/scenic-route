package cc.hafa.scenic

import androidx.compose.runtime.Composable
import androidx.compose.runtime.ProvidableCompositionLocal
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.lifecycle.ViewModel
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel

/**
 * The map screen's state that outlives its activity: the trip, the camera and region, the
 * location feed and the lens choices, kept across a rotation or a window resize. A link opened
 * while the app runs starts a new one.
 */
class MapSession {
    /** Runs the session's own work (names, shared text) on the main thread, until [close]. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    /** The share link of the view on screen, kept in the saved state so a stopped process reopens on it. */
    var view: (() -> String)? = null

    private val kept = mutableMapOf<String, Any>()
    private val done = mutableSetOf<String>()

    /** The value kept under [key], made by [make] the first time. */
    @Suppress("UNCHECKED_CAST") // each key is only ever made by one call site
    fun <T : Any> keep(key: String, make: () -> T): T = kept.getOrPut(key, make) as T

    /** True the first time it is asked for [key] in this session, so one-time work is not redone. */
    fun once(key: String): Boolean = done.add(key)

    /** Stops the session's work. */
    fun close() {
        scope.cancel()
        kept.values.filterIsInstance<AutoCloseable>().forEach(AutoCloseable::close)
    }
}

/** Holds the activity's [MapSession] across configuration changes. */
class SessionHolder : ViewModel() {
    /** The session in force, null before the first and after a link replaced it. */
    var session: MapSession? = null

    /** Whether a link replaced the session, so the activity made next ignores the saved view. */
    var replaced = false

    /** Ends the session for a link opened while the app runs: the next activity starts a new one from it. */
    fun replace() {
        session?.close()
        session = null
        replaced = true
    }

    override fun onCleared() {
        session?.close()
        session = null
    }
}

/** The session the map screen keeps its state in. */
val LocalSession: ProvidableCompositionLocal<MapSession> = staticCompositionLocalOf { MapSession() }

/** Like `remember`, but kept in the session, so it survives the activity being made again. */
@Composable
fun <T : Any> retain(key: String, make: () -> T): T {
    val session = LocalSession.current
    return remember(session) { session.keep(key, make) }
}
