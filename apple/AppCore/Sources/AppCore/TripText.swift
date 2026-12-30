import Foundation

extension Region {
  /// The name as a sentence uses it: "the Bay Area", "New York City" (the web's `cityInSentence`).
  public var inSentence: String { id == "sf" ? "the \(name)" : name }

  /// How far a point is from the region's bounds in ground meters; 0 inside.
  public func meters(from point: LatLng) -> Double {
    let metersPerDegree = 111_320.0
    let north = max(0, bounds.south - point.lat, point.lat - bounds.north)
    let east = max(0, bounds.west - point.lng, point.lng - bounds.east)
    return hypot(
      north * metersPerDegree, east * metersPerDegree * cos(point.lat * .pi / 180))
  }

  /// Whether a point is inside the region's bounds.
  public func contains(_ point: LatLng) -> Bool { meters(from: point) == 0 }

  /// The region's center as a point.
  public var centerPoint: LatLng { LatLng(lat: center.lat, lng: center.lng) }
}

extension Regions {
  /// The region nearest a point, the first on a tie.
  public func nearest(_ point: LatLng) -> Region {
    cities.min { $0.meters(from: point) < $1.meters(from: point) }!
  }

  /// The regions whose bounds overlap a view's.
  public func inView(south: Double, west: Double, north: Double, east: Double) -> [Region] {
    cities.filter {
      $0.bounds.south <= north && $0.bounds.north >= south && $0.bounds.west <= east
        && $0.bounds.east >= west
    }
  }
}

/// The search list's state for a field, as the web's location-field: one notice in place of
/// rows while the index loads, after it failed, or when nothing matched.
public enum SearchAnswer: Equatable, Sendable {
  /// Nothing typed.
  case idle
  /// Typed before the region's index landed.
  case loading
  /// The index couldn't be read.
  case failed
  /// The rows for what was typed, possibly none.
  case answered([PlaceRow])

  /// The rows to list.
  public var rows: [PlaceRow] {
    if case .answered(let rows) = self { rows } else { [] }
  }

  /// The one line shown in place of the rows, if any, verbatim from the web.
  public func notice(in region: Region) -> String? {
    switch self {
    case .idle: nil
    case .loading: "Still loading this region's places…"
    case .failed: "Couldn't load this region's places. Check your connection."
    case .answered(let rows): rows.isEmpty ? "No matches in \(region.inSentence)." : nil
    }
  }
}

/// A result row's glyph: the web's image for it, and whether it is drawn in subway blue rather
/// than gray.
public struct RowLook: Equatable, Sendable {
  /// The asset's name.
  public let image: String
  /// Subway blue (`#0062cf` light, `#4d94ff` dark) rather than the gray of the rest.
  public let subwayBlue: Bool

  /// The web's result-glyph.svelte: a house, a train, a signpost or a place pin.
  public init(_ glyph: RowGlyph) {
    switch glyph {
    case .address: (image, subwayBlue) = ("outline_home", false)
    case .station: (image, subwayBlue) = ("train_simple_fill", true)
    case .street: (image, subwayBlue) = ("signpost", false)
    case .place: (image, subwayBlue) = ("outline_place", false)
    }
  }
}

/// The trip's one-line messages, verbatim from the web.
public enum TripText {
  /// Under the fields while there is a destination and no start.
  public static let noStart = "Set a start point or wait for your location to load"
  /// The ghost row's text while the first plan runs.
  public static let finding = "Finding routes…"

  /// The error for an end outside the active region.
  public static func outside(_ region: Region) -> String {
    "That point is outside \(region.inSentence), and a route cannot leave it."
  }

  /// The hint shown while a field's pick button is armed.
  public static func pickHint(_ end: PointRole) -> String {
    switch end {
    case .start: "Tap the map to set your start"
    case .dest, .pin: "Tap the map to set your destination"
    }
  }
}
