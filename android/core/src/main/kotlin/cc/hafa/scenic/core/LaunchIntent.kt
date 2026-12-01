package cc.hafa.scenic.core

/**
 * Text shared from another app (`EXTRA_TEXT`, with `EXTRA_SUBJECT` as its title).
 * @property text The text.
 * @property subject Its title, if any.
 */
data class SharedText(val text: String, val subject: String?)

/**
 * What a launch hands the app to open: a scenic.hafa.cc link and text shared to it.
 * @property link The link opened, or a shared one.
 * @property shared Text shared that is not a link, to look up.
 */
data class Handed(val link: TripLink?, val shared: SharedText?) {
    /** Reads launches. */
    companion object {
        /**
         * What a launch hands over: the link a view intent opens ([viewUrl]) or a shared one, and
         * other shared text ([sentText], titled [sentSubject]). A launch from Recents
         * ([fromHistory]) repeats the intent that first opened the app, so it hands nothing.
         */
        fun read(viewUrl: String?, sentText: String?, sentSubject: String?, fromHistory: Boolean): Handed =
            if (fromHistory) {
                Handed(null, null)
            } else {
                val sharedLink = sentText?.let(TripLink::parse)
                Handed(
                    viewUrl?.let(TripLink::parse) ?: sharedLink,
                    sentText?.takeIf { sharedLink == null }?.let { SharedText(it, sentSubject) },
                )
            }
    }
}
