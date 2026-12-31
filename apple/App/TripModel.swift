import AppCore
import SwiftUI

/// A search field of the sheet.
enum TripField: Hashable {
  /// The idle sheet's "Where to?", which drops the search pin.
  case idle
  /// The routing card's start.
  case start
  /// The routing card's destination.
  case dest

  /// The end a pick in this field sets.
  var end: PointRole {
    switch self {
    case .idle: .pin
    case .start: .start
    case .dest: .dest
    }
  }
}

/// The sheet's spacing in its own points; a sheet short of full height is drawn at 0.96 of them.
enum SheetMetrics {
  /// From the last thing in the sheet to its bottom edge: 26 points on screen, 34 above the
  /// screen's own.
  static let bottomGap: CGFloat = 27
  /// ``bottomGap`` at full height, where the sheet's edge is the screen's.
  static let fullGap: CGFloat = 34
  /// What a list leaves under its last row by itself.
  static let listFoot: CGFloat = 12
  /// From the sheet's top edge to the lens row.
  static let top: CGFloat = 20
  /// Between the sheet's rows.
  static let spacing: CGFloat = 12
  /// The shortest detent the system draws as the normal floating sheet; under it the sheet
  /// narrows and curves tighter.
  static let shortestDetent: CGFloat = 101

  /// The room for the home indicator, which the system adds under every detent; 0 on a phone
  /// with a home button. Never read it in a view's body: asking the window for it there, while the
  /// app launches, stops the view from updating.
  @MainActor static var homeInset: CGFloat {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let window = scenes.compactMap(\.keyWindow).first ?? scenes.flatMap(\.windows).first
    return window?.safeAreaInsets.bottom ?? 34
  }

  /// The least height of a field, the pick hint and the minimized directions at `textSize`: 44
  /// points until the minimized row's two lines need more.
  static func row(at textSize: DynamicTypeSize) -> CGFloat {
    textSize.isAccessibilitySize ? 52 : 44
  }

  /// The detent that ends ``bottomGap`` under content whose foot is `bottom` points down the sheet.
  @MainActor static func detent(endingAt bottom: CGFloat) -> CGFloat {
    max(shortestDetent, (bottom + bottomGap - homeInset).rounded(.up))
  }

  /// The detent of the lens row over one ``row(at:)``.
  @MainActor static func peek(at textSize: DynamicTypeSize) -> CGFloat {
    detent(endingAt: peekBottom(at: textSize))
  }

  /// The detent of the lens row, the field and "Get directions".
  @MainActor static func found(at textSize: DynamicTypeSize) -> CGFloat {
    // The system's button pads its label by 7 points above and below.
    let label = UIFont.preferredFont(
      forTextStyle: .body, compatibleWith: traits(min(textSize, .accessibility1))
    ).lineHeight
    return detent(endingAt: peekBottom(at: textSize) + spacing + max(32, label) + 14)
  }

  /// The detent of the lens row, both fields and "Finding routes…" with its spinner.
  @MainActor static func finding(at textSize: DynamicTypeSize) -> CGFloat {
    let line = UIFontMetrics(forTextStyle: .body).scaledValue(
      for: 17, compatibleWith: traits(textSize))
    return detent(
      endingAt: peekBottom(at: textSize) + 8 + row(at: textSize) + spacing + 30 + line)
  }

  private static func peekBottom(at textSize: DynamicTypeSize) -> CGFloat {
    let lenses = UIFontMetrics(forTextStyle: .body).scaledValue(
      for: 32, compatibleWith: traits(min(textSize, .xxxLarge)))
    return top + lenses + spacing + row(at: textSize)
  }

  private static func traits(_ textSize: DynamicTypeSize) -> UITraitCollection {
    UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(textSize))
  }
}

/// The sheet's heights (design 2.0).
enum SheetDetent {
  /// The lens row and one 44 point row.
  static let peek = PresentationDetent.custom(PeekDetent.self)
  /// The lens row, the field and "Get directions".
  static let found = PresentationDetent.custom(FoundDetent.self)
  /// A trip's fields and "Finding routes…", which it opens at.
  static let finding = PresentationDetent.custom(FindingDetent.self)
  /// A chosen card's directions.
  static let half = PresentationDetent.fraction(0.5)
  /// A field being typed in.
  static let full = PresentationDetent.large
}

/// The lens row and a field, with the home indicator's room under them.
private struct PeekDetent: CustomPresentationDetent {
  static func height(in context: Context) -> CGFloat? {
    let textSize = context.dynamicTypeSize
    return MainActor.assumeIsolated { SheetMetrics.peek(at: textSize) }
  }
}

/// The lens row, both fields and "Finding routes…", with the home indicator's room under them.
private struct FindingDetent: CustomPresentationDetent {
  static func height(in context: Context) -> CGFloat? {
    let textSize = context.dynamicTypeSize
    return MainActor.assumeIsolated { SheetMetrics.finding(at: textSize) }
  }
}

/// The lens row, a field and "Get directions", with the home indicator's room under them.
private struct FoundDetent: CustomPresentationDetent {
  static func height(in context: Context) -> CGFloat? {
    let textSize = context.dynamicTypeSize
    return MainActor.assumeIsolated { SheetMetrics.found(at: textSize) }
  }
}

/// The active region's place index, opened off the main thread.
enum IndexState {
  /// Not asked for yet.
  case waiting
  /// Being read through the store: bytes received of the two files, and their total once known.
  case loading(received: UInt64, total: UInt64?)
  /// Ready to search.
  case ready(PlaceSearch)
  /// Couldn't be read; the next focus or lookup asks again.
  case failed
}

/// What a plan depends on that the lens row and legends hold.
struct PlanInputs: Equatable {
  /// The lens shown, whose id a plan takes.
  let lens: String
  /// The switches.
  let toggles: LensToggles
  /// The pollen legend's switched-off trees.
  let pollenOff: Set<String>
  /// Whether the lens prices pollen, so the trees count and a forecast may plan again.
  let pricesPollen: Bool
}

/// The `route` and `trip-markers` features the trip draws, with an id that changes with them.
struct RouteDrawing: Equatable {
  /// No route.
  static let empty = RouteDrawing(id: 0, route: emptyCollection, markers: emptyCollection)
  private static let emptyCollection = Data(#"{"type":"FeatureCollection","features":[]}"#.utf8)

  /// Changes whenever the features do.
  let id: Int
  /// The `route` source's GeoJSON.
  let route: Data
  /// The badges, station dots and change marks.
  let markers: Data

  static func == (lhs: RouteDrawing, rhs: RouteDrawing) -> Bool { lhs.id == rhs.id }
}

/// The trip's state on the main page: the region and camera, the search fields and their rows,
/// the ends and the search pin, the pick-on-map button, following the location, the sheet's
/// height, and the trip's plans: their cards, the route on the map, a chosen card's directions,
/// its progress and its Google Maps link. It applies the web's rules (design 2.2 to 2.12); the
/// endpoint rules themselves are ``TripEndpoints``', the plan bookkeeping ``PlanState``'s.
@MainActor
@Observable
final class TripModel {
  /// The tile zoom a found place or the first fix is shown at, at least.
  static let locatedZoom = 16.0
  /// How long after a region shows its place index is read, unless a field asks sooner.
  static let indexDelay = Duration.seconds(2)

  /// Every region.
  let regions: Regions
  /// The active region.
  private(set) var region: Region
  /// The camera's latest asked-for move.
  var camera: CameraMove
  /// Whether the camera follows the location.
  private(set) var following: Bool
  /// The ends and the search pin.
  private(set) var endpoints = TripEndpoints()
  /// The region's place index.
  private(set) var index: IndexState = .waiting
  /// What each field holds while it is being edited; absent, the field shows its label.
  private(set) var drafts: [TripField: String] = [:]
  /// Each field's search list.
  private(set) var answers: [TripField: SearchAnswer] = [:]
  /// The field being typed in.
  private(set) var focused: TripField?
  /// The field whose pick-on-map button is armed.
  private(set) var armed: TripField?
  /// The sheet's height.
  var detent = SheetDetent.peek
  /// The sheet's measured height in points, capped at half the screen, for the attribution.
  private(set) var sheetHeight: CGFloat = SheetMetrics.shortestDetent
  /// The tallest the sheet grows, half the screen, which a route is framed above.
  @ObservationIgnored private(set) var sheetCap: CGFloat = 437
  /// The routing sheet's height that ends at its last row, every card shown, as the web's card
  /// does; nil until it is laid out.
  private(set) var routingFit: CGFloat?
  /// The plans: the one on screen and the one being asked for.
  private(set) var plan = PlanState<Trip>()
  /// The landed plan's cards, best first.
  private(set) var cards: [RouteCard] = [] {
    didSet { cardsVersion += 1 }
  }
  /// Which set of cards ``cards`` is, counted from the first.
  private(set) var cardsVersion = 0
  /// The chosen card's index; nil while every card is offered.
  private(set) var chosen: Int?
  /// How many pins taps on the map have dropped, bumped for the sheet's tap back.
  private(set) var pinTaps = 0
  /// The red line under the fields from the last plan; nil when it found routes or was overtaken.
  private(set) var planError: String?
  /// Bytes of the region's streets received and their total, while they download.
  private(set) var streets: (received: UInt64, total: UInt64)?
  /// The factors the open router's graph answers; nil until one is open in this region.
  private(set) var factors: [String]?
  /// The chosen card's turn list.
  private(set) var directions: [DirectionRow] = []
  /// Where the fix is along the chosen card's route, within 60 m of it.
  private(set) var progress: TripProgress?
  /// The chosen card's Google Maps link, once its waypoints are planned.
  private(set) var googleURL: URL?
  /// What the map draws for the trip.
  private(set) var drawing = RouteDrawing.empty
  /// Whether a marker is being dragged, which shows the cards as re-planning.
  private(set) var dragging = false

  @ObservationIgnored private let store: Store
  @ObservationIgnored private let overlays: Overlays
  @ObservationIgnored private let location: LocationFeed
  @ObservationIgnored private let debouncer = Debouncer()
  @ObservationIgnored private let settle = Debouncer(delay: .milliseconds(250))
  @ObservationIgnored private var cardsBottom: CGFloat = 0
  @ObservationIgnored private var routingBottom: CGFloat = 0
  @ObservationIgnored private var linkedCity: Bool
  @ObservationIgnored private var placedFirstFix = false
  @ObservationIgnored private var lastCenter: LatLng?
  @ObservationIgnored private var lastTileZoom: Double?
  @ObservationIgnored private var detentBeforeTyping: PresentationDetent?
  @ObservationIgnored private var sheetKey = ""
  // The heights of the states just left.
  private var lingering: Set<PresentationDetent> = []
  @ObservationIgnored private var offered: Set<PresentationDetent> = [SheetDetent.peek]
  @ObservationIgnored private var lingerTask: Task<Void, Never>?
  @ObservationIgnored private var indexTask: Task<Void, Never>?
  @ObservationIgnored private var received: [String: (UInt64, UInt64?)] = [:]
  @ObservationIgnored private var queries: [TripField: Int] = [:]
  @ObservationIgnored private var lastEnds = TripEndpoints()
  @ObservationIgnored private let planner: TripPlanner
  @ObservationIgnored private let fixedEpochMs: Int64?
  @ObservationIgnored private var inputs: PlanInputs?
  @ObservationIgnored private var lastAsk: PlanAsk?
  @ObservationIgnored private var asks = 0
  @ObservationIgnored private var drawings = 0
  @ObservationIgnored private var chosenRequest = 0
  @ObservationIgnored private var framedDest: LatLng?
  @ObservationIgnored private var winds = RoutedWinds<[Wind?]>()
  // A link's q= not yet resolved, looked up again in each region entered until it is.
  @ObservationIgnored private var shared: String?
  @ObservationIgnored private var sharedLookups = 0
  @ObservationIgnored private var cardsRequest = 0
  @ObservationIgnored private var progressRequest = 0
  @ObservationIgnored private var peekOnChoose: Bool
  @ObservationIgnored private let dumpsCards: Bool
  /// Whether the map is dark, for the cards' pills and the route's colors.
  @ObservationIgnored var dark = false {
    didSet { if dark != oldValue { themeChanged() } }
  }

  /// A trip in the region and at the camera a launch names, with the link's ends set.
  init(
    regions: Regions, store: Store, overlays: Overlays, location: LocationFeed,
    launch: LaunchOptions
  ) {
    self.regions = regions
    self.store = store
    self.overlays = overlays
    self.location = location
    planner = TripPlanner(store: store, overlays: overlays)
    peekOnChoose = launch.detent == "peek"
    dumpsCards = launch.dumpCards
    let link = launch.link
    let landing = link.map { LinkLanding($0, regions: regions) }
    // The region comes from the link, then its places; with none, the first fix picks it.
    let named = landing?.region ?? launch.region.flatMap(regions.region)
    linkedCity = named != nil
    let region = named ?? regions.cities[0]
    self.region = region
    planner.enter(region.id)
    fixedEpochMs = launch.epochMs(timeZone: region.timeZone)
    let at =
      landing?.camera ?? launch.camera.map { (LatLng(lat: $0.lat, lng: $0.lng), $0.tileZoom) }
    if let (center, tileZoom) = at {
      let pinOnly = landing?.camera != nil && landing?.ownCamera == false
      camera = CameraMove(
        center: center, tileZoom: tileZoom,
        bottomInset: pinOnly ? SheetMetrics.found(at: .large) : 0)
    } else {
      camera = CameraMove(center: region.centerPoint, tileZoom: regions.cityZoom)
    }
    following = launch.location && landing?.placesView != true && at == nil
    if let link {
      place(link, ownCamera: landing?.ownCamera == true)
    }
    scheduleIndex()
    if let query = link?.query { openShared(query) }
    if let query = launch.query {
      focus(.idle)
      type(.idle, query)
    }
    changed()
  }

  // A link's places, its chosen card and its own camera, which the landing route keeps.
  private func place(_ link: LinkState, ownCamera: Bool) {
    if let start = link.start { endpoints.drop(.start, at: start) }
    if let pin = link.pin { endpoints.drop(.pin, at: pin) }
    if let dest = link.dest { endpoints.drop(.dest, at: dest) }
    chosen = link.alt.map(Int.init)
    if ownCamera { framedDest = link.dest }
  }

  /// A link opened while the app runs, or pasted into a field: its region, camera and places
  /// replace the trip's.
  func open(_ link: LinkState) {
    let landing = LinkLanding(link, regions: regions)
    forgetShared()
    commit()
    armed = nil
    // As at launch: a link's region holds against the first fix.
    linkedCity = landing.region != nil
    if let next = landing.region { enter(next) }
    endpoints.close()
    endpoints.clearPin()
    if let (center, tileZoom) = landing.camera {
      camera = CameraMove(
        center: center, tileZoom: tileZoom,
        bottomInset: landing.ownCamera ? 0 : SheetMetrics.found(at: .large))
    }
    if landing.placesView { following = false }
    changed()
    lastEnds = TripEndpoints()
    place(link, ownCamera: landing.ownCamera)
    changed()
    if let query = link.query { openShared(query) }
  }

  // The web's shared query: an exact door at the top is routed to at once; otherwise routing
  // opens and the destination's search shows the first reading's rows. Until a lookup answers or
  // a destination is chosen, each region entered looks it up again.
  private func openShared(_ text: String) {
    shared = text
    lookUpShared()
  }

  private func lookUpShared() {
    guard let text = shared else { return }
    sharedLookups += 1
    let lookup = sharedLookups
    switch index {
    case .waiting, .loading:
      // Looked up again once the index opens.
      openIndex()
    case .failed:
      sharedFound(nil, asked: text)
    case .ready(let places):
      let center = rankingCenter
      Task.detached(priority: .userInitiated) {
        let found = places.resolveShared(text: text, title: nil, center: center)
        await MainActor.run { [weak self] in
          guard let self, self.sharedLookups == lookup else { return }
          self.sharedFound(found, asked: text)
        }
      }
    }
  }

  private func sharedFound(_ found: SharedDestination?, asked: String) {
    if found != nil { shared = nil }
    if let exact = found?.exact {
      if focused == .dest { commit() }
      endpoints.set(
        .dest, TripPlace(point: LatLng(lat: exact.lat, lng: exact.lng), label: exact.text))
      changed()
    } else {
      endpoints.openRouting()
      changed()
      focus(.dest)
      drafts[.dest] = found?.query ?? found?.text ?? asked
      search(.dest)
    }
  }

  // The reader set the destination: a shared query still being looked up no longer overwrites it.
  private func forgetShared() {
    shared = nil
    sharedLookups += 1
  }

  /// The heights the sheet takes now: those it offers and those it is leaving.
  var detents: Set<PresentationDetent> { Set(detentSteps).union(lingering) }

  // Keeps the heights just left on offer while the sheet moves off them. Taken away with the
  // sheet still at one, the system drops it to its lowest before it grows.
  private func linger() {
    let steps = Set(detentSteps)
    guard steps != offered else { return }
    lingering.formUnion(offered)
    offered = steps
    lingerTask?.cancel()
    lingerTask = Task { [weak self] in
      try? await Task.sleep(for: .milliseconds(700))
      guard !Task.isCancelled, let self else { return }
      // A drag can have ended at one of them.
      if !detentSteps.contains(detent) { detent = enteringDetent }
      lingering = []
    }
  }

  /// The heights the sheet offers now, lowest first.
  var detentSteps: [PresentationDetent] {
    if focused != nil {
      [SheetDetent.full]
    } else if armed != nil {
      [SheetDetent.peek]
    } else if endpoints.routing, chosen != nil {
      [SheetDetent.peek, SheetDetent.half, SheetDetent.full]
    } else if endpoints.routing {
      [SheetDetent.peek, routingDetent]
    } else if endpoints.pin != nil {
      [SheetDetent.found]
    } else {
      [SheetDetent.peek]
    }
  }

  /// Moves the sheet one height up, or down when `up` is false; false when there is none.
  @discardableResult
  func stepSheet(up: Bool) -> Bool {
    let steps = detentSteps
    let next = (steps.firstIndex(of: detent) ?? 0) + (up ? 1 : -1)
    guard steps.indices.contains(next) else { return false }
    detent = steps[next]
    return true
  }

  private var enteringDetent: PresentationDetent {
    if focused != nil {
      SheetDetent.full
    } else if armed != nil {
      SheetDetent.peek
    } else if endpoints.routing, chosen != nil {
      SheetDetent.half
    } else if endpoints.routing {
      routingDetent
    } else if endpoints.pin != nil {
      SheetDetent.found
    } else {
      SheetDetent.peek
    }
  }

  // Tall enough for every row and card once measured; for "Finding routes…" until then.
  private var routingDetent: PresentationDetent {
    routingFit.map { PresentationDetent.height($0) } ?? SheetDetent.finding
  }

  /// The sheet was laid out `height` points tall over the home indicator, on a screen `screen`
  /// points tall.
  func sheetMeasured(height: CGFloat, screen: CGFloat) {
    sheetCap = screen / 2
    sheetHeight = min(height, max(sheetCap, routingFit ?? 0))
  }

  /// The cards' list starts `top` points down the sheet and its cards take `content`, with the
  /// gap under the last.
  func cardsMeasured(top: CGFloat, content: CGFloat) {
    guard content > 0 else { return }
    cardsBottom = top + content
    fitCards()
  }

  /// The routing rows end `bottom` points down the sheet's content; with cards, the list fills
  /// the sheet and the cards' own measure counts instead.
  func routingMeasured(bottom: CGFloat) {
    routingBottom = bottom
    fitCards()
  }

  // The sheet's height that ends under the last row, taken once the sheet has settled. While
  // routes load it only grows, so it never dips between two of them.
  private func fitCards() {
    settle.schedule { [weak self] in
      guard let self, endpoints.routing, chosen == nil, focused == nil, armed == nil,
        detent == routingDetent
      else { return }
      let bottom = cards.isEmpty ? routingBottom : cardsBottom - SheetMetrics.bottomGap
      let fit = SheetMetrics.detent(endingAt: bottom)
      let loading = plan.pending != nil || findingRoutes
      if let routingFit {
        guard loading ? fit - routingFit >= 1 : abs(fit - routingFit) >= 1 else { return }
      }
      routingFit = fit
      detent = routingDetent
      linger()
    }
  }

  // A new kind of state enters at its own height; within one, the sheet stays where it was.
  private func syncDetent() {
    let key =
      "\(focused.map { "\($0)" } ?? "-") \(armed.map { "\($0)" } ?? "-") \(endpoints.routing) \(endpoints.pin != nil) \(chosen != nil)"
    if !endpoints.routing { routingFit = nil }
    if key != sheetKey {
      sheetKey = key
      if focused == nil, let before = detentBeforeTyping, detentSteps.contains(before) {
        detent = before
      } else {
        detent = enteringDetent
      }
      if focused == nil { detentBeforeTyping = nil }
    } else if !detentSteps.contains(detent) {
      detent = enteringDetent
    }
    linger()
  }

  /// A lens or switch changed: a routing sheet at its peek comes back up.
  func lensChanged() {
    if endpoints.routing, detent == SheetDetent.peek, armed == nil {
      detent = enteringDetent
    }
  }

  /// The one red line under the fields while routing: an end outside the region, or why the
  /// last plan found nothing.
  var error: String? {
    guard endpoints.routing else { return nil }
    if let start = endpoints.start, let dest = endpoints.dest?.point,
      !region.contains(start) || !region.contains(dest)
    {
      return TripText.outside(region)
    } else {
      return planError
    }
  }

  /// Whether the routing card waits on a start.
  var waitsForStart: Bool { endpoints.routing && endpoints.dest != nil && !endpoints.hasStart }

  /// Whether the ghost row shows: a plan is being asked for with no cards to hold.
  var findingRoutes: Bool {
    endpoints.routing && endpoints.dest != nil && endpoints.hasStart && error == nil
      && cards.isEmpty && (plan.pending != nil || inputs == nil)
  }

  /// The ghost row's line: the first route's summary once found.
  var findingLine: String { plan.pending?.preview?.line ?? TripText.finding }

  /// Whether the landed cards leave the subway out because no subway timetable could be read.
  var subwayMissing: Bool { landedTrip?.transitMissing() ?? false }

  /// Plans again, which reads a subway timetable that failed again.
  func retry() { ask() }

  /// Whether the cards show as re-planning: dimmed, untappable, under a moving bar.
  var replanning: Bool { !cards.isEmpty && (plan.pending != nil || dragging) }

  /// The card drawn as selected: the chosen one, else the most scenic.
  var highlighted: Int { chosen ?? 0 }

  /// Whether a card is chosen, so its directions are open and the walk is followed.
  var walking: Bool { endpoints.routing && chosenCard != nil }

  /// The chosen card, while its plan is on screen.
  var chosenCard: RouteCard? { chosen.flatMap { cards.indices.contains($0) ? cards[$0] : nil } }

  /// Whether the start field offers "My location": a usable fix exists.
  var offersMyLocation: Bool { endpoints.live != nil }

  /// What a field shows: its draft while edited, else its end's label.
  func text(_ field: TripField) -> String {
    if let draft = drafts[field] {
      draft
    } else {
      switch field {
      case .idle: endpoints.pin?.label ?? ""
      case .start: endpoints.startText
      case .dest: endpoints.dest?.label ?? ""
      }
    }
  }

  /// Whether a field's clear button shows: it holds something.
  func canClear(_ field: TripField) -> Bool {
    switch field {
    case .idle: endpoints.pin != nil
    case .start: endpoints.manualStart != nil
    case .dest: endpoints.dest != nil
    }
  }

  /// A field gained focus: the sheet goes full and the index is read now.
  func focus(_ field: TripField) {
    guard focused != field else { return }
    if focused == nil { detentBeforeTyping = detent }
    focused = field
    armed = nil
    openIndex()
    syncDetent()
  }

  /// "Cancel": typing ends, its words go, and the sheet goes back.
  func cancelTyping() {
    commit()
    syncDetent()
  }

  /// Called with a shared link pasted or typed into a field, which is opened instead of searched.
  @ObservationIgnored var onLink: ((LinkState) -> Void)?

  /// Someone typed: the list answers 300 ms after the last keystroke. A shared link pasted in is
  /// opened; one typed is opened on Return, so a half-typed one never lands.
  func type(_ field: TripField, _ text: String) {
    if text.count - (drafts[field]?.count ?? 0) > 1, openLink(in: text) { return }
    drafts[field] = text
    debouncer.schedule { [weak self] in self?.search(field) }
  }

  // Opens a shared link in a field's text, if it is one.
  private func openLink(in text: String) -> Bool {
    guard let link = readLink(text) else { return false }
    if let onLink { onLink(link) } else { open(link) }
    return true
  }

  /// Return: opens a shared link, else picks the first row.
  func submit(_ field: TripField) {
    if openLink(in: drafts[field] ?? "") { return }
    if let first = answers[field]?.rows.first {
      pick(first, in: field)
    }
  }

  /// A row picked: the pin, or an end, at the row with its text as the label.
  func pick(_ row: PlaceRow, in field: TripField) {
    if field == .dest { forgetShared() }
    commit()
    let point = LatLng(lat: row.lat, lng: row.lng)
    endpoints.set(field.end, TripPlace(point: point, label: row.text))
    if field == .idle {
      // Only ever zoomed in to: someone looking at one block isn't pulled back out.
      let zoom = max(lastTileZoom ?? 0, Self.locatedZoom)
      camera = CameraMove(
        center: point, tileZoom: zoom, duration: 0.5, bottomInset: SheetMetrics.found(at: .large))
      following = false
    }
    changed()
  }

  /// "My location": the start is the live fix again.
  func useMyLocation() {
    commit()
    endpoints.clearStart()
    changed()
  }

  /// A field's clear button.
  func clear(_ field: TripField) {
    commit()
    if armed == field { armed = nil }
    switch field {
    case .idle: endpoints.clearPin()
    case .start:
      endpoints.clearStart()
      if location.fix == nil { location.ask() }
    case .dest:
      forgetShared()
      endpoints.clearDest()
    }
    changed()
  }

  /// A field's pick-on-map button: arms it, or disarms it on a second press.
  func arm(_ field: TripField) {
    commit()
    armed = armed == field ? nil : field
    syncDetent()
  }

  /// "Get directions": the pin becomes the destination and routing opens.
  func getDirections() {
    forgetShared()
    endpoints.routeToPin()
    changed()
  }

  /// The swap button.
  func swap() {
    forgetShared()
    armed = nil
    endpoints.swap()
    changed()
  }

  /// The routing card's close button: both ends, the plans and the chosen card go.
  func close() {
    forgetShared()
    commit()
    armed = nil
    chosen = nil
    endpoints.close()
    changed()
  }

  private func commit() {
    debouncer.cancel()
    focused = nil
    drafts = [:]
    answers = [:]
  }

  /// A tap on the map: sets the armed field's end there, if one is armed.
  func mapTapped(at point: LatLng) {
    guard let field = armed else { return }
    armed = nil
    pinTaps += 1
    if field == .dest { forgetShared() }
    endpoints.drop(field.end, at: point)
    changed()
  }

  /// Whether a tap on the map does anything.
  var tapsArmed: Bool { armed != nil }

  /// A marker started or stopped being dragged without a drop.
  func setDragging(_ on: Bool) {
    guard dragging != on else { return }
    dragging = on
    redraw()
  }

  /// A marker was dragged and let go: the route cache goes and the trip is planned again.
  func markerDropped(_ end: PointRole, at point: LatLng) {
    following = false
    dragging = false
    planner.resetCache()
    if end == .dest { forgetShared() }
    endpoints.drop(end, at: point)
    changed()
    redraw()
  }

  /// The camera came to rest: the search ranks from its center, and a view showing exactly one
  /// region makes it the active one.
  func cameraIdle(center: LatLng, tileZoom: Double, view: Region.Bounds) {
    lastCenter = center
    lastTileZoom = tileZoom
    let shown = regions.inView(
      south: view.south, west: view.west, north: view.north, east: view.east)
    if shown.count == 1 {
      enter(shown[0])
    }
  }

  /// One finger moved the map: following stops.
  func userPanned() {
    following = false
  }

  /// The menu's region picker: a cut to its center, following off.
  func pickRegion(_ picked: Region) {
    following = false
    enter(picked)
    camera = CameraMove(center: picked.centerPoint, tileZoom: regions.cityZoom)
  }

  /// Weighs routes by `walks`, or by none.
  func setWalks(_ walks: Walks?) {
    planner.setWalks(walks)
  }

  private func enter(_ next: Region) {
    guard next.id != region.id else { return }
    commit()
    armed = nil
    endpoints.leaveRegion()
    region = next
    planner.enter(next.id)
    inputs = nil
    lastAsk = nil
    closePlan()
    factors = nil
    streets = nil
    index = .waiting
    indexTask?.cancel()
    scheduleIndex()
    endpoints.setLive(routableFix)
    changed()
    lookUpShared()
  }

  private var routableFix: LatLng? {
    location.fix.flatMap { region.contains($0) ? $0 : nil }
  }

  /// A new fix, or none: the live start, the first fix's region and camera, and following.
  func fixChanged() {
    guard let fix = location.fix else {
      endpoints.setLive(nil)
      changed()
      return
    }
    if !placedFirstFix {
      placedFirstFix = true
      placeFirstFix(fix)
    } else if following, region.contains(fix) {
      camera = CameraMove(center: fix, tileZoom: nil, duration: 0.25, bottomInset: sheetInset)
    }
    endpoints.setLive(routableFix)
    changed()
    updateProgress()
  }

  // The web's placeFirstFix: the fix picks the region unless a link named one.
  private func placeFirstFix(_ fix: LatLng) {
    let nearest = regions.nearest(fix)
    if !nearest.contains(fix) {
      if !linkedCity {
        enter(nearest)
        camera = CameraMove(center: nearest.centerPoint, tileZoom: regions.cityZoom)
      }
      following = false
    } else if !linkedCity {
      enter(nearest)
      camera = CameraMove(
        center: fix, tileZoom: Self.locatedZoom, duration: 0.8, bottomInset: sheetInset)
      following = true
    } else if following {
      camera = CameraMove(center: fix, tileZoom: nil, duration: 0.25, bottomInset: sheetInset)
    }
  }

  /// The follow button: with no fix it asks again; a fix outside the region moves the region to
  /// it; else it toggles.
  func tapFollow() {
    guard let fix = location.fix else {
      location.ask()
      following = true
      return
    }
    if !region.contains(fix) {
      enter(regions.nearest(fix))
      following = true
      camera = CameraMove(
        center: fix, tileZoom: Self.locatedZoom, duration: 0.8, bottomInset: sheetInset)
    } else if following {
      following = false
    } else {
      following = true
      camera = CameraMove(center: fix, tileZoom: nil, duration: 0.25, bottomInset: sheetInset)
    }
  }

  /// Whether the follow button shows as on: following with a usable fix.
  var followsFix: Bool { following && routableFix != nil }

  private var sheetInset: Double { Double(sheetHeight) }

  /// Bytes of the index read so far and their total, while it loads.
  var indexProgress: (received: UInt64, total: UInt64?)? {
    if case .loading(let received, let total) = index { (received, total) } else { nil }
  }

  private func scheduleIndex() {
    let id = region.id
    indexTask = Task { [weak self] in
      try? await Task.sleep(for: Self.indexDelay)
      guard !Task.isCancelled, let self, self.region.id == id else { return }
      self.openIndex()
    }
  }

  private func openIndex() {
    switch index {
    case .waiting, .failed: break
    case .loading, .ready: return
    }
    index = .loading(received: 0, total: nil)
    received = [:]
    let (store, id) = (store, region.id)
    let listener = IndexProgress { path, bytes, total in
      Task { @MainActor [weak self] in self?.progressed(id, path, bytes, total) }
    }
    Task.detached(priority: .userInitiated) {
      let opened = try? PlaceSearch.open(store: store, region: id, progress: listener)
      await MainActor.run { [weak self] in self?.indexOpened(id, opened) }
    }
  }

  private func progressed(_ id: String, _ path: String, _ bytes: UInt64, _ total: UInt64?) {
    guard id == region.id, case .loading = index else { return }
    received[path] = (bytes, total)
    let sum = received.values.reduce(UInt64(0)) { $0 + $1.0 }
    let totals = received.values.compactMap(\.1)
    index = .loading(
      received: sum,
      total: totals.count == received.count ? totals.reduce(0, +) : nil)
  }

  private func indexOpened(_ id: String, _ places: PlaceSearch?) {
    guard id == region.id else { return }
    if let places {
      index = .ready(places)
      for field in drafts.keys { search(field) }
      nameDropped()
    } else {
      index = .failed
      for field in drafts.keys where answers[field] == .loading { answers[field] = .failed }
    }
    lookUpShared()
  }

  // The list's answer for what a field holds now; the index is asked for when it isn't there.
  private func search(_ field: TripField) {
    // An answer still coming for this field is for text it no longer holds.
    queries[field, default: 0] += 1
    let text = drafts[field]?.trimmingCharacters(in: .whitespaces) ?? ""
    guard !text.isEmpty else {
      answers[field] = .idle
      return
    }
    switch index {
    case .waiting, .loading:
      answers[field] = .loading
      openIndex()
    case .failed:
      answers[field] = .loading
      openIndex()
    case .ready(let places):
      let (query, center) = (queries[field], rankingCenter)
      Task.detached(priority: .userInitiated) {
        let rows = places.rows(text: text, center: center)
        await MainActor.run { [weak self] in
          guard let self, query == self.queries[field], self.drafts[field] != nil else { return }
          self.answers[field] = .answered(rows)
        }
      }
    }
  }

  private var rankingCenter: LatLng {
    lastCenter.flatMap { region.contains($0) ? $0 : nil } ?? region.centerPoint
  }

  // Names every point set as "Dropped pin" since, reading the index first if it must.
  private func nameDropped() {
    guard case .ready(let places) = index else {
      if !endpoints.unnamed.isEmpty { openIndex() }
      return
    }
    while let item = endpoints.takeUnnamed() {
      Task.detached(priority: .userInitiated) {
        let label = places.reverseLabel(at: item.point)
        await MainActor.run { [weak self] in
          if let label { self?.endpoints.relabel(item.end, at: item.point, label: label) }
        }
      }
    }
  }

  private func changed() {
    if !endpoints.unnamed.isEmpty { nameDropped() }
    syncDetent()
    if TripEndpoints.moved(from: lastEnds, to: endpoints) {
      chosen = nil
      syncDetent()
      lensChanged()
    }
    if endpoints.dest == nil { framedDest = nil }
    lastEnds = endpoints
    planIfAsked()
  }
  /// The lens, switches, pollen trees or wind changed; a lens or switch change un-chooses the
  /// card, and any change a plan depends on plans again.
  func setInputs(_ next: PlanInputs) {
    guard inputs != next else { return }
    inputs = next
    planIfAsked()
  }

  /// "Back to the other routes": un-chooses the card and plans again at the current minute.
  func back() {
    chosen = nil
    syncDetent()
    loadChosen()
    redraw()
    ask()
  }

  /// A card, its badge or (while none is chosen) its line was tapped.
  func choose(_ index: Int) {
    guard cards.indices.contains(index), !replanning else { return }
    chosen = index
    syncDetent()
    if peekOnChoose {
      peekOnChoose = false
      detent = SheetDetent.peek
    }
    loadChosen()
    redraw()
  }

  /// A tap on a faint line chooses its card, only while none is chosen.
  func lineTapped(_ index: Int) {
    if chosen == nil { choose(index) }
  }

  // The ask the trip's state makes now, if both ends exist and nothing is wrong with them.
  private var currentAsk: PlanAsk? {
    guard let inputs, endpoints.routing, let start = endpoints.start,
      let dest = endpoints.dest?.point, region.contains(start), region.contains(dest)
    else { return nil }
    return PlanAsk(
      start: start, dest: dest, lens: inputs.lens, toggles: inputs.toggles,
      pollenOff: inputs.pollenOff, pricesPollen: inputs.pricesPollen)
  }

  // As the web's lens deck: only the destination going clears the plans; an ask gone for any
  // other reason (the start vanished, an end outside the region) keeps the plan that landed.
  private func planIfAsked() {
    let next = currentAsk
    switch planStep(
      previous: lastAsk, next: next, hasDest: endpoints.routing && endpoints.dest != nil)
    {
    case .keep: break
    case .clear:
      lastAsk = nil
      if !plan.isEmpty || planError != nil { closePlan() }
    case .ask:
      guard let next else { return }
      if next.unchooses(after: lastAsk), chosen != nil {
        chosen = nil
        syncDetent()
        loadChosen()
      }
      let recapture = next.recaptures(after: lastAsk)
      lastAsk = next
      ask(recapture: recapture)
    }
  }

  /// A wind forecast landed: a pollen plan whose winds it changed is asked again, at the same
  /// departure, as the web's.
  func windLanded() {
    if winds.landed() { ask(recapture: false) }
  }

  private func closePlan() {
    planner.cancel()
    winds.forget()
    plan.clear()
    cardsRequest += 1
    cards = []
    planError = nil
    streets = nil
    fitCards()
    loadChosen()
    redraw()
  }

  // The departure is now, captured at each ask unless only the trees or the wind changed; the
  // core floors it to the minute.
  private func ask(recapture: Bool = true) {
    guard let ask = currentAsk else { return }
    asks += 1
    let id = asks
    let now = fixedEpochMs ?? Int64(Date.now.timeIntervalSince1970 * 1000)
    let epochMs = recapture ? now : plan.capturedAt ?? now
    plan.capture(epochMs)
    let departure = planMinute(epochMs) * 60_000
    plan.start(id)
    planError = nil
    if !cards.isEmpty {
      AccessibilityNotification.Announcement(TripText.recomputing).post()
    }
    redraw()
    let request = TripRequest(
      start: ask.start, dest: ask.dest, lens: ask.lens, toggles: ask.toggles, epochMs: epochMs,
      pollenOff: ask.pollenOff, dark: dark)
    let regionID = region.id
    planner.plan(
      id, request, in: region,
      opened: { factors in
        Task { @MainActor [weak self] in
          guard let self, self.region.id == regionID else { return }
          self.streets = nil
          if self.factors != factors { self.factors = factors }
        }
      },
      streets: { received, total in
        Task { @MainActor [weak self] in
          guard let self, self.region.id == regionID, let total, total > 0 else { return }
          self.streets = (received, total)
        }
      },
      preview: { preview in
        Task { @MainActor [weak self] in self?.previewed(id, preview) }
      },
      done: { result in
        // The cards are read here, off the main thread, in the theme asked for.
        let cards = (try? result.get())?.cards(dark: request.dark) ?? []
        Task { @MainActor [weak self] in
          self?.planned(id, result, cards: cards, dark: request.dark, departure: departure)
        }
      })
  }

  private func previewed(_ id: Int, _ preview: PlanPreview) {
    guard plan.pending?.id == id else { return }
    plan.preview(id, preview)
    if plan.landed == nil {
      redraw()
      frame(preview.bounds)
    }
  }

  private func planned(
    _ id: Int, _ result: Result<Trip, Error>, cards: [RouteCard], dark: Bool, departure: Int64
  ) {
    guard plan.pending?.id == id else { return }
    switch result {
    case .success(let trip):
      plan.land(id, trip)
      // Read again where the plan read them: its start as snapped to the street, as the web does.
      let (routed, overlays, point) = (trip.winds(), overlays, trip.windPoint())
      let windChanged = winds.planned(
        routed,
        read: routed.isEmpty ? nil : { overlays.routeWinds(at: point, epochMs: departure) })
      cardsRequest += 1
      self.cards = cards
      if dark != self.dark { themeChanged() }
      chosen = clampSelection(chosen, count: cards.count)
      syncDetent()
      if dumpsCards { dump(cards, trip) }
      if cards.isEmpty {
        planError = TripText.disconnected
      } else {
        AccessibilityNotification.Announcement(TripText.routesFound(cards.count)).post()
        let (card, dest) = (UInt32(highlighted), endpoints.dest?.point)
        Task.detached(priority: .userInitiated) {
          let bounds = try? trip.bounds(card: card)
          await MainActor.run { [weak self] in
            // A destination moved meanwhile is framed by its own plan.
            guard let self, let bounds, self.plan.landed?.id == id,
              self.endpoints.dest?.point == dest
            else { return }
            self.frame(bounds)
          }
        }
      }
      if chosen != nil, peekOnChoose {
        peekOnChoose = false
        detent = SheetDetent.peek
      }
      loadChosen()
      // A forecast landed while it planned, after it read its winds.
      if windChanged { ask(recapture: false) }
    case .failure(let error):
      plan.fail(id)
      // As on the web, the plan that landed stays drawn and chosen; the error hides its cards.
      if let text = TripText.planError(error, in: region) { planError = text }
    }
    streets = nil
    fitCards()
    redraw()
  }

  private var landedTrip: Trip? { plan.landed?.plan }

  // A debug launch's record of each landed plan, to hold against the web's numbers.
  private func dump(_ cards: [RouteCard], _ trip: Trip) {
    let rows: [[String: Any]] = cards.map { card in
      [
        "line": card.line, "color": card.color, "time": card.time, "distance": card.distance,
        "legs": card.legs.map { leg -> String in
          switch leg {
          case .rides(let minutes, let lines):
            "\(minutes) on "
              + lines.map { "\($0.text) \($0.color)/\($0.textColor)" }.joined(separator: " ")
          case .ferry(let minutes): "ferry \(minutes)"
          }
        },
        "chips": card.chips.map {
          ["key": $0.key, "label": $0.label, "percent": $0.percent, "best": $0.best]
        },
      ]
    }
    let rowsOf = { (card: Int) in
      ((try? trip.directions(card: UInt32(card), dark: false)) ?? []).map {
        "\($0.text) \($0.figure)"
      }
    }
    let record: [String: Any] = [
      "region": region.id, "cards": rows, "directions": rowsOf(highlighted),
      "link": shareLink()?.absoluteString ?? "",
    ]
    if let data = try? JSONSerialization.data(withJSONObject: record, options: [.sortedKeys]) {
      print("scenic-cards " + String(decoding: data, as: UTF8.self))
    }
  }

  // The route and its markers for what is on screen: the landed cards, else the first route
  // while it is the only one found. The landed cards' GeoJSON is built off the main thread.
  private func redraw() {
    drawings += 1
    if let trip = landedTrip, !cards.isEmpty {
      let chosenCard = chosen.map(UInt32.init)
      let highlighted = UInt32(highlighted)
      let (id, pending, dark) = (drawings, plan.pending != nil || dragging, dark)
      Task.detached(priority: .userInitiated) {
        let drawing = RouteDrawing(
          id: id,
          route: trip.routeFeatures(
            chosen: chosenCard, highlighted: highlighted, pending: pending, dark: dark),
          markers: trip.markerFeatures(chosen: chosenCard, highlighted: highlighted, dark: dark))
        await MainActor.run { [weak self] in
          guard let self, id == self.drawings else { return }
          self.drawing = drawing
        }
      }
    } else if let preview = plan.pending?.preview {
      drawing = RouteDrawing(
        id: drawings, route: preview.features, markers: RouteDrawing.empty.markers)
    } else if drawing != RouteDrawing.empty {
      drawing = RouteDrawing.empty
    }
  }

  // The first route to a new destination is framed; never a re-plan to the same one, a drag, or
  // a destination whose link carried its own camera.
  private func frame(_ bounds: RegionBounds) {
    guard let dest = endpoints.dest?.point, dest != framedDest else { return }
    framedDest = dest
    guard !dragging else { return }
    following = false
    // Framed above the sheet as it will stand once the cards are in, not as the preview finds it.
    camera = CameraMove(fit: bounds, bottomInset: Double(max(sheetCap, routingFit ?? 0)))
  }

  // The landed plan's cards in the new theme, read off the main thread.
  private func themeChanged() {
    if let trip = landedTrip {
      cardsRequest += 1
      let (request, dark) = (cardsRequest, dark)
      Task.detached(priority: .userInitiated) {
        let cards = trip.cards(dark: dark)
        await MainActor.run { [weak self] in
          guard let self, request == self.cardsRequest else { return }
          self.cards = cards
          self.loadChosen()
        }
      }
    }
    redraw()
  }

  // The chosen card's turn list and Google Maps link, read off the main thread.
  private func loadChosen() {
    chosenRequest += 1
    let request = chosenRequest
    directions = []
    progress = nil
    googleURL = nil
    guard let trip = landedTrip, let chosen, cards.indices.contains(chosen) else { return }
    let (card, dark) = (UInt32(chosen), dark)
    Task.detached(priority: .userInitiated) {
      let rows = (try? trip.directions(card: card, dark: dark)) ?? []
      await MainActor.run { [weak self] in
        guard let self, request == self.chosenRequest else { return }
        self.directions = rows
        self.updateProgress()
      }
    }
    Task.detached(priority: .utility) {
      let url = (try? trip.googleMapsUrl(card: card)).flatMap(URL.init(string:))
      await MainActor.run { [weak self] in
        guard let self, request == self.chosenRequest else { return }
        self.googleURL = url
      }
    }
  }

  // Off the main thread: the core reads the card's directions under their lock.
  private func updateProgress() {
    progressRequest += 1
    guard let trip = landedTrip, let chosen, !directions.isEmpty, let fix = location.fix else {
      if progress != nil { progress = nil }
      return
    }
    let (request, card) = (progressRequest, UInt32(chosen))
    Task.detached(priority: .userInitiated) {
      let next = (try? trip.progress(card: card, at: fix)) ?? nil
      await MainActor.run { [weak self] in
        guard let self, request == self.progressRequest, next != self.progress else { return }
        self.progress = next
      }
    }
  }

  /// The link to this view: the ends, the pin, the lens and switches, the chosen card, the
  /// camera and region, and the pollen trees switched off for a lens that prices pollen.
  func shareLink() -> URL? {
    guard let inputs else { return nil }
    let center = lastCenter ?? camera.center
    let tileZoom = lastTileZoom ?? camera.tileZoom ?? regions.cityZoom
    let toggles = inputs.toggles.core
    let state = LinkState(
      start: endpoints.manualStart?.point, dest: endpoints.dest?.point,
      pin: endpoints.pin?.point, lens: inputs.lens, alt: chosen.map(UInt32.init),
      sun: toggles.sun, hills: toggles.hills, ferries: toggles.ferries,
      camera: LinkCamera(lat: center.lat, lng: center.lng, tileZoom: tileZoom),
      region: region.id, pollenOff: inputs.pricesPollen ? inputs.pollenOff.sorted() : nil,
      query: nil)
    return URL(string: encodeLink(state: state, pricesPollen: inputs.pricesPollen))
  }
}

/// Hands the store's byte counts for the index files to a closure.
private final class IndexProgress: ProgressListener, @unchecked Sendable {
  private let report: @Sendable (String, UInt64, UInt64?) -> Void

  init(_ report: @escaping @Sendable (String, UInt64, UInt64?) -> Void) {
    self.report = report
  }

  func progress(path: String, received: UInt64, total: UInt64?) {
    report(path, received, total)
  }
}
