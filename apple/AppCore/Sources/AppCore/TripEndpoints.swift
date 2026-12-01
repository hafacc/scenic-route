import Foundation

/// A trip's end or the search pin.
public enum PointRole: String, Sendable, CaseIterable {
  /// The start.
  case start
  /// The destination.
  case dest
  /// The search pin: a found place, not yet a destination.
  case pin
}

/// A point waiting for its reverse lookup.
public struct UnnamedPoint: Equatable, Sendable {
  /// The end it was set as.
  public let end: PointRole
  /// Where it was set.
  public let point: LatLng

  /// A point set as `end` at `point`.
  public init(end: PointRole, point: LatLng) {
    self.end = end
    self.point = point
  }
}

/// A named point: an endpoint or the search pin.
public struct TripPlace: Equatable, Sendable {
  /// The label a point set by a tap, a drop or a link carries until its reverse lookup lands.
  public static let droppedPin = "Dropped pin"

  /// Where it is.
  public let point: LatLng
  /// What the field shows for it.
  public var label: String

  /// A place at `point` named `label`.
  public init(point: LatLng, label: String) {
    self.point = point
    self.label = label
  }
}

/// The start and destination of a trip and the search pin, with the web's rules for the live
/// start (`web/components/shell-logic.ts`).
///
/// With no manual start the live fix is the start, re-taken only once it moves more than
/// ``resnapMeters``. As soon as a destination exists and there is no manual start, the fix is
/// pinned as one, so it stops moving and can be shared. Every point set by a tap, a drop, a link
/// or that pinning is labeled ``TripPlace/droppedPin`` and queued in ``unnamed`` for its reverse
/// lookup, whose answer ``relabel(_:at:label:)`` applies only if the point hasn't moved since.
public struct TripEndpoints: Equatable, Sendable {
  /// How far the fix moves before a live start is taken again, in meters.
  public static let resnapMeters = 25.0

  /// The start someone set; nil while the start is the live fix.
  public private(set) var manualStart: TripPlace?
  /// The destination.
  public private(set) var dest: TripPlace?
  /// The search pin.
  public private(set) var pin: TripPlace?
  /// Whether the routing card is open: from a destination on until it is closed.
  public private(set) var routing = false
  /// The latest fix inside the active region; nil without one.
  public private(set) var live: LatLng?
  /// Points labeled "Dropped pin" waiting for their reverse lookup, oldest first.
  public private(set) var unnamed: [UnnamedPoint] = []

  // What the search starts from, and the fix a live start was taken at (nil for a manual one).
  private var heldPoint: LatLng?
  private var heldBasis: LatLng?

  /// No ends, no pin, no fix.
  public init() {}

  /// The point a trip starts from: the manual start, else the live fix as last taken.
  public var start: LatLng? { heldPoint }

  /// Whether a start exists, manual or live.
  public var hasStart: Bool { heldPoint != nil }

  /// The start field's text: the manual label, else "My location" while a fix exists, else empty.
  public var startText: String {
    if let manualStart {
      manualStart.label
    } else if live != nil {
      "My location"
    } else {
      ""
    }
  }

  /// The place one end holds.
  public func place(_ end: PointRole) -> TripPlace? {
    switch end {
    case .start: manualStart
    case .dest: dest
    case .pin: pin
    }
  }

  /// Takes a new fix inside the active region, or nil when there is none (or it is outside).
  public mutating func setLive(_ fix: LatLng?) {
    live = fix
    settle()
  }

  /// Sets an end at a point someone picked on the map, dropped a marker at, or a link named:
  /// "Dropped pin" until the reverse lookup lands.
  public mutating func drop(_ end: PointRole, at point: LatLng) {
    set(end, TripPlace(point: point, label: TripPlace.droppedPin))
    unnamed.append(UnnamedPoint(end: end, point: point))
  }

  /// Sets an end to a named place, such as a picked search row.
  public mutating func set(_ end: PointRole, _ place: TripPlace) {
    switch end {
    case .start: manualStart = place
    case .dest:
      dest = place
      routing = true
    case .pin: pin = place
    }
    settle()
  }

  /// Takes the oldest point waiting for its reverse lookup off the queue.
  public mutating func takeUnnamed() -> UnnamedPoint? {
    unnamed.isEmpty ? nil : unnamed.removeFirst()
  }

  /// Names an end with its reverse lookup's answer, unless it has moved off `point` since.
  public mutating func relabel(_ end: PointRole, at point: LatLng, label: String) {
    guard var place = place(end), place.point == point else { return }
    place.label = label
    switch end {
    case .start: manualStart = place
    case .dest: dest = place
    case .pin: pin = place
    }
  }

  /// "Get directions": the pin becomes the destination with its label, and goes.
  public mutating func routeToPin() {
    guard let pin else { return }
    self.pin = nil
    set(.dest, pin)
  }

  /// Removes the search pin.
  public mutating func clearPin() {
    pin = nil
  }

  /// Clears the start, so the trip starts from the live fix again (pinned at once while a
  /// destination exists).
  public mutating func clearStart() {
    manualStart = nil
    settle()
  }

  /// Clears the destination; the routing card stays open.
  public mutating func clearDest() {
    dest = nil
    settle()
  }

  /// Swaps the manual start and the destination; with no manual start the destination becomes
  /// the start and the destination empties.
  public mutating func swap() {
    (manualStart, dest) = (dest, manualStart)
    settle()
  }

  /// Opens the routing card with no destination.
  public mutating func openRouting() {
    routing = true
  }

  /// Closes the routing card: both ends go.
  public mutating func close() {
    manualStart = nil
    dest = nil
    routing = false
    settle()
  }

  /// Leaves the region: the trip closes if it has an end, and the pin goes.
  public mutating func leaveRegion() {
    if dest != nil || manualStart != nil {
      close()
    }
    pin = nil
  }

  /// Which ends' key moved between two states, as the web's `endpointsMoved`: a new destination,
  /// a cleared one, or a start that moved (a start appearing is the live fix being pinned).
  public static func moved(from previous: TripEndpoints, to next: TripEndpoints) -> Bool {
    switch (previous.dest?.point, next.dest?.point) {
    case (nil, _):
      return false
    case (.some, nil):
      return true
    case (let previousDest?, let nextDest?):
      let previousStart = previous.manualStart?.point
      return nextDest != previousDest
        || (previousStart != nil && previousStart != next.manualStart?.point)
    }
  }

  // The web's liveStartToPin effect, then resolveStart.
  private mutating func settle() {
    if dest != nil, manualStart == nil, let live {
      manualStart = TripPlace(point: live, label: TripPlace.droppedPin)
      unnamed.append(UnnamedPoint(end: .start, point: live))
    }
    if let manualStart {
      heldPoint = manualStart.point
      heldBasis = nil
    } else if let live {
      let stays = heldBasis.map { metersBetween($0, live) <= Self.resnapMeters } ?? false
      if !stays {
        heldPoint = live
        heldBasis = live
      }
    } else {
      heldPoint = nil
      heldBasis = nil
    }
  }
}

/// The great-circle distance between two points, in meters (the web's `metersBetween`).
public func metersBetween(_ first: LatLng, _ second: LatLng) -> Double {
  let toRadians = Double.pi / 180
  let firstLat = first.lat * toRadians
  let secondLat = second.lat * toRadians
  let sinLat = sin((second.lat - first.lat) * toRadians / 2)
  let sinLng = sin((second.lng - first.lng) * toRadians / 2)
  let inner = sinLat * sinLat + cos(firstLat) * cos(secondLat) * sinLng * sinLng
  return 2 * 6_371_000 * asin(min(1, inner.squareRoot()))
}
