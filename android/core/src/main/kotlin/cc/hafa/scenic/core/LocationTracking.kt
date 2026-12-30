package cc.hafa.scenic.core

/** How closely the location is tracked, from none to a walk that goes on behind the lock screen. */
enum class Tracking {
    /** No updates. */
    OFF,

    /** A fix now and then at low power, for the dot while the map sits idle. */
    IDLE,

    /** A precise fix each second the walker has moved, while the map follows them. */
    PRECISE,

    /** Precise fixes that go on with the screen locked or the app in the background. */
    WALK,
}

/**
 * What the app asks of the location.
 * @property permitted Whether the location may be read and is on.
 * @property shown Whether the map is on screen, the app in front with nothing over it.
 * @property following Whether the map follows the location.
 * @property walking Whether a card is chosen, so its directions are open.
 * @property remembering Whether "Remember where I walk" is on, which wants precise fixes.
 */
data class TrackingInputs(
    val permitted: Boolean,
    val shown: Boolean,
    val following: Boolean,
    val walking: Boolean,
    val remembering: Boolean = false,
) {
    /**
     * The tracking these call for: open directions keep it going anywhere, else only the map on
     * screen, precise while it follows or walks are remembered (the web's high accuracy).
     */
    val tracking: Tracking
        get() = when {
            !permitted -> Tracking.OFF
            walking -> Tracking.WALK
            !shown -> Tracking.OFF
            following || remembering -> Tracking.PRECISE
            else -> Tracking.IDLE
        }
}

/**
 * Whether the walk's foreground service should run: through a walk, but started only while the
 * app is [inFront], as Android allows for while-in-use location.
 */
fun servesWalk(tracking: Tracking, inFront: Boolean, serving: Boolean): Boolean =
    tracking == Tracking.WALK && (inFront || serving)
