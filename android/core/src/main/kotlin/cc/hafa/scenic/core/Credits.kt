package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * One data source About credits: a label over its detail, which is license wording and stays verbatim.
 * @property label What the source gives, "Street trees".
 * @property detail Who publishes it and under what terms.
 * @property license The license file the site serves for it, relative to the site's root.
 */
data class CreditSource(val label: String, val detail: String, val license: String?) {
    /** The license file's address on the site. */
    val licenseUrl: String? get() = license?.let { "$SITE$it" }
}

/**
 * The data sources About credits, read from `credits.json` (the web's `credits.ts`).
 * @property regions Each region's own sources.
 * @property shared The sources every region shares.
 */
class Credits(val regions: Map<String, List<CreditSource>>, val shared: List<CreditSource>) {
    /** A region's sources, then the shared ones, as the web's About lists them. */
    fun sources(region: String): List<CreditSource> = regions[region].orEmpty() + shared

    /** Reads credits. */
    companion object {
        /** Reads `credits.json`. */
        fun parse(text: String): Credits {
            val root = Json.parseToJsonElement(text).jsonObject
            return Credits(
                regions = root.getValue("regions").jsonObject.mapValues { (_, list) -> sourceList(list) },
                shared = sourceList(root.getValue("shared")),
            )
        }

        private fun sourceList(list: JsonElement): List<CreditSource> =
            list.jsonArray.map { element ->
                val source = element.jsonObject
                CreditSource(
                    label = source.getValue("label").jsonPrimitive.content,
                    detail = source.getValue("detail").jsonPrimitive.content,
                    license = source["license"]?.jsonPrimitive?.content,
                )
            }
    }
}

private const val SITE = "https://scenic.hafa.cc/"
