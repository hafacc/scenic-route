import Foundation
import Observation

/// One of the four "Offline maps" choices (the web's `S/settings/offline.ts`).
public struct CoverageChoice: Identifiable, Hashable, Sendable {
  /// The id the store keeps: `recent`, `city`, `both` or `unlimited`.
  public let id: String
  /// The choice's label.
  public let label: String
  /// The line under it.
  public let detail: String

  /// Every choice, in the order the settings show them.
  public static let all = [
    CoverageChoice(id: "recent", label: "Recent areas only", detail: "about 250 MB"),
    CoverageChoice(id: "city", label: "One city", detail: "about 500 MB"),
    CoverageChoice(id: "both", label: "Two cities", detail: "about 1 GB"),
    CoverageChoice(
      id: "unlimited", label: "Everything I look at", detail: "as much as your device allows"),
  ]
}

/// What a region's row under "Downloaded regions" says.
public enum DownloadRow: Equatable, Sendable {
  /// Not downloaded; the whole download's size once the size pass knows it.
  case available(bytes: UInt64?)
  /// Downloading for the first time.
  case downloading(received: UInt64, total: UInt64)
  /// Downloaded and whole.
  case downloaded(bytes: UInt64)
  /// Downloaded in part, with no job to finish it: an update was stopped or gave up.
  case partial(bytes: UInt64)
  /// Downloaded, with newer files waiting for Wi-Fi.
  case waitingForWiFi
  /// Downloaded, with newer files coming in.
  case updating

  /// The row's state for a region from the store's downloads, the running jobs, and whether the
  /// network now is cellular or otherwise expensive.
  public static func of(
    _ region: String, downloaded: [RegionDownload], running: [String: DownloadProgress],
    sizes: [String: UInt64], expensive: Bool
  ) -> DownloadRow {
    let pinned = downloaded.first { $0.region == region }
    if let job = running[region] {
      if !job.update {
        return .downloading(received: job.received, total: max(job.total, job.received))
      } else if job.wifiOnly && expensive {
        return .waitingForWiFi
      } else {
        return .updating
      }
    } else if let pinned {
      return pinned.complete ? .downloaded(bytes: pinned.bytes) : .partial(bytes: pinned.bytes)
    } else {
      return .available(bytes: sizes[region])
    }
  }

  /// The line under the region's name.
  public var detail: String {
    switch self {
    case .available(let bytes):
      bytes.map { "Download · about \(wholeMegabytes($0)) MB" } ?? "Download"
    case .downloading(let received, let total):
      "\(wholeMegabytes(received)) of \(wholeMegabytes(total)) MB"
    case .downloaded(let bytes): "Downloaded · \(wholeMegabytes(bytes)) MB"
    case .partial(let bytes): "Partly downloaded · \(wholeMegabytes(bytes)) MB · tap to finish"
    case .waitingForWiFi: "Update waiting for Wi-Fi"
    case .updating: "Updating…"
    }
  }
}

/// The settings screen's "Offline maps" state over the store: the cap, what is kept, and each
/// region's download size.
@MainActor
@Observable
public final class OfflineSettings {
  /// The coverage in force.
  public private(set) var coverage: String
  /// "{size} kept", or "Nothing kept yet".
  public private(set) var usageLine: String
  /// Each region's whole download in bytes, once its size pass answered.
  public private(set) var sizes: [String: UInt64] = [:]

  @ObservationIgnored private let store: Store
  // Deleting thousands of files holds the store for seconds, so changes run here, in order.
  @ObservationIgnored private let work = DispatchQueue(label: "cc.hafa.scenic.offline-settings")

  private init(store: Store, coverage: String, usageLine: String) {
    self.store = store
    self.coverage = coverage
    self.usageLine = usageLine
  }

  /// The settings over `store`, read off the main thread, since the store may be busy.
  public static func load(store: Store) async -> OfflineSettings {
    let (coverage, usageLine) = await Task.detached {
      (store.coverage(), usageLine(store))
    }.value
    return OfflineSettings(store: store, coverage: coverage, usageLine: usageLine)
  }

  nonisolated private static func usageLine(_ store: Store) -> String {
    store.usageText().map { "\($0) kept" } ?? "Nothing kept yet"
  }

  /// Saves a coverage choice; the store evicts down to it in the background.
  public func choose(_ id: String) {
    guard id != coverage else { return }
    coverage = id
    update { try? $0.setCoverage(id: id) }
  }

  /// Deletes the stored maps a person has looked at, in the background; routing data and
  /// downloads stay.
  public func clear() {
    update { $0.clearViewed() }
  }

  /// Re-reads what is kept.
  public func reloadUsage() {
    update { _ in }
  }

  // Runs `change` off the main thread after the changes before it, then shows what is kept.
  private func update(_ change: @escaping @Sendable (Store) -> Void) {
    let store = store
    work.async {
      change(store)
      let line = Self.usageLine(store)
      Task { @MainActor in self.usageLine = line }
    }
  }

  /// Asks the server each region's download size, one HEAD per file, for those not yet known.
  public func measure(_ regions: [String]) async {
    let store = store
    let now = Int64(Date.now.timeIntervalSince1970 * 1000)
    await withTaskGroup(of: (String, UInt64?).self) { group in
      for region in regions where sizes[region] == nil {
        group.addTask { (region, store.downloadSize(region: region, nowMs: now)) }
      }
      for await (region, size) in group {
        if let size { sizes[region] = size }
      }
    }
  }
}
