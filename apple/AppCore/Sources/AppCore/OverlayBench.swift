import Foundation

/// Times ``Overlays/tile(source:z:x:y:dark:ratio:)`` for every raster and vector source.
///
/// The tiles are the golden fixtures' (`shared/fixtures/*/tiles.json`), plus Prospect Park's genus
/// at z13 to z16. Each is drawn once cold, to fetch and decode its sources, then fifteen times
/// warm, at ratio 2 and 1.
public enum OverlayBench {
  /// One tile the bench draws.
  public struct Case: Sendable {
    /// The style source.
    public let source: String
    /// Tile zoom.
    public let z: UInt32
    /// Tile column.
    public let x: UInt32
    /// Tile row.
    public let y: UInt32
  }

  /// What one case measured.
  public struct Timing: Sendable {
    /// The case.
    public let tile: Case
    /// The pixel ratio.
    public let ratio: UInt32
    /// The first draw.
    public let cold: Duration
    /// The median of the warm draws.
    public let median: Duration
  }

  /// Warm draws per case.
  public static let runs = 15

  /// Every case, by source.
  public static let cases: [Case] = [
    ("commercial", 14, 4822, 6165), ("commercial", 16, 19291, 24661), ("genus", 12, 1203, 1542),
    ("genus", 13, 2412, 3081), ("genus", 14, 4825, 6162), ("genus", 15, 8170, 12557),
    ("genus", 15, 9651, 12325), ("genus", 16, 19302, 24651), ("genus", 17, 21073, 50673),
    ("pollen", 11, 510, 785), ("pollen", 12, 1206, 1539), ("pollen", 13, 2043, 3141),
    ("pollen", 16, 19302, 24622), ("tree-cover", 12, 655, 1583),
    ("tree-cover", 12, 1021, 1570), ("tree-cover", 12, 1206, 1539),
    ("tree-cover", 12, 1207, 1540), ("tree-cover-pyramid", 11, 603, 769),
    ("tree-cover-pyramid", 13, 1309, 3166), ("tree-cover-pyramid", 15, 9651, 12311),
    ("tree-dots", 13, 1310, 3166), ("tree-dots", 13, 2042, 3141), ("tree-dots", 13, 2412, 3078),
  ].map { Case(source: $0.0, z: $0.1, x: $0.2, y: $0.3) }

  // 2026-06-15 14:00 in New York, a summer afternoon, when the tree cover is in full leaf.
  private static let summerTime: Int64 = 1_781_546_400_000
  // 2027-04-21 12:00 in New York, the pollen views' time, with their wind.
  private static let pollenTime: Int64 = 1_808_323_200_000

  /// Draws every case with `overlays`, handing each timing to `report` as it is measured.
  public static func run(overlays: Overlays, report: (Timing) -> Void) {
    overlays.setWindOverride(fromDeg: 250, speed: 4)
    for tile in cases {
      overlays.setTime(epochMs: tile.source == "pollen" ? pollenTime : summerTime)
      for ratio: UInt32 in [2, 1] {
        let draw = {
          _ = try? overlays.tile(
            source: tile.source, z: tile.z, x: tile.x, y: tile.y, dark: false, ratio: ratio)
        }
        let cold = ContinuousClock().measure(draw)
        let warm = (0..<runs).map { _ in ContinuousClock().measure(draw) }.sorted()
        report(Timing(tile: tile, ratio: ratio, cold: cold, median: warm[runs / 2]))
      }
    }
    overlays.setWindOverride(fromDeg: nil, speed: nil)
  }

  /// A timing as one line: source, tile, ratio, warm median and cold first draw, in ms.
  public static func line(_ timing: Timing) -> String {
    let tile = timing.tile
    return String(
      format: "bench %@ %d/%d/%d @%dx: median %.1f ms, first %.1f ms", tile.source, tile.z, tile.x,
      tile.y, timing.ratio, milliseconds(timing.median), milliseconds(timing.cold))
  }

  /// A duration in milliseconds.
  public static func milliseconds(_ duration: Duration) -> Double {
    Double(duration.components.seconds) * 1000 + Double(duration.components.attoseconds) / 1e15
  }
}
