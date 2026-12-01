package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * A color with a light and a dark theme value, as CSS text.
 * @property light The light theme's value.
 * @property dark The dark theme's value.
 */
data class ThemedColor(val light: String, val dark: String) {
    /** The value for the theme. */
    fun of(dark: Boolean): String = if (dark) this.dark else light
}

/** A layer's row in the lens's key, as `shared/fixtures/overlays.json` describes it. */
data class KeyEntry(
    /** The overlay id, such as `treecover`. */
    val id: String,
    /** The label most regions show. */
    val label: String,
    /** A region's own label where it differs, by region id. */
    val regionLabels: Map<String, String>,
    /** The color the layer paints, or `null` for one with no single color. */
    val swatch: ThemedColor?,
) {
    /** The label shown in the region `region`. */
    fun label(region: String): String = regionLabels[region] ?: label
}

/** The name and swatch of every layer a lens or its extras show. */
class LayerKeys(private val entries: Map<String, KeyEntry>) {
    /** The key entry for the layer `id`, or `null` for one no lens shows. */
    fun entry(id: String): KeyEntry? = entries[id]

    /** Reads the key table. */
    companion object {
        /** Reads `overlays.json`. */
        fun parse(text: String): LayerKeys {
            val root = Json.parseToJsonElement(text).jsonObject
            val entries = root.getValue("overlays").jsonArray.map { parseEntry(it.jsonObject) }
            return LayerKeys(entries.associateBy { it.id })
        }

        private fun parseEntry(entry: JsonObject): KeyEntry {
            val label = entry.getValue("label")
            val regionLabels = (label as? JsonObject)?.mapValues { it.value.jsonPrimitive.content } ?: emptyMap()
            val swatch = entry["swatch"]?.takeIf { it != JsonNull }?.jsonObject
            return KeyEntry(
                id = entry.getValue("id").jsonPrimitive.content,
                label = (label as? JsonPrimitive)?.content ?: regionLabels.values.first(),
                regionLabels = regionLabels,
                swatch = swatch?.let {
                    ThemedColor(it.getValue("light").jsonPrimitive.content, it.getValue("dark").jsonPrimitive.content)
                },
            )
        }
    }
}

private const val HEX_RGB = 6
private const val OPAQUE = 0xFF
private const val CHANNEL_BITS = 8

/**
 * A CSS color as ARGB: `#rrggbb`, `rgb(r g b)`, `rgb(r, g, b)` or `rgba(r, g, b, a)`; `null` for
 * anything else.
 */
fun cssColor(text: String): Int? {
    val trimmed = text.trim()
    return if (trimmed.startsWith("#")) hexColor(trimmed.drop(1)) else rgbColor(trimmed)
}

private fun hexColor(hex: String): Int? =
    if (hex.length == HEX_RGB) hex.toIntOrNull(16)?.let { (OPAQUE shl (3 * CHANNEL_BITS)) or it } else null

private fun rgbColor(text: String): Int? {
    val open = text.indexOf('(')
    val numbers = if (open < 0 || !text.endsWith(")") || !text.startsWith("rgb")) {
        null
    } else {
        text.substring(open + 1, text.length - 1).split(',', ' ', '/').filter(String::isNotBlank)
            .map { it.trim().toDoubleOrNull() }
    }
    return if (numbers == null || numbers.size !in 3..4 || numbers.any { it == null }) {
        null
    } else {
        val alpha = Math.round((numbers.getOrNull(3) ?: 1.0) * OPAQUE).toInt().coerceIn(0, OPAQUE)
        numbers.take(3).fold(alpha) { color, channel ->
            (color shl CHANNEL_BITS) or Math.round(channel!!).toInt().coerceIn(0, OPAQUE)
        }
    }
}
