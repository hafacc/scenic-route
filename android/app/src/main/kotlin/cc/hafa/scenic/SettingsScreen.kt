package cc.hafa.scenic

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.work.WorkInfo
import androidx.work.WorkManager
import cc.hafa.scenic.core.COVERAGE_CHOICES
import cc.hafa.scenic.core.OfflineSettings
import cc.hafa.scenic.core.Region
import cc.hafa.scenic.core.RegionRow
import cc.hafa.scenic.core.cellularQuestion
import cc.hafa.scenic.core.ffi.RegionDownload
import cc.hafa.scenic.core.regionRow
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.awaitClose
import kotlinx.coroutines.flow.callbackFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private fun networkNow(connectivity: ConnectivityManager): NetworkNow {
    val capabilities = connectivity.getNetworkCapabilities(connectivity.activeNetwork)
    return NetworkNow(
        connected = capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true,
        unmetered = capabilities?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == true,
    )
}

// The phone's network, read again whenever the default network changes.
@Composable
private fun rememberNetwork(context: Context): NetworkNow {
    val connectivity = remember { context.getSystemService(ConnectivityManager::class.java) }
    val flow = remember {
        callbackFlow {
            val callback = object : ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                    trySend(networkNow(connectivity))
                }

                override fun onLost(network: Network) {
                    trySend(networkNow(connectivity))
                }
            }
            connectivity.registerDefaultNetworkCallback(callback)
            awaitClose { connectivity.unregisterNetworkCallback(callback) }
        }
    }
    return flow.collectAsState(networkNow(connectivity)).value
}

/**
 * The Settings screen: "History", with "Remember where I walk" and its count; "Appearance", with the
 * [theme]; "Offline maps", with the storage limit, what is kept and "Clear stored maps"; and the
 * downloaded regions. Back closes it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(app: ScenicApplication, theme: Theme, onTheme: (Theme) -> Unit, onBack: () -> Unit) {
    BackPage(onBack) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(stringResource(R.string.settings)) },
                    navigationIcon = {
                        IconButton(onClick = onBack) {
                            Icon(painterResource(R.drawable.ic_arrow_back), stringResource(R.string.back))
                        }
                    },
                )
            },
        ) { padding ->
            val history = rememberHistory(app)
            SettingsList(app, history, padding) { ThemeRow(theme, onTheme) }
            HistoryDisclosure(history)
            ForgetQuestion(history)
        }
    }
}

// The theme in force, opening the three to pick from.
@Composable
private fun ThemeRow(theme: Theme, onTheme: (Theme) -> Unit) {
    var choosing by rememberSaveable { mutableStateOf(false) }
    GroupRow(
        GroupPlace(0, 1),
        stringResource(R.string.theme),
        detail = { Text(theme.label) },
        onClick = { choosing = true },
    )
    if (choosing) {
        val choices = Theme.entries.map { Choice(it, it.label) }
        ChoiceDialog(R.string.theme, choices, theme, onDismiss = { choosing = false }, onChoose = onTheme)
    }
}

/** The "Offline maps" section's state, read from the store off the main thread. */
private class OfflineMapsState(
    private val app: ScenicApplication,
    private val scope: CoroutineScope,
) {
    val settings = OfflineSettings(app.store)
    var coverage by mutableStateOf<String?>(null)
    var usage by mutableStateOf("")
    var records by mutableStateOf(emptyMap<String, RegionDownload>())
    val sizes = mutableStateMapOf<String, ULong>()

    // One at a time in the order asked, so a Remove tapped right after a Download runs after it.
    private val lane = Dispatchers.IO.limitedParallelism(1)

    /** Runs `work` on the store, then reads the section again. */
    fun change(work: () -> Unit) {
        scope.launch {
            withContext(lane) {
                work()
                settings.reread()
                records = app.store.downloads().associateBy { it.region }
            }
            coverage = settings.coverage
            usage = settings.usage
        }
    }

    /** Finishes a region kept in part, as an update under its network choice; false if none is kept. */
    fun finish(context: Context, region: String): Boolean {
        val kept = records[region] ?: return false
        // An update, so a stop leaves what is kept.
        change { Downloads.start(context, region, kept.wifiOnly, update = true) }
        return true
    }

    /** The size pass: each region's whole download, summed from HEADs; absent offline. */
    suspend fun measure() {
        withContext(Dispatchers.IO) {
            for (region in app.regions.cities) {
                app.store.downloadSize(region.id, System.currentTimeMillis())?.let { sizes[region.id] = it }
            }
        }
    }
}

@Composable
private fun SettingsList(
    app: ScenicApplication,
    history: HistoryState,
    padding: PaddingValues,
    themeRow: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val state = remember { OfflineMapsState(app, scope) }
    var asking by remember { mutableStateOf<Region?>(null) }
    val workManager = remember { WorkManager.getInstance(context) }
    val jobs by remember { workManager.getWorkInfosByTagFlow(Downloads.ALL) }.collectAsState(emptyList<WorkInfo>())
    val transfers by Downloads.transfers.collectAsState()
    val network = rememberNetwork(context)
    // Read again when a job changes state or lands a file, not on every progress report.
    val landmarks = jobs.map { Triple(it.id.toString(), it.state.name, Downloads.filesLanded(it)) } +
        transfers.map { (region, transfer) -> Triple(region, transfer.running.toString(), transfer.landed) }
    LaunchedEffect(landmarks) { state.change {} }
    LaunchedEffect(Unit) { withContext(Dispatchers.IO) { Downloads.reload(context) } }
    // A first download posts its progress, so the permission is asked as one starts.
    val notify = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    val download = { region: String, wifiOnly: Boolean ->
        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) notify.launch(Manifest.permission.POST_NOTIFICATIONS)
        state.change { Downloads.start(context, region, wifiOnly, update = false) }
    }
    LaunchedEffect(Unit) { state.measure() }
    GroupedPage(padding) {
        historyItems(history, app.walkMemory)
        item {
            Heading(stringResource(R.string.appearance))
            themeRow()
        }
        coverageItems(state)
        item { Heading(stringResource(R.string.downloaded_regions)) }
        val cities = app.regions.cities
        itemsIndexed(cities, key = { _, region -> region.id }) { index, region ->
            val job = Downloads.job(jobs, transfers, region.id, network)
            val row = regionRow(state.records[region.id], job, state.sizes[region.id])
            RegionItem(
                GroupPlace(index, cities.size),
                region,
                row,
                onDownload = {
                    if (!state.finish(context, region.id)) {
                        if (network.unmetered) download(region.id, true) else asking = region
                    }
                },
                onRemove = { state.change { Downloads.remove(context, region.id) } },
            )
        }
        item { Footer() }
    }
    asking?.let { region ->
        CellularQuestion(state.sizes[region.id], onDismiss = { asking = null }) { wifiOnly ->
            asking = null
            download(region.id, wifiOnly)
        }
    }
}

// Where the settings live, under everything.
@Composable
private fun Footer() {
    Text(
        stringResource(R.string.settings_footer),
        Modifier.padding(horizontal = 32.dp, vertical = 16.dp),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

// The heading, the caption, the storage limit, the usage line and "Clear stored maps".
private fun LazyListScope.coverageItems(state: OfflineMapsState) {
    item {
        Heading(stringResource(R.string.offline_maps))
        Caption(stringResource(R.string.offline_caption))
        StorageLimit(state.coverage) { state.change { state.settings.choose(it) } }
        StoredMaps(state.usage, onClear = { state.change(state.settings::clear) })
    }
}

// The limit in force and its size, opening the four to pick from.
@Composable
private fun StorageLimit(coverage: String?, onChoose: (String) -> Unit) {
    var choosing by rememberSaveable { mutableStateOf(false) }
    val chosen = COVERAGE_CHOICES.firstOrNull { it.id == coverage }
    GroupRow(
        GroupPlace(0, 1),
        stringResource(R.string.storage_limit),
        // Blank until the store answers, so the row keeps its height.
        detail = { Text(chosen?.let { "${it.label} · ${it.detail}" }.orEmpty()) },
        onClick = { choosing = true },
    )
    if (choosing) {
        val choices = COVERAGE_CHOICES.map { Choice(it.id, it.label, it.detail) }
        ChoiceDialog(R.string.storage_limit, choices, coverage, onDismiss = { choosing = false }, onChoose = onChoose)
    }
}

// Asked before a download on a metered network; `onChoose` hears whether to wait for Wi-Fi.
@Composable
private fun CellularQuestion(size: ULong?, onDismiss: () -> Unit, onChoose: (Boolean) -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.cellular_title)) },
        text = { Text(cellularQuestion(size)) },
        confirmButton = {
            TextButton(onClick = { onChoose(false) }) { Text(stringResource(R.string.download)) }
        },
        dismissButton = {
            TextButton(onClick = { onChoose(true) }) { Text(stringResource(R.string.wait_for_wifi)) }
        },
    )
}

// One region's row: tap to download, "Cancel" while downloading (which forgets it), "Remove" once downloaded.
@Composable
private fun RegionItem(
    place: GroupPlace,
    region: Region,
    row: RegionRow,
    onDownload: () -> Unit,
    onRemove: () -> Unit,
) {
    GroupRow(
        place,
        region.name,
        detail = {
            Column {
                Text(row.detail)
                row.progress?.let { fraction ->
                    LinearProgressIndicator(
                        progress = { fraction },
                        modifier = Modifier.fillMaxWidth().padding(top = 6.dp),
                        trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                    )
                }
            }
        },
        trailing = when {
            row.canCancel -> {
                { TextButton(onClick = onRemove) { Text(stringResource(R.string.cancel)) } }
            }
            row.canRemove -> {
                { TextButton(onClick = onRemove) { Text(stringResource(R.string.remove)) } }
            }
            row.canDownload -> {
                { Icon(painterResource(R.drawable.ic_download), null) }
            }
            else -> null
        },
        onClick = onDownload.takeIf { row.canDownload },
    )
}
