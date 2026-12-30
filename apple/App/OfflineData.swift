import AppCore
import Foundation
import Network
import Observation

/// The app's side of the offline store: refreshing its pointers, running downloads, and the
/// banners its state raises.
@MainActor
@Observable
final class OfflineData {
  /// The store every data read goes through.
  @ObservationIgnored let store: Store
  /// The region download job.
  let downloads: RegionDownloads
  /// A newer data generation is published and the banner hasn't been dismissed this launch.
  var showsUpdateBanner = false
  /// The last basemap tile asked for could neither be fetched nor found in the store.
  private(set) var basemapUnavailable = false
  /// The network now is cellular or otherwise expensive.
  private(set) var expensive = false

  @ObservationIgnored private var updateBannerShown = false
  @ObservationIgnored private var refreshing = false
  @ObservationIgnored private let monitor = NWPathMonitor()

  init(store: Store) {
    self.store = store
    downloads = RegionDownloads(store: store)
    NotificationCenter.default.addObserver(forName: .basemapFailed, object: nil, queue: .main) {
      [weak self] _ in MainActor.assumeIsolated { self?.basemapUnavailable = true }
    }
    NotificationCenter.default.addObserver(forName: .basemapLoaded, object: nil, queue: .main) {
      [weak self] _ in MainActor.assumeIsolated { self?.basemapUnavailable = false }
    }
    monitor.pathUpdateHandler = { [weak self] path in
      let expensive = path.isExpensive
      Task { @MainActor in self?.expensive = expensive }
    }
    monitor.start(queue: DispatchQueue(label: "cc.hafa.scenic.network"))
  }

  /// Re-reads the pointers off the main thread, logs what was swept, and catches up downloads.
  func refresh() {
    guard !refreshing else { return }
    refreshing = true
    let store = store
    Task.detached {
      let status = store.refresh(nowMs: Int64(Date.now.timeIntervalSince1970 * 1000))
      OfflineStore.log(
        "swept \(status.sweptFiles) files \(status.sweptBytes)\(status.offline ? " offline" : "")")
      let wifiOnly = Dictionary(
        store.downloads().map { ($0.region, $0.wifiOnly) }, uniquingKeysWith: { first, _ in first })
      await MainActor.run {
        self.refreshing = false
        if status.newerGeneration && !self.updateBannerShown {
          self.updateBannerShown = true
          self.showsUpdateBanner = true
        }
        for region in status.regionsToUpdate {
          self.downloads.start(region, wifiOnly: wifiOnly[region] ?? true, update: true)
        }
        self.downloads.reload()
      }
    }
  }
}
