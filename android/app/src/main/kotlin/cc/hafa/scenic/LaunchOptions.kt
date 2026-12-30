package cc.hafa.scenic

import android.content.Intent
import android.content.pm.ApplicationInfo
import cc.hafa.scenic.core.GeoPoint
import cc.hafa.scenic.core.Handed
import cc.hafa.scenic.core.SharedText
import cc.hafa.scenic.core.TripLink
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeParseException

/**
 * A camera position: degrees and tile zoom (256 px tiles, as the web's `at=`).
 * @property lat The latitude.
 * @property lng The longitude.
 * @property tileZoom The tile zoom.
 */
data class LaunchCamera(val lat: Double, val lng: Double, val tileZoom: Double)

/**
 * A fixed wind: the bearing it blows from in degrees and its speed in m/s.
 * @property fromDeg The bearing it blows from, in degrees.
 * @property speed Its speed in m/s.
 */
data class LaunchWind(val fromDeg: Double, val speed: Double)

/**
 * A lens to open on, the layers hidden in it and the extras switched on.
 * @property id The lens id.
 * @property hidden The layers hidden in it.
 * @property extras The extras switched on.
 */
data class LaunchLens(val id: String, val hidden: Set<String>, val extras: Set<String>)

/**
 * The state a debug or bench build can be opened in from intent extras, so screenshots repeat.
 *
 * `--es region <id>`, `--es at <lat>,<lng>,<zoom>` (tile zoom), `--es theme <light|dark>`,
 * `--es lens <id>` with `--es hidden <ids>` and `--es extras <ids>` (the lens shown, the layers
 * hidden in it and the extras on, and the default switches, instead of what was last chosen),
 * `--es time <ISO local time or epoch ms>` (the clock stays there),
 * `--es wind <from degrees>,<m/s>` (the pollen's wind),
 * `--ez location false` (never asks for or shows the location), `--ez bench true` (times
 * every local source's tiles into the log), `--ez offline true` (every request fails),
 * `--es pointerFile <path>` (the store reads its unit map from that file), `--es download <region>`
 * (downloads the region at launch), `--es screen settings` (opens on Settings; `about` on About),
 * `--es fix <lat>,<lng>` (a fixed location, never asking for the permission), `--es query <text>`
 * (opens the search with that text), `--es link <url>` (a shared link, as if tapped) and
 * `--es detent peek` (the sheet goes down once a chosen card's plan lands).
 * Release builds ignore them. Every build reads a link the intent opens (`ACTION_VIEW`) and text
 * shared to it (`ACTION_SEND`), except on a relaunch from Recents, which repeats the first intent.
 */
data class LaunchOptions(
    /** The region to open in. */
    val region: String? = null,
    /** The camera to open at. */
    val camera: LaunchCamera? = null,
    /** The theme, dark or light, over the one chosen. */
    val dark: Boolean? = null,
    /** The lens to open on. */
    val lens: LaunchLens? = null,
    /** The pinned clock, as given. */
    val time: String? = null,
    /** The pollen's fixed wind. */
    val wind: LaunchWind? = null,
    /** Whether the location is asked for and shown. */
    val location: Boolean = true,
    /** Whether overlay tiles are timed into the log. */
    val bench: Boolean = false,
    /** Whether every request fails. */
    val offline: Boolean = false,
    /** The file the store reads its unit map from. */
    val pointerFile: String? = null,
    /** The region downloaded at launch. */
    val download: String? = null,
    /** The screen it opens on over the map: Settings, About, or neither. */
    val screen: Screen = Screen.MAP,
    /** A fixed location, never asking for the permission. */
    val fix: GeoPoint? = null,
    /** Text the search opens with. */
    val query: String? = null,
    /** A shared link, as if tapped. */
    val link: TripLink = TripLink(),
    /** Whether the sheet goes down once a chosen card's plan lands. */
    val peek: Boolean = false,
    /** Text shared from another app. */
    val shared: SharedText? = null,
) {
    /** The pinned clock in milliseconds since the epoch, a local time read in `zone`; `null` if none. */
    fun epochMs(zone: String): Long? {
        val text = time ?: return null
        return text.toLongOrNull()
            ?: try {
                OffsetDateTime.parse(text).toInstant().toEpochMilli()
            } catch (_: DateTimeParseException) {
                try {
                    LocalDateTime.parse(text).atZone(ZoneId.of(zone)).toInstant().toEpochMilli()
                } catch (_: DateTimeParseException) {
                    null
                }
            }
    }

    /** Reads the options from an intent. */
    companion object {
        /** The options in [intent], read only when the app is debuggable or a bench build. */
        fun from(intent: Intent, info: ApplicationInfo): LaunchOptions {
            val handed = Handed.read(
                intent.data?.takeIf { intent.action == Intent.ACTION_VIEW }?.toString(),
                intent.takeIf { it.action == Intent.ACTION_SEND }?.getStringExtra(Intent.EXTRA_TEXT),
                intent.getStringExtra(Intent.EXTRA_SUBJECT),
                intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0,
            )
            val opened = handed.link
            val shared = handed.shared
            val debuggable = info.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
            if (!debuggable && !BuildConfig.LAUNCH_OPTIONS) {
                return LaunchOptions(link = opened ?: TripLink(), shared = shared)
            }
            val numbers = intent.getStringExtra("at")?.split(",")?.mapNotNull { it.toDoubleOrNull() }
            val wind = intent.getStringExtra("wind")?.split(",")?.mapNotNull { it.toDoubleOrNull() }
            val fix = intent.getStringExtra("fix")?.split(",")?.mapNotNull { it.toDoubleOrNull() }
            return LaunchOptions(
                region = intent.getStringExtra("region"),
                camera = numbers?.takeIf { it.size == 3 }?.let { LaunchCamera(it[0], it[1], it[2]) },
                dark = intent.getStringExtra("theme")?.let { it == "dark" },
                lens = intent.getStringExtra("lens")?.let { id ->
                    LaunchLens(id, list(intent, "hidden").toSet(), list(intent, "extras").toSet())
                },
                time = intent.getStringExtra("time"),
                wind = wind?.takeIf { it.size == 2 }?.let { LaunchWind(it[0], it[1]) },
                location = intent.getBooleanExtra("location", true),
                bench = intent.getBooleanExtra("bench", false),
                offline = intent.getBooleanExtra("offline", false),
                pointerFile = intent.getStringExtra("pointerFile"),
                download = intent.getStringExtra("download"),
                screen = screenNamed(intent.getStringExtra("screen")),
                fix = fix?.takeIf { it.size == 2 }?.let { GeoPoint(it[0], it[1]) },
                query = intent.getStringExtra("query"),
                link = intent.getStringExtra("link")?.let(TripLink::parse) ?: opened ?: TripLink(),
                peek = intent.getStringExtra("detent") == "peek",
                shared = shared,
            )
        }

        private fun list(intent: Intent, name: String): List<String> =
            intent.getStringExtra(name)?.split(",")?.filter(String::isNotBlank).orEmpty()
    }
}

private fun screenNamed(name: String?): Screen =
    when (name) {
        "settings" -> Screen.SETTINGS
        "about" -> Screen.ABOUT
        else -> Screen.MAP
    }
