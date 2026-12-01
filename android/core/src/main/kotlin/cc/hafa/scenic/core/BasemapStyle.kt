package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * One paint property to set on a layer for a theme flip; a `null` value resets it.
 * @property layer The layer id.
 * @property property The paint property.
 * @property value Its value, or null to reset it.
 */
data class PaintChange(val layer: String, val property: String, val value: JsonElement?)

/** A tiled source of the style: its type, URL template and zoom range. */
data class TiledSource(
    /** `raster` or `vector`. */
    val type: String,
    /** The tile URL template, `{z}/{x}/{y}` included. */
    val template: String,
    /** The lowest zoom with tiles. */
    val minZoom: Float,
    /** The highest zoom with tiles. */
    val maxZoom: Float,
    /** The tile size in px, for a raster source. */
    val tileSize: Int,
)

private const val DEFAULT_MAX_ZOOM = 22f
private const val DEFAULT_TILE_SIZE = 512

/**
 * One theme's map style from `shared/basemap/`, read for what the app changes on it at run time.
 * @property json The style as parsed.
 */
class BasemapStyle(val json: JsonObject) {
    private val layers: List<JsonObject> = json.getValue("layers").jsonArray.map { it.jsonObject }
    private val sources: JsonObject = json.getValue("sources").jsonObject

    /** Layer ids in drawing order. */
    val layerIds: List<String> = layers.map { it.getValue("id").jsonPrimitive.content }

    /** The ids of the layers drawn from `source`, in drawing order. */
    fun layersOf(source: String): List<String> =
        layers.filter { it["source"]?.jsonPrimitive?.content == source }.map { it.getValue("id").jsonPrimitive.content }

    /** Whether a layer's paint names `property`. */
    fun paints(layer: String, property: String): Boolean = paint(layer, property) != null

    /** The value a layer's paint gives `property`, or `null` when it names none. */
    fun paint(layer: String, property: String): JsonElement? =
        layers.firstOrNull { it.getValue("id").jsonPrimitive.content == layer }
            ?.get("paint")?.jsonObject?.get(property)

    /** The GeoJSON source ids. */
    val geoJsonSources: List<String> =
        sources.filter { it.value.jsonObject["type"]?.jsonPrimitive?.content == "geojson" }.keys.toList()

    /** A raster or vector source served from the local host, or `null` for any other. */
    fun localTiled(id: String): TiledSource? {
        val source = sources[id]?.jsonObject
        val template = source?.get("tiles")?.jsonArray?.firstOrNull()?.jsonPrimitive?.content
        return if (source == null || template == null || !template.startsWith("https://$LOCAL_HOST/")) {
            null
        } else {
            TiledSource(
                type = source.getValue("type").jsonPrimitive.content,
                template = template,
                minZoom = source["minzoom"]?.jsonPrimitive?.double?.toFloat() ?: 0f,
                maxZoom = source["maxzoom"]?.jsonPrimitive?.double?.toFloat() ?: DEFAULT_MAX_ZOOM,
                tileSize = source["tileSize"]?.jsonPrimitive?.double?.toInt() ?: DEFAULT_TILE_SIZE,
            )
        }
    }

    /** Every source served from the local host as tiles. */
    val localTiledSources: List<String> = sources.keys.filter { localTiled(it) != null }

    /**
     * The paint values to set on each layer to turn this style into `to`, as the web's
     * `paintChanges`: every property whose value differs, in `to`'s layer order.
     */
    fun paintChanges(to: BasemapStyle): List<PaintChange> {
        val before = layers.associateBy { it.getValue("id").jsonPrimitive.content }
        return to.layers.flatMap { layer ->
            val id = layer.getValue("id").jsonPrimitive.content
            val old = before[id]?.get("paint")?.jsonObject ?: JsonObject(emptyMap())
            val paint = layer["paint"]?.jsonObject ?: JsonObject(emptyMap())
            (old.keys + paint.keys).filter { old[it] != paint[it] }.map { PaintChange(id, it, paint[it]) }
        }
    }

    /** Reads styles. */
    companion object {
        /** Reads a style's JSON. */
        fun parse(text: String): BasemapStyle = BasemapStyle(Json.parseToJsonElement(text).jsonObject)
    }
}

/** A local tile template with `?v=<version>` added, so the map asks for every tile again. */
fun versioned(template: String, version: Int): String = if (version == 0) template else "$template?v=$version"

/** The local URL a GeoJSON source of `region` is served at. */
fun geoJsonUrl(region: String, source: String, version: Int = 0): String =
    versioned("https://$LOCAL_HOST/geojson/$region/$source.json", version)

/**
 * A style JSON value as MapLibre Android's property setters take it: strings, numbers and
 * booleans as themselves, arrays (expressions included) as `Array<Any?>`, objects as maps; `null`
 * resets the property.
 */
fun styleValue(value: JsonElement?): Any? =
    when (value) {
        null, JsonNull -> null
        is JsonPrimitive -> if (value.isString) value.content else value.booleanOrNull ?: value.double
        is JsonArray -> value.map(::styleValue).toTypedArray()
        is JsonObject -> HashMap(value.mapValues { styleValue(it.value) })
    }
