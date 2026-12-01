package cc.hafa.scenic.core

/**
 * One region's router, kept until the region changes: entering another region closes it, and one
 * that finishes opening after its region was left is closed at once instead of kept.
 */
class RegionHeld<Held : AutoCloseable> : AutoCloseable {
    /** The region routed in, null before the first and after [close]. */
    var region: String? = null
        private set

    /** The open router, null until one opens in [region]. */
    var held: Held? = null
        private set

    /** Makes [next] the region; true when it changed, after closing the last region's router. */
    fun enter(next: String): Boolean =
        if (next == region) {
            false
        } else {
            release()
            region = next
            true
        }

    /** A router opened for [forRegion]: kept while that is still the region (true), else closed. */
    fun opened(forRegion: String, router: Held): Boolean =
        if (forRegion == region) {
            held?.takeIf { it !== router }?.close()
            held = router
            true
        } else {
            router.close()
            false
        }

    /** Closes the router and forgets the region. */
    override fun close() {
        release()
        region = null
    }

    private fun release() {
        held?.close()
        held = null
    }
}
