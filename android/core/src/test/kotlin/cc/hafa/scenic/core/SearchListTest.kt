package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.PlaceRow
import cc.hafa.scenic.core.ffi.RowGlyph
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test
import java.io.File

class SearchListTest {
    private val regions =
        Regions.parse(File(System.getProperty("scenic.repository"), "shared/fixtures/cities.json").readText())
    private val nyc = regions.region("nyc")!!
    private val stl = regions.region("stl")!!
    private val station =
        PlaceRow("14 St-Union Sq (4/5/6/L…) — subway station", RowGlyph.STATION, 40.73, -73.99, null)
    private val door = PlaceRow("33 Union Square W, Manhattan", RowGlyph.ADDRESS, 40.73, -73.99, true)

    @Test
    fun onlyTheLastOfABurstRunsAfterThePause() {
        val debounce = Debouncer<String>()
        assertNull(debounce.waitLeft(0))
        debounce.offer("u", 0)
        debounce.offer("un", 100)
        assertEquals(100L, debounce.waitLeft(300))
        assertNull(debounce.take(399))
        assertEquals("un", debounce.take(400))
        // Taken once.
        assertNull(debounce.take(500))
        assertEquals(300L, SEARCH_DEBOUNCE_MS)
    }

    @Test
    fun eachKindHasTheWebsGlyph() {
        assertEquals(ResultIcon.HOUSE, resultIcon(RowGlyph.ADDRESS))
        assertEquals(ResultIcon.TRAIN, resultIcon(RowGlyph.STATION))
        assertEquals(ResultIcon.SIGNPOST, resultIcon(RowGlyph.STREET))
        assertEquals(ResultIcon.PLACE, resultIcon(RowGlyph.PLACE))
    }

    @Test
    fun rowsKeepTheirOrderAndTextUnderMyLocation() {
        val list = searchList(SearchAnswer.Answered(listOf(station, door)), nyc, myLocation = true)
        assertEquals(
            listOf(
                SearchItem.MyLocation,
                SearchItem.Result(station, ResultIcon.TRAIN),
                SearchItem.Result(door, ResultIcon.HOUSE),
            ),
            list.items,
        )
        assertNull(list.notice)
        assertEquals(station, list.first)
    }

    @Test
    fun aNoticeStandsInForRowsButNotForMyLocation() {
        assertEquals("No matches in St. Louis.", searchList(SearchAnswer.Answered(emptyList()), stl, false).notice)
        val sf = regions.region("sf")!!
        assertEquals("No matches in the Bay Area.", searchList(SearchAnswer.Answered(emptyList()), sf, false).notice)
        val loading = searchList(SearchAnswer.Loading(0.5f), nyc, myLocation = true)
        assertEquals("Still loading this region's places…", loading.notice)
        assertEquals(0.5f, loading.progress)
        assertEquals(listOf(SearchItem.MyLocation), loading.items)
        assertEquals(
            "Couldn't load this region's places. Check your connection.",
            searchList(SearchAnswer.Failed, nyc, false).notice,
        )
        val idle = searchList(SearchAnswer.Idle, nyc, myLocation = true)
        assertEquals(listOf(SearchItem.MyLocation), idle.items)
        assertNull(idle.notice)
        assertNull(idle.first)
        assertEquals(emptyList<SearchItem>(), searchList(SearchAnswer.Idle, nyc, false).items)
    }
}
