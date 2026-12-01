import Foundation

/// One region of the map, as `shared/fixtures/cities.json` describes it.
public struct Region: Decodable, Identifiable, Hashable, Sendable {
  /// The region's extent in degrees.
  public struct Bounds: Decodable, Hashable, Sendable {
    /// The southern edge.
    public let south: Double
    /// The western edge.
    public let west: Double
    /// The northern edge.
    public let north: Double
    /// The eastern edge.
    public let east: Double

    /// Bounds from their four edges.
    public init(south: Double, west: Double, north: Double, east: Double) {
      self.south = south
      self.west = west
      self.north = north
      self.east = east
    }
  }

  /// A point in degrees.
  public struct Center: Decodable, Hashable, Sendable {
    /// Degrees north.
    public let lat: Double
    /// Degrees east.
    public let lng: Double
  }

  /// The id the web and the data use, such as `nyc`.
  public let id: String
  /// The name the switcher shows.
  public let name: String
  /// The region's extent.
  public let bounds: Bounds
  /// Where the camera goes when the region is picked.
  public let center: Center
  /// The map layers the region offers.
  public let overlays: [String]
  /// Its IANA time zone, such as `America/New_York`.
  public let timeZone: String
  /// Whether its trees keep their leaves all year.
  public let evergreen: Bool
  /// The longest wait at a pier a route may take, in seconds, when the region caps it.
  public let maxFerryWaitSeconds: Double?
  /// The longest wait on a platform a route may take, in seconds, when the region caps it.
  public let maxTransitWaitSeconds: Double?

  /// Whether the region offers a layer.
  public func offers(_ overlay: String) -> Bool { overlays.contains(overlay) }

  /// The region as the core's ``Overlays`` and ``CityRouter`` take it.
  public var info: RegionInfo {
    RegionInfo(
      id: id,
      bounds: RegionBounds(
        south: bounds.south, west: bounds.west, north: bounds.north, east: bounds.east),
      overlays: overlays,
      timeZone: timeZone,
      evergreen: evergreen,
      center: LatLng(lat: center.lat, lng: center.lng),
      maxFerryWaitSeconds: maxFerryWaitSeconds,
      maxTransitWaitSeconds: maxTransitWaitSeconds)
  }
}

/// The regions, in switcher order, and the zoom one opens at.
public struct Regions: Decodable, Sendable {
  /// The tile zoom (256 px tiles) a region opens at; MapLibre's zoom is one less.
  public let cityZoom: Double
  /// Every region.
  public let cities: [Region]

  /// Reads `cities.json`.
  public static func load(from url: URL) throws -> Regions {
    try JSONDecoder().decode(Regions.self, from: Data(contentsOf: url))
  }

  /// The region with an id, if there is one.
  public func region(_ id: String) -> Region? { cities.first { $0.id == id } }
}

/// MapLibre's zoom for a tile zoom (256 px tiles, as the web's `at=` and every constant use).
public func mapZoom(tileZoom: Double) -> Double { tileZoom - 1 }
