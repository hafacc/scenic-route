package cc.hafa.scenic

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import cc.hafa.scenic.core.DROPPED_PIN
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Place
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.SharedText
import cc.hafa.scenic.core.TripEnd
import cc.hafa.scenic.core.TripEndpoints
import cc.hafa.scenic.core.relabeled
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** Which field a search or a map pick is for: the idle sheet's, the start or the destination. */
enum class Field {
    /** The idle sheet's field. */
    SEARCH,

    /** The start. */
    START,

    /** The destination. */
    DEST,
}

/** What the sheet shows, which decides its heights. */
enum class SheetMode {
    /** The idle field alone. */
    IDLE,

    /** A found place and "Get directions". */
    FOUND,

    /** The start and destination fields. */
    ROUTING,

    /** A pick button is armed: the hint, with the map clear. */
    ARMED,
}

/**
 * The trip the sheet edits: its [endpoints], the search [pin], the armed pick button and the open
 * search view, with the web's rules for each change. Names come from the reverse lookup and land
 * only on the point they were asked for.
 */
// One action per thing the reader can do to a trip, each a few lines; split up they'd share every field.
@Suppress("TooManyFunctions")
@Stable
class TripState(private val places: PlaceSearches, private val scope: CoroutineScope, initialRegion: Region) {
    /** The start and destination. */
    var endpoints by mutableStateOf(TripEndpoints())
        private set

    /** The found place, which is not a destination until "Get directions". */
    var pin by mutableStateOf<Place?>(null)
        private set

    /** The field whose pick button waits for a map tap. */
    var armed by mutableStateOf<Field?>(null)
        private set

    /** The field whose search view is open. */
    var searching by mutableStateOf<Field?>(null)
        private set

    /** The text the search view opens with. */
    var searchText by mutableStateOf("")
        private set

    /** The active region, whose index names points. */
    var region: Region = initialRegion

    // Shared text not yet resolved, looked up again in each region entered until it is.
    private var shared: SharedText? = null
    private var sharedLookup: Job? = null
    private var sharedCenter: (Region) -> GeoPoint = Region::center

    /** The fix inside the active region, which is the start until one is named or pinned. */
    var live: GeoPoint? = null
        set(value) {
            field = value
            change(endpoints)
        }

    /** What the sheet shows. */
    val mode: SheetMode
        get() = when {
            armed != null -> SheetMode.ARMED
            endpoints.routing -> SheetMode.ROUTING
            pin != null -> SheetMode.FOUND
            else -> SheetMode.IDLE
        }

    /** The text a field shows: the found place, the start's name or "My location", the destination's. */
    fun text(field: Field, hasFix: Boolean): String? =
        when (field) {
            Field.SEARCH -> pin?.label
            Field.START -> endpoints.startText(hasFix)
            Field.DEST -> endpoints.dest?.label
        }

    /** Opens the search view for [field] with [text], or the field's own name. */
    fun openSearch(field: Field, text: String? = null) {
        armed = null
        searchText = text ?: when (field) {
            Field.SEARCH -> pin?.label
            Field.START -> endpoints.manualStart?.label
            Field.DEST -> endpoints.dest?.label
        }.orEmpty()
        searching = field
    }

    /** Keeps what is typed in the open search view, so the view made again after a rotation shows it. */
    fun type(text: String) {
        searchText = text
    }

    /** Closes the search view, dropping what was typed. */
    fun closeSearch() {
        searching = null
    }

    /** A row picked in the search view for [field]; true when it found a place to show on the map. */
    fun pick(field: Field, place: Place): Boolean {
        searching = null
        armed = null
        when (field) {
            Field.SEARCH -> pin = place
            Field.START -> change(endpoints.withStart(place))
            Field.DEST -> destChosen(endpoints.withDest(place))
        }
        return field == Field.SEARCH
    }

    /** "My location" in the start's list: the fix is the start again. */
    fun useMyLocation() {
        searching = null
        clear(Field.START)
    }

    /** A field's clear button. */
    fun clear(field: Field) {
        if (armed == field) armed = null
        when (field) {
            Field.SEARCH -> pin = null
            Field.START -> change(endpoints.clearStart())
            Field.DEST -> destChosen(endpoints.clearDest())
        }
    }

    /** A pick button: arms it, or disarms it when pressed again. */
    fun arm(field: Field) {
        armed = if (armed == field) null else field
    }

    /** Disarms the pick button. */
    fun disarm() {
        armed = null
    }

    /** A map tap while a pick button is armed: drops the search pin or sets that end; false when none is. */
    fun tap(point: GeoPoint): Boolean {
        val field = armed
        return if (field == null) {
            false
        } else {
            armed = null
            place(field, point)
            true
        }
    }

    /** A marker let go at [point]; the moved end or pin is named again. */
    fun drop(kind: MarkerKind, point: GeoPoint) {
        place(
            when (kind) {
                MarkerKind.START -> Field.START
                MarkerKind.DEST -> Field.DEST
                MarkerKind.PIN -> Field.SEARCH
            },
            point,
        )
    }

    /** "Get directions": the found place becomes the destination and the pin goes. */
    fun directions() {
        val found = pin ?: return
        pin = null
        destChosen(endpoints.withDest(found))
    }

    /** Swaps start and destination. */
    fun swap() {
        armed = null
        destChosen(endpoints.swap())
    }

    /** The web's X: the trip and its pick go, and shared text still being looked up with them. */
    fun close() {
        forgetShared()
        closeTrip()
    }

    private fun closeTrip() {
        armed = null
        change(endpoints.close())
    }

    /**
     * A region change: a trip with an end there is closed (an open card with neither stays, as
     * the web's), the found place goes, and shared text still unresolved is looked up again here.
     */
    fun leave(next: Region) {
        region = next
        pin = null
        armed = null
        if (endpoints.manualStart != null || endpoints.dest != null) closeTrip()
        lookUpShared()
    }

    // A point set by tap, drop or link: "Dropped pin" at once, then its name.
    private fun place(field: Field, point: GeoPoint) {
        val place = Place(point, DROPPED_PIN)
        when (field) {
            Field.SEARCH -> pin = place
            Field.START -> change(endpoints.withStart(place))
            Field.DEST -> destChosen(endpoints.withDest(place))
        }
        name(field, point)
    }

    /**
     * Text shared from another app or a link's `q=`: an exact door at the top is routed to at
     * once; otherwise routing opens and the destination's search shows the first reading's rows.
     * Until a lookup answers or a destination is chosen, each region entered looks it up again,
     * ranked from [center] of that region.
     */
    fun openShared(text: SharedText, center: (Region) -> GeoPoint) {
        shared = text
        sharedCenter = center
        lookUpShared()
    }

    private fun lookUpShared() {
        val asked = shared ?: return
        sharedLookup?.cancel()
        val inRegion = region
        sharedLookup = scope.launch {
            val found = places.resolveShared(inRegion.id, asked.text, asked.subject, sharedCenter(inRegion))
            val exact = found?.exact
            if (found != null) shared = null
            if (exact != null) {
                if (searching == Field.DEST) searching = null
                change(endpoints.withDest(Place(GeoPoint(exact.lat, exact.lng), exact.text)))
            } else {
                change(endpoints.openRouting())
                openSearch(Field.DEST, found?.query ?: found?.text ?: asked.text)
            }
        }
    }

    // The reader set the destination: shared text still being looked up no longer overwrites it.
    private fun destChosen(next: TripEndpoints) {
        forgetShared()
        change(next)
    }

    private fun forgetShared() {
        shared = null
        sharedLookup?.cancel()
    }

    /** A link's places, set as taps would set them. */
    fun applyLink(from: GeoPoint?, pin: GeoPoint?, to: GeoPoint?) {
        from?.let { place(Field.START, it) }
        pin?.let { place(Field.SEARCH, it) }
        to?.let { place(Field.DEST, it) }
    }

    private fun change(next: TripEndpoints) {
        val settled = next.settle(live)
        endpoints = settled.endpoints
        settled.pinned?.let { name(Field.START, it) }
    }

    private fun name(field: Field, point: GeoPoint) {
        val regionId = region.id
        scope.launch {
            val label = places.reverseLabel(regionId, point) ?: return@launch
            when (field) {
                Field.SEARCH -> pin = pin.relabeled(point, label)
                Field.START -> endpoints = endpoints.relabel(TripEnd.START, point, label)
                Field.DEST -> endpoints = endpoints.relabel(TripEnd.DEST, point, label)
            }
        }
    }
}
