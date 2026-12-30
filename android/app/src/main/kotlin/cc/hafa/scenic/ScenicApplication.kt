package cc.hafa.scenic

import android.app.Application
import android.system.Os
import android.util.Log
import cc.hafa.scenic.core.BasemapStyle
import cc.hafa.scenic.core.Credits
import cc.hafa.scenic.core.Lenses
import cc.hafa.scenic.core.LayerKeys
import cc.hafa.scenic.core.LocalTiles
import cc.hafa.scenic.core.OkHttpTransport
import cc.hafa.scenic.core.OkHttpWindTransport
import cc.hafa.scenic.core.Regions
import cc.hafa.scenic.core.WindReader
import cc.hafa.scenic.core.WindTransport
import cc.hafa.scenic.core.ffi.Overlays
import cc.hafa.scenic.core.ffi.ScenicException
import cc.hafa.scenic.core.ffi.Store
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import okhttp3.OkHttpClient
import org.maplibre.android.MapLibre
import org.maplibre.android.module.http.HttpRequestUtil
import org.maplibre.android.offline.OfflineManager
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread
import kotlin.math.roundToInt

private const val NANOS_PER_MILLI = 1e6

/** The log tag of the offline store's lines, which the device checks read. */
const val STORE_TAG = "ScenicStore"

/**
 * Sets up the map once per process: the regions, the offline store, the overlays over it, their
 * local tile hook (which also serves the basemap from the store), the wind and the walks.
 *
 * The store opens in [start], off the main thread and not at process start, so a debug launch's
 * `pointerFile` and `offline` options apply before its first read; the activity and the download
 * job both call it, and the activity then calls [startMap] on the main thread. A walk remembered
 * with the app closed needs only the data, so it calls [startData].
 */
class ScenicApplication : Application() {
    /** Every region, in switcher order. */
    lateinit var regions: Regions
        private set

    /** The name and swatch of each layer in the lens's key. */
    lateinit var layerKeys: LayerKeys
        private set

    /** The web's lenses and which a region offers. */
    lateinit var lenses: Lenses
        private set

    /** Where the reader's lens choice is kept. */
    lateinit var lensStore: LensStore

    /** Where the pollen legend's switched-off trees are kept. */
    lateinit var pollenOff: PollenOffStore
        private set

    /** Where the theme choice is kept. */
    lateinit var themeStore: ThemeStore
        private set

    /** The light and dark styles as bundled, by `dark`; read by [start], off the main thread. */
    lateinit var styles: Map<Boolean, StyleText>
        private set

    /** Every data file and basemap tile the map reads, kept on the device. */
    lateinit var store: Store
        private set

    /** The store's way to the network. */
    lateinit var transport: OkHttpTransport
        private set

    /** Draws and gathers every overlay from the data files in [store]. */
    lateinit var overlays: Overlays
        private set

    /** Reads the wind forecast the pollen leans on into [overlays]. */
    lateinit var wind: WindReader
        private set

    /** The active region's place search, read through [store]. */
    val places = PlaceSearches { store }

    /** The pixel ratio overlay tiles are drawn at, the screen's held to 1 or 2 as the web holds it. */
    var tileRatio: UInt = 1u
        private set

    /** Debug: every request fails, as with no signal. */
    @Volatile
    var offline = false

    /** The last basemap tile asked for could neither be read from the store nor fetched. */
    val basemapFailing = MutableStateFlow(false)

    /** The server publishes a newer data generation than this app reads. */
    val newerGeneration = MutableStateFlow(false)

    /** Counts the wind forecasts read, so a lens that prices pollen plans again when one lands. */
    val windGeneration = MutableStateFlow(0)

    /** The location feed whose walk the walk notification follows, while its session lasts. */
    var walkFeed: LocationFeed? = null

    /** This device's walks and the switch that remembers them. */
    lateinit var walkMemory: WalkMemory
        private set

    /** What the phone allows "Remember where I walk". */
    lateinit var walkPermissions: WalkPermissions
        private set

    /** Remembers walks with the app closed. */
    lateinit var walkRecorder: WalkRecorder
        private set

    /** Whether [startData] has run, so [store] and [overlays] are set. */
    @Volatile
    var dataStarted = false
        private set

    private var started = false
    private var mapStarted = false

    private fun asset(path: String): String = assets.open(path).bufferedReader().use { it.readText() }

    /** The data sources About credits, read the first time About opens. */
    val credits: Credits by lazy { Credits.parse(asset("credits.json")) }

    override fun onCreate() {
        super.onCreate()
        regions = Regions.parse(asset("cities.json"))
        layerKeys = LayerKeys.parse(asset("overlays.json"))
        lenses = Lenses.parse(asset("lenses.json"), asset("factors.json"))
        lensStore = LensStore(this, lenses.defaultId)
        pollenOff = PollenOffStore(this)
        themeStore = ThemeStore(this)
        walkPermissions = WalkPermissions(this)
        walkMemory = WalkMemory(this)
        walkRecorder = WalkRecorder(this)
        tileRatio = resources.displayMetrics.density.roundToInt().coerceIn(1, 2).toUInt()
    }

    /** Debug: the store reads its unit map from the file at [path]; call before [start]. */
    fun usePointerFile(path: String) {
        Os.setenv("SCENIC_POINTER_FILE", path, true)
    }

    /**
     * Opens the store and everything that reads through it, and reads the styles, once; later
     * calls wait for the first and then do nothing. It opens a database and tidies folders, so
     * call it off the main thread.
     */
    @Synchronized
    fun start() {
        if (started) return
        started = true
        // Two large styles, parsed here rather than before the first frame.
        styles = listOf(false, true).associateWith { dark ->
            val text = asset("basemap/${if (dark) "dark" else "light"}.json")
            StyleText(text, BasemapStyle.parse(text))
        }
        startData()
    }

    /**
     * Opens the store, the overlays, the wind and hands the walks to the overlays, once; [start]
     * calls it. It opens a database, so call it off the main thread.
     */
    @Synchronized
    fun startData() {
        if (dataStarted) return
        // The cache layout of builds before the store, which nothing reads now; it may be large.
        thread(name = "old-cache") {
            for (old in listOf("d", "missing", "data-index.json", "feeds.json")) File(cacheDir, old).deleteRecursively()
        }
        val client = OkHttpClient()
        val infos = regions.cities.map { it.info() }
        transport = OkHttpTransport(client) { offline }
        store = try {
            Store.open(File(noBackupFilesDir, "store").path, transport, infos)
        } catch (error: ScenicException) {
            // The map works from the network over a store that keeps nothing past this process.
            Log.w(STORE_TAG, "store failed to open: ${error.message}")
            val standIn = File(cacheDir, "store-stand-in").apply { deleteRecursively() }
            Store.open(standIn.path, transport, infos)
        }
        overlays = Overlays.overStore(store, infos, assets.open("tree-cover-manifest.json").use { it.readBytes() })
        overlays.setTime(System.currentTimeMillis())
        val windOnline = OkHttpWindTransport(client)
        val windTransport = WindTransport { url ->
            if (offline) throw IOException("offline") else windOnline.get(url)
        }
        // In the files folder, not the cache: a point's grid URL is looked up once for good.
        wind = WindReader(windTransport, File(filesDir, "wind-grids"), { point, grid ->
            overlays.setWindForecast(point, grid)
            windGeneration.update { it + 1 }
        })
        walkMemory.attach()
        dataStarted = true
    }

    /** Sets MapLibre up over the local tile hook, once; call on the main thread after [start]. */
    @Synchronized
    fun startMap() {
        if (mapStarted) return
        mapStarted = true
        val hook = LocalTiles(
            overlays,
            { path ->
                try {
                    assets.open("basemap/fonts/$path").use { it.readBytes() }
                } catch (_: IOException) {
                    null
                }
            },
            tileRatio,
            store::basemapTile,
            { loaded -> basemapFailing.value = !loaded },
        ) { what, nanos -> Log.d("ScenicTiles", "$what in ${nanos / NANOS_PER_MILLI} ms") }
        MapLibre.getInstance(this)
        // MapLibre asks for nothing while the phone has no network, but every request goes to the
        // hook, which answers from the store without one.
        MapLibre.setConnected(true)
        HttpRequestUtil.setOkHttpClient(OkHttpClient.Builder().addInterceptor(hook).build())
        // The store keeps every tile once, under its cap; MapLibre's own cache would keep a second copy.
        OfflineManager.getInstance(this).setMaximumAmbientCacheSize(0, null)
    }

    /**
     * Re-reads the store's pointers (at most hourly), logs what the sweep deleted and hands each
     * downloaded region that now lacks files to the download job; call off the main thread.
     */
    fun refresh() {
        start()
        val status = store.refresh(System.currentTimeMillis())
        Log.i(STORE_TAG, "swept ${status.sweptFiles} files ${status.sweptBytes}")
        if (status.offline) Log.i(STORE_TAG, "refresh offline")
        newerGeneration.value = status.newerGeneration
        val saved = store.downloads().associateBy { it.region }
        for (region in status.regionsToUpdate) {
            Downloads.start(this, region, wifiOnly = saved[region]?.wifiOnly ?: true, update = true)
        }
    }
}

/**
 * A bundled style: its JSON as loaded into the map, and as read for run-time changes.
 * @property json The style JSON.
 * @property style The style as read.
 */
data class StyleText(val json: String, val style: BasemapStyle)
