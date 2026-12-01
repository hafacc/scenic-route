package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.PlaceRow
import cc.hafa.scenic.core.ffi.RowGlyph

/** The pause in typing before a search runs, as the web's `SEARCH_DEBOUNCE_MS`. */
const val SEARCH_DEBOUNCE_MS = 300L

/** The notice while the region's places load. */
const val LOADING_PLACES = "Still loading this region's places…"

/** The notice when they could not be loaded. */
const val SEARCH_FAILED = "Couldn't load this region's places. Check your connection."

/** The notice for a search that found nothing in [region]. */
fun noMatches(region: Region): String = "No matches in ${region.nameInSentence}."

/** The subway blue a station row's train is drawn in, light then dark, as the web's `SUBWAY_COLOR`. */
const val SUBWAY_BLUE_LIGHT = 0xFF0062CF

/** The dark theme's subway blue. */
const val SUBWAY_BLUE_DARK = 0xFF4D94FF

/**
 * Runs only the last of a burst of values, once [waitMs] pass with no newer one: the search
 * field's debounce, with the clock passed in.
 */
class Debouncer<Value>(private val waitMs: Long = SEARCH_DEBOUNCE_MS) {
    private var pending: Value? = null
    private var offeredAt = 0L

    /** A new value at [nowMs], which replaces any not yet run and restarts the wait. */
    fun offer(value: Value, nowMs: Long) {
        pending = value
        offeredAt = nowMs
    }

    /** Milliseconds until the pending value is due, 0 when it is; null when nothing is pending. */
    fun waitLeft(nowMs: Long): Long? = pending?.let { maxOf(0L, offeredAt + waitMs - nowMs) }

    /** The pending value when its wait is over, taken so it runs once; else null. */
    fun take(nowMs: Long): Value? =
        if (waitLeft(nowMs) == 0L) {
            pending.also { pending = null }
        } else {
            null
        }
}

/** What the search has answered for the field's text. */
sealed interface SearchAnswer {
    /** Nothing typed. */
    data object Idle : SearchAnswer

    /** The region's places are still loading; [fraction] of the file fetched, when known. */
    data class Loading(val fraction: Float?) : SearchAnswer

    /** The region's places could not be loaded. */
    data object Failed : SearchAnswer

    /**
     * The rows for the text.
     * @property rows The rows, best first.
     */
    data class Answered(val rows: List<PlaceRow>) : SearchAnswer
}

/** A row's glyph: the web's `result-glyph.svelte` choices. */
enum class ResultIcon {
    /** A house, for an address. */
    HOUSE,

    /** A train in subway blue, for a station. */
    TRAIN,

    /** A signpost, for a street. */
    SIGNPOST,

    /** A place pin, for anything else. */
    PLACE,
}

/** The glyph for a row's kind. */
fun resultIcon(glyph: RowGlyph): ResultIcon =
    when (glyph) {
        RowGlyph.ADDRESS -> ResultIcon.HOUSE
        RowGlyph.STATION -> ResultIcon.TRAIN
        RowGlyph.STREET -> ResultIcon.SIGNPOST
        RowGlyph.PLACE -> ResultIcon.PLACE
    }

/** One line of the search list. */
sealed interface SearchItem {
    /** "My location", which clears the start. */
    data object MyLocation : SearchItem

    /**
     * A place found, with its glyph.
     * @property row The place.
     * @property icon Its glyph.
     */
    data class Result(val row: PlaceRow, val icon: ResultIcon) : SearchItem
}

/**
 * The search list: its lines, or a notice in their place, with a bar under a loading notice.
 * @property items The lines.
 * @property notice The notice in their place, if any.
 * @property progress The bar's fraction under a loading notice.
 */
data class SearchListView(val items: List<SearchItem>, val notice: String?, val progress: Float? = null) {
    /** The place the IME action picks: the first found, as the web's Enter with no row chosen. */
    val first: PlaceRow? get() = items.firstNotNullOfOrNull { (it as? SearchItem.Result)?.row }
}

/**
 * The search list for an [answer] in [region]; [myLocation] leads with "My location" (the start
 * field, while a usable fix exists), shown even with nothing typed. A notice never shows over rows.
 */
fun searchList(answer: SearchAnswer, region: Region, myLocation: Boolean): SearchListView {
    val lead = if (myLocation) listOf(SearchItem.MyLocation) else emptyList()
    return when (answer) {
        SearchAnswer.Idle -> SearchListView(lead, null)
        is SearchAnswer.Loading -> SearchListView(lead, LOADING_PLACES, answer.fraction)
        SearchAnswer.Failed -> SearchListView(lead, SEARCH_FAILED)
        is SearchAnswer.Answered -> {
            val rows = answer.rows.map { SearchItem.Result(it, resultIcon(it.glyph)) }
            SearchListView(lead + rows, if (rows.isEmpty()) noMatches(region) else null)
        }
    }
}
