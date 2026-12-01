import CoreLocation
import Foundation

/// Where this device's walks are kept, and the fixes handed to them.
public enum WalkFile {
  /// `Library/Application Support/walks/`, kept out of backups and readable after the first
  /// unlock, so a background wake-up with the phone locked can still append. Not under the
  /// store's folder, which "Clear stored maps" empties.
  public static func folder() -> URL {
    FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
      .appending(path: "walks")
  }

  /// Opens the walks file in `folder`, made as ``folder()`` describes, for `regions`.
  public static func open(in folder: URL = folder(), regions: Regions) throws -> Walks {
    var folder = folder
    try FileManager.default.createDirectory(
      at: folder, withIntermediateDirectories: true,
      attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication])
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try? folder.setResourceValues(values)
    return try Walks.open(
      path: folder.appending(path: "walks.sqlite").path, regions: regions.cities.map(\.info))
  }
}

extension WalkFix {
  /// A Core Location fix as the walks take it: its own time, no speed where iOS has none, and
  /// nothing where it has no accuracy.
  public init?(_ location: CLLocation) {
    guard location.horizontalAccuracy >= 0 else { return nil }
    self.init(
      lat: location.coordinate.latitude, lng: location.coordinate.longitude,
      accuracy: location.horizontalAccuracy, speed: location.speed >= 0 ? location.speed : nil,
      atMs: Int64((location.timestamp.timeIntervalSince1970 * 1000).rounded()))
  }
}
