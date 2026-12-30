import AppCore
import MapLibre
import SwiftUI

/// The app: one map screen over the Rust core.
@main
struct ScenicApp: App {
  @UIApplicationDelegateAdaptor private var delegate: AppDelegate
  @AppStorage(AppTheme.key) private var theme = AppTheme.system
  private let setup: MapSetup
  private let offline: OfflineData
  private let models: MapModels
  private let launch = LaunchOptions.current

  init() {
    setup = MapSetup.start(launch: launch)
    offline = OfflineData(store: setup.store)
    models = MapModels(setup: setup, launch: launch)
    AppDelegate.downloads = offline.downloads
    if launch.bench {
      let overlays = setup.overlays
      Thread.detachNewThread {
        OverlayBench.run(overlays: overlays) { print(OverlayBench.line($0)) }
        print("bench done")
      }
    }
  }

  var body: some Scene {
    WindowGroup {
      MapScreen(setup: setup, offline: offline, launch: launch, models: models)
        .preferredColorScheme(launch.colorScheme ?? theme.colorScheme)
    }
  }
}

/// The color scheme picked in the menu, kept on the device.
enum AppTheme: String, CaseIterable, Identifiable {
  case system
  case light
  case dark

  /// The `UserDefaults` key it is kept under.
  static let key = "theme"

  var id: String { rawValue }

  /// The web's label for it.
  var label: String {
    switch self {
    case .system: "System theme"
    case .light: "Light theme"
    case .dark: "Dark theme"
    }
  }

  /// The scheme SwiftUI is asked for; nil follows the system.
  var colorScheme: ColorScheme? {
    switch self {
    case .system: nil
    case .light: .light
    case .dark: .dark
    }
  }
}

/// Hands the background download session's wake-ups to the download job.
final class AppDelegate: NSObject, UIApplicationDelegate {
  /// The job, set before the first scene.
  @MainActor static var downloads: RegionDownloads?

  func application(
    _ application: UIApplication, handleEventsForBackgroundURLSession identifier: String,
    completionHandler: @escaping () -> Void
  ) {
    guard identifier == RegionDownloads.sessionIdentifier else { return completionHandler() }
    nonisolated(unsafe) let completion = completionHandler
    if let downloads = Self.downloads {
      downloads.handleBackgroundEvents { completion() }
    } else {
      completionHandler()
    }
  }
}

/// Everything the map needs before the first map view exists: the bundled files, the offline
/// store, the overlays over it, and the local tile hook that also takes the basemap's requests.
struct MapSetup: @unchecked Sendable {
  /// The tree cover's lines source, whose first drawn tile hands the zooms past the pyramid over.
  static let treeCoverLines = "tree-cover"

  /// The store every data file and basemap tile is read through.
  let store: Store
  /// The regions, in switcher order.
  let regions: Regions
  /// The name and swatch of each layer in the lens's key.
  let layerKeys: LayerKeys
  /// The lenses and their extras.
  let lenses: Lenses
  /// The data sources About credits.
  let credits: Credits
  /// The core's overlays, which the hook draws from.
  let overlays: Overlays
  /// This device's walks; none if their file would not open.
  let walks: Walks?
  /// What a theme flip changes: light to dark and dark to light.
  let toDark: ThemeChanges
  /// What a flip back to light changes.
  let toLight: ThemeChanges

  /// Opens the store and wires the hook into MapLibre's networking.
  static func start(launch: LaunchOptions) -> MapSetup {
    let resources = Bundle.main.resourceURL!
    let regions = try! Regions.load(from: resources.appending(path: "cities.json"))
    if let pointerFile = launch.pointerFile {
      setenv("SCENIC_POINTER_FILE", pointerFile, 1)
    }
    let transport = StoreTransport(offline: launch.offline)
    let store: Store
    do {
      store = try OfflineStore.open(transport: transport, regions: regions)
    } catch {
      OfflineStore.log("store failed to open: \(error)")
      // With no folder to write at all, nothing can draw.
      store = try! OfflineStore.openStandIn(transport: transport, regions: regions)
    }
    let overlays = Overlays.overStore(
      store: store, regions: regions.cities.map(\.info),
      manifest: try! Data(contentsOf: resources.appending(path: "tree-cover-manifest.json")))
    overlays.setTime(epochMs: Int64(Date.now.timeIntervalSince1970 * 1000))
    // The web caps the pixel ratio of overlay tiles at 2.
    let ratio = UInt32(min(2, max(1, UITraitCollection.current.displayScale.rounded())))
    LocalTileProtocol.configure(
      overlays: overlays, fonts: resources.appending(path: "basemap/fonts"), ratio: ratio,
      basemap: { try store.basemapTile(url: $0) },
      drew: { source in
        if source == treeCoverLines {
          NotificationCenter.default.post(name: .treeCoverLinesDrawn, object: nil)
        }
      })

    let configuration = URLSessionConfiguration.default
    configuration.protocolClasses = [LocalTileProtocol.self] + (configuration.protocolClasses ?? [])
    MLNNetworkConfiguration.sharedManager.sessionConfiguration = configuration
    // The store keeps the basemap under its own cap; MapLibre keeping it too would count it twice.
    MLNOfflineStorage.shared.setMaximumAmbientCacheSize(0, withCompletionHandler: { _ in })

    let walks: Walks?
    do {
      walks = try WalkFile.open(regions: regions)
    } catch {
      WalkHistory.log("walks failed to open: \(error)")
      walks = nil
    }

    let light = try! Data(contentsOf: styleURL(dark: false))
    let dark = try! Data(contentsOf: styleURL(dark: true))
    return MapSetup(
      store: store,
      regions: regions,
      layerKeys: try! LayerKeys.load(from: resources.appending(path: "overlays.json")),
      lenses: try! Lenses(
        lenses: resources.appending(path: "lenses.json"),
        factors: resources.appending(path: "factors.json")),
      credits: try! Credits.load(from: resources.appending(path: "credits.json")),
      overlays: overlays,
      walks: walks,
      toDark: try! ThemeChanges(from: light, to: dark),
      toLight: try! ThemeChanges(from: dark, to: light))
  }

  /// The bundled style for a color scheme.
  static func styleURL(dark: Bool) -> URL {
    Bundle.main.resourceURL!.appending(path: "basemap/\(dark ? "dark" : "light").json")
  }
}

extension Notification.Name {
  /// Posted, off the main thread, when the hook answers a tree cover lines tile with lines in it.
  static let treeCoverLinesDrawn = Notification.Name("cc.hafa.scenic.treeCoverLinesDrawn")
}
