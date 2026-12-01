import Foundation

/// Where the offline store lives, and the folders earlier builds left behind.
public enum OfflineStore {
  /// `Library/Application Support/store/`, kept out of backups. Not the caches folder, which the
  /// OS may empty at any time and so silently undo a downloaded region.
  public static func root() -> URL {
    var folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
      .appending(path: "store")
    try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try? folder.setResourceValues(values)
    return folder
  }

  /// Deletes the data the caches folder held before the store, which nothing reads any more.
  public static func removeOldCaches() {
    let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
    for name in ["d", "missing", "data-index.json", "feeds.json"] {
      try? FileManager.default.removeItem(at: caches.appending(path: name))
    }
  }

  /// Opens the store under ``root()`` over `transport`, for the regions the app shows.
  public static func open(transport: Transport, regions: Regions) throws -> Store {
    removeOldCaches()
    return try Store.open(
      root: root().path, transport: transport, regions: regions.cities.map(\.info))
  }

  /// Opens a store in a fresh temporary folder, for a launch whose store under ``root()`` would
  /// not open: the map works from the network, and nothing it keeps outlasts the launch.
  public static func openStandIn(transport: Transport, regions: Regions) throws -> Store {
    let folder = FileManager.default.temporaryDirectory.appending(path: "store")
    try? FileManager.default.removeItem(at: folder)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    return try Store.open(
      root: folder.path, transport: transport, regions: regions.cities.map(\.info))
  }

  /// Writes a line the device checks look for, to the console and the unified log.
  public static func log(_ line: String) {
    NSLog("ScenicStore: %@", line)
  }
}

/// A byte count in whole mebibytes, as the download rows show it.
public func wholeMegabytes(_ bytes: UInt64) -> UInt64 {
  (bytes + 512 * 1024) / (1024 * 1024)
}
