package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull
import kotlin.test.assertTrue

private val repository = File(System.getProperty("scenic.repository"))

private fun style(theme: String) = BasemapStyle.parse(repository.resolve("shared/basemap/$theme.json").readText())

/** What the app reads off the shared styles: theme flips, sources and their layers. */
class BasemapStyleTest {
    private val light = style("light")
    private val dark = style("dark")

    private fun paints(style: BasemapStyle): Map<String, JsonObject> =
        style.json.getValue("layers").let { layers ->
            (layers as kotlinx.serialization.json.JsonArray).associate {
                it.jsonObject.getValue("id").jsonPrimitive.content to
                    (it.jsonObject["paint"]?.jsonObject ?: JsonObject(emptyMap()))
            }
        }

    @Test
    fun paintChangesTurnOneThemeIntoTheOther() {
        val changes = light.paintChanges(dark)
        assertTrue(changes.isNotEmpty())
        val flipped = paints(light).mapValues { it.value.toMutableMap() }
        for ((layer, property, value) in changes) {
            if (value == null) flipped.getValue(layer).remove(property) else flipped.getValue(layer)[property] = value
        }
        assertEquals(paints(dark), flipped.mapValues { JsonObject(it.value) })
        assertEquals(emptyList(), light.paintChanges(light))
        // The background is one of them.
        assertTrue(changes.any { it.layer == "background" && it.property == "background-color" })
    }

    @Test
    fun localSourcesCarryTheTheme() {
        val genus = light.localTiled("genus")!!
        assertEquals("raster", genus.type)
        assertEquals("https://$LOCAL_HOST/light/genus/{z}/{x}/{y}", genus.template)
        assertEquals(256, genus.tileSize)
        assertEquals("https://$LOCAL_HOST/dark/genus/{z}/{x}/{y}", dark.localTiled("genus")!!.template)
        assertEquals("vector", light.localTiled("tree-dots")!!.type)
        assertNull(light.localTiled("canopy"))
        assertNull(light.localTiled("protomaps"))
        assertNull(light.localTiled("landmarks"))
        assertTrue("sheds" in light.geoJsonSources)
        assertTrue("pollen" in light.localTiledSources)
    }

    @Test
    fun layersAreFoundBySource() {
        assertEquals(
            listOf("subway-stations", "subway-bullets", "subway-names", "subway-bullet-room"),
            light.layersOf("subway-stations"),
        )
        assertEquals(listOf("tree-cover"), light.layersOf("tree-cover"))
        assertEquals(emptyList(), light.layersOf("shade-a"))
        assertTrue(light.paints("tree-cover", "line-opacity"))
    }

    @Test
    fun valuesBecomeWhatMapLibreTakes() {
        val value = Json.parseToJsonElement(
            """["interpolate", ["linear"], ["zoom"], 12.5, 1, 13, true]""",
        )
        val converted = styleValue(value) as Array<*>
        assertEquals("interpolate", converted[0])
        assertEquals(listOf("linear"), (converted[1] as Array<*>).toList())
        assertEquals(12.5, converted[3])
        assertEquals(1.0, converted[4])
        assertEquals(true, converted[6])
        assertNull(styleValue(null))
        val transition = Json.parseToJsonElement("""{"duration": 300}""")
        assertEquals(mapOf("duration" to 300.0), styleValue(transition))
    }

    @Test
    fun urlsCarryTheirVersion() {
        assertEquals("https://$LOCAL_HOST/geojson/nyc/sheds.json", geoJsonUrl("nyc", "sheds"))
        assertEquals("https://$LOCAL_HOST/geojson/sf/art.json?v=3", geoJsonUrl("sf", "art", 3))
        assertEquals("a/{z}?v=2", versioned("a/{z}", 2))
    }
}
