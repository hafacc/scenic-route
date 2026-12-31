package cc.hafa.scenic.core

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertNull

private val repository = File(System.getProperty("scenic.repository"))

/** The lens key's names and swatches read from the shared overlay list. */
class LayerKeysTest {
    private val keys = LayerKeys.parse(repository.resolve("shared/fixtures/overlays.json").readText())
    private val lenses = Lenses.parse(
        repository.resolve("shared/fixtures/lenses.json").readText(),
        repository.resolve("shared/fixtures/factors.json").readText(),
    )

    @Test
    fun everyLayerALensShowsHasAnEntry() {
        for (id in lenses.layers) assertNotNull(keys.entry(id), id)
        assertNull(keys.entry("canopy"))
    }

    @Test
    fun theSubwayIsNamedPerRegion() {
        val subway = keys.entry("subway")!!
        assertEquals(
            listOf("Subway", "Muni & BART", "MetroLink", "SEPTA & PATCO"),
            listOf("nyc", "sf", "stl", "phl").map(subway::label),
        )
        assertEquals("Tree cover", keys.entry("treecover")!!.label("sf"))
    }

    @Test
    fun colorsAreRead() {
        assertEquals("#d98f75", keys.entry("historic")!!.swatch!!.of(dark = true))
        assertEquals("#9c3a11", keys.entry("historic")!!.swatch!!.of(dark = false))
        assertNull(keys.entry("genus")!!.swatch)
        assertEquals(0xFF4DADA0.toInt(), cssColor("rgb(77 173 160)"))
        assertEquals(0xFF0D9488.toInt(), cssColor("#0d9488"))
        assertEquals(0x80141414.toInt(), cssColor("rgba(20, 20, 20, 0.5)"))
        assertNull(cssColor("teal"))
    }
}
