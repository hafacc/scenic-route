import Foundation

/// The first route of a plan, drawn alone while the rest are found.
public struct PlanPreview: Equatable, Sendable {
  /// Its plain summary line.
  public let line: String
  /// The `route` source's GeoJSON drawing it alone.
  public let features: Data
  /// Its bounding box.
  public let bounds: RegionBounds

  /// A preview with its line, drawing and bounds.
  public init(line: String, features: Data, bounds: RegionBounds) {
    self.line = line
    self.features = features
    self.bounds = bounds
  }
}

/// The trip's plans, as the web's `plan-state.ts`: the plan on screen, the one being asked for,
/// and the minute it was asked at. Every step names its ask, so a stale answer changes nothing.
public struct PlanState<Plan: Sendable>: Sendable {
  /// A plan that answered its ask.
  public struct Landed: Sendable {
    /// The ask it answers.
    public let id: Int
    /// Its routes.
    public let plan: Plan
  }

  /// An ask in flight.
  public struct Pending: Equatable, Sendable {
    /// The ask.
    public let id: Int
    /// Its first route, once found.
    public var preview: PlanPreview?
  }

  /// Held until the next plan lands, so a re-plan never blanks the list it is about to refill.
  public private(set) var landed: Landed?
  /// The ask in flight.
  public private(set) var pending: Pending?
  /// The departure the last ask was made for, in milliseconds since the epoch.
  public private(set) var capturedAt: Int64?

  /// No plan, no ask.
  public init() {}

  /// An ask captured its departure.
  public mutating func capture(_ epochMs: Int64) {
    capturedAt = epochMs
  }

  /// An ask started; whatever ran before it no longer answers.
  public mutating func start(_ id: Int) {
    pending = Pending(id: id)
  }

  /// The running ask's first route.
  public mutating func preview(_ id: Int, _ preview: PlanPreview) {
    if pending?.id == id { pending?.preview = preview }
  }

  /// An ask answered; dropped unless it is the one running.
  public mutating func land(_ id: Int, _ plan: Plan) {
    if pending?.id == id {
      landed = Landed(id: id, plan: plan)
      pending = nil
    }
  }

  /// An ask failed or was overtaken; only the running one's flag clears.
  public mutating func fail(_ id: Int) {
    if pending?.id == id { pending = nil }
  }

  /// The trip closed: everything goes.
  public mutating func clear() {
    self = PlanState()
  }

  /// Whether nothing is held or asked.
  public var isEmpty: Bool { landed == nil && pending == nil && capturedAt == nil }
}

/// The minute a departure falls in; asks in the same minute plan alike (the web's `planClock`).
public func planMinute(_ epochMs: Int64) -> Int64 {
  Int64((Double(epochMs) / 60_000).rounded(.down))
}

/// Everything a plan depends on; a plan is asked whenever it changes (design 2.6).
public struct PlanAsk: Equatable, Sendable {
  /// Where the trip starts.
  public let start: LatLng
  /// Where it goes.
  public let dest: LatLng
  /// The lens id.
  public let lens: String
  /// The switches.
  public let toggles: Toggles
  /// The pollen legend's switched-off trees, sorted; empty unless the lens prices pollen.
  public let pollenOff: [String]

  /// The ask for these ends and lens; the pollen switches count only for a lens that prices
  /// pollen.
  public init(
    start: LatLng, dest: LatLng, lens: String, toggles: LensToggles, pollenOff: Set<String>,
    pricesPollen: Bool
  ) {
    self.start = start
    self.dest = dest
    self.lens = lens
    self.toggles = toggles.core
    self.pollenOff = pricesPollen ? pollenOff.sorted() : []
  }

  /// Whether this ask, following `previous`, takes a new departure: anything but the pollen
  /// trees changed, as the web recaptures on an end, lens or switch but not for the trees.
  public func recaptures(after previous: PlanAsk?) -> Bool {
    guard let previous else { return true }
    return previous.start != start || previous.dest != dest || previous.lens != lens
      || previous.toggles != toggles
  }

  /// Whether going from `previous` to this ask un-chooses the chosen card: the lens or a switch
  /// changed.
  public func unchooses(after previous: PlanAsk?) -> Bool {
    guard let previous else { return false }
    return previous.lens != lens || previous.toggles != toggles
  }
}

extension LensToggles {
  /// The switches as the core takes them.
  public var core: Toggles {
    let coreSun: AppCore.Sun =
      switch sun {
      case .sun: .sun
      case .shade: .shade
      case .neutral: .neutral
      }
    let coreHills: AppCore.Hills =
      switch hills {
      case .any: .any
      case .some: .some
      case .none: .none
      }
    let coreFamiliar: AppCore.Familiar =
      switch familiar {
      case .familiar: .familiar
      case .new: .new
      case .neutral: .neutral
      }
    return Toggles(sun: coreSun, hills: coreHills, ferries: ferries, familiar: coreFamiliar)
  }

  /// These switches with a link's laid over them.
  public func with(sun: AppCore.Sun?, hills: AppCore.Hills?, ferries: Bool?) -> LensToggles {
    var next = self
    switch sun {
    case .sun: next.sun = .sun
    case .shade: next.sun = .shade
    case .neutral: next.sun = .neutral
    case nil: break
    }
    // Unwrapped first: on an optional, `.none` would match a missing switch.
    if let hills {
      switch hills {
      case .any: next.hills = .any
      case .some: next.hills = .some
      case .none: next.hills = .none
      }
    }
    if let ferries { next.ferries = ferries }
    return next
  }
}

/// What the plans do when the ask changes.
public enum PlanStep: Equatable, Sendable {
  /// Nothing: the plan on screen still answers, or no new one can be asked.
  case keep
  /// The destination went: everything goes.
  case clear
  /// A new plan is asked.
  case ask
}

/// What going from `previous` to `next` does, as the web's lens deck: everything goes only once
/// the destination does (`hasDest` false); an ask gone for any other reason (the start vanished,
/// an end outside the region) keeps the plan that landed.
public func planStep(previous: PlanAsk?, next: PlanAsk?, hasDest: Bool) -> PlanStep {
  if next == nil {
    hasDest ? .keep : .clear
  } else if next == previous {
    .keep
  } else {
    .ask
  }
}

/// The winds the last pollen-pricing plan was made with, as the web's `routedWinds`: a forecast
/// landing plans again only when the winds at that plan's start change.
public struct RoutedWinds<Winds: Equatable> {
  private var read: (() -> Winds)?
  private var routed: Winds?

  /// No plan made yet.
  public init() {}

  /// A plan landed, made with `winds`; `read` reads them again at its start, nil for a plan that
  /// prices no pollen. True when a forecast that landed while it planned has changed them already.
  public mutating func planned(_ winds: Winds, read: (() -> Winds)?) -> Bool {
    self.read = read
    routed = winds
    return landed()
  }

  /// The plan was dropped: no forecast plans it again.
  public mutating func forget() {
    read = nil
    routed = nil
  }

  /// A forecast landed: whether the plan's winds changed, which are then kept as its own.
  public mutating func landed() -> Bool {
    guard let read else { return false }
    let now = read()
    if now == routed {
      return false
    } else {
      routed = now
      return true
    }
  }
}

/// A chosen card's index while the plan has that card, else nil (the web's `clampSelection`).
public func clampSelection(_ selected: Int?, count: Int) -> Int? {
  if let selected, selected >= 0, selected < count {
    selected
  } else {
    nil
  }
}

/// Where a shared link lands (design 2.11): its region, its camera, and whether the camera
/// follows the location afterwards.
public struct LinkLanding: Sendable {
  /// The link's region: its `city`, else the region nearest `to`, else nearest `pin`; nil when
  /// it names none of them.
  public let region: Region?
  /// The camera's center and tile zoom: the link's `at` as it is, else the pin at tile zoom 16.
  public let camera: (center: LatLng, tileZoom: Double)?
  /// Whether the camera was the link's own `at`, which the landing route never re-frames.
  public let ownCamera: Bool
  /// Whether the link names a place or a camera, which turns following off.
  public let placesView: Bool

  /// The tile zoom a link with only a pin is shown at.
  public static let pinZoom = 16.0

  /// Where `link` lands among `regions`.
  public init(_ link: LinkState, regions: Regions) {
    region =
      link.region.flatMap(regions.region) ?? link.dest.map(regions.nearest)
      ?? link.pin.map(regions.nearest)
    if let at = link.camera {
      camera = (LatLng(lat: at.lat, lng: at.lng), at.tileZoom)
      ownCamera = true
    } else if let pin = link.pin {
      camera = (pin, Self.pinZoom)
      ownCamera = false
    } else {
      camera = nil
      ownCamera = false
    }
    placesView =
      link.start != nil || link.dest != nil || link.pin != nil || link.camera != nil
  }
}

/// Reads a shared link, or a bare `#…` hash as a debug launch passes it.
public func readLink(_ text: String) -> LinkState? {
  let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
  return decodeLink(url: trimmed.hasPrefix("#") ? "https://scenic.hafa.cc/\(trimmed)" : trimmed)
}

extension TripText {
  /// Under the fields when an end is too far from any street.
  public static let tooFar = "That point is more than 300 m from a walkable street."
  /// Under the fields when the ends share no street, or the plan found nothing.
  public static let disconnected =
    "No walkable connection in the street data — likely separated by water."
  /// Under the fields when the routing data couldn't be fetched or read.
  public static let loadFailed = "Couldn't load the routing data. Check your connection."
  /// Above the cards when no subway timetable could be read, so they leave the subway out.
  public static let subwayMissing =
    "Subway times didn't load, so these routes leave out the subway."
  /// The warning's button, which plans again.
  public static let tryAgain = "Try again"
  /// Said when a re-plan starts over cards.
  public static let recomputing = "Recomputing"

  /// The one red line a failed plan shows; nil for one that was overtaken.
  public static func planError(_ error: Error, in region: Region) -> String? {
    switch error as? ScenicError {
    case .OutsideRegion: outside(region)
    case .StartTooFar, .DestTooFar: tooFar
    case .Disconnected: disconnected
    case .Cancelled: nil
    default: loadFailed
    }
  }

  /// Said when a plan lands.
  public static func routesFound(_ count: Int) -> String { "\(count) routes found" }

  /// The line under the ghost row while the region's streets download.
  public static func gettingStreets(_ region: Region, received: UInt64, total: UInt64) -> String {
    let megabytes = { (bytes: UInt64) in String(format: "%.1f", Double(bytes) / 1_000_000) }
    return
      "Getting \(region.inSentence)'s streets · \(megabytes(received)) of \(megabytes(total)) MB"
  }
}

extension DirectionRow {
  /// The web's glyph for the row (`C/maneuvers.ts`), named as the app's image asset is.
  public var glyph: String {
    switch kind {
    case .landmark: "MdAccountBalance"
    case .art: "MdPalette"
    case .cross: "MdSwapHoriz"
    case .arrive: "MdFlag"
    case .ferry: "MdDirectionsBoat"
    case .wait: "MdAccessTime"
    case .station:
      switch station {
      case .alight: "MdLogout"
      case .change: "MdTransferWithinAStation"
      default: door == .elevator ? "MdElevator" : "MdStairs"
      }
    case .continue: "MdArrowUpward"
    case .turn:
      switch turn {
      case .left: "MdTurnLeft"
      case .right: "MdTurnRight"
      case .slightLeft: "MdTurnSlightLeft"
      case .slightRight: "MdTurnSlightRight"
      case .around: "MdUTurnLeft"
      case nil: "MdOutlineDirectionsWalk"
      }
    default: "MdOutlineDirectionsWalk"
    }
  }
}
