import AppCore
import Foundation
import Testing

private let union = LatLng(lat: 40.7359, lng: -73.9911)
private let gramercy = LatLng(lat: 40.7420, lng: -73.9800)
private let noon: Int64 = 1_788_364_800_000
private let preview = PlanPreview(
  line: "24 min · 1.2 mi", features: Data(),
  bounds: RegionBounds(south: 0, west: 0, north: 1, east: 1))

private let regions = try! Regions.load(
  from: sharedFile("cities.json"))

private func started(_ id: Int) -> PlanState<Int> {
  var state = PlanState<Int>()
  state.start(id)
  return state
}

/// The web's `plan-state.test.ts`, case for case.
@Suite struct PlanStateTests {
  @Test func aSweepInFlightHoldsThePlanAlreadyOnScreen() {
    var state = started(1)
    state.land(1, 10)
    state.start(2)
    #expect(state.landed?.id == 1)
    #expect(state.pending?.id == 2)
  }

  @Test func landingClearsTheFlagItSet() {
    var state = started(1)
    state.land(1, 10)
    #expect(state.pending == nil)
    #expect(state.landed?.id == 1)
  }

  @Test func aSweepThatAnswersWithNothingClearsTheFlag() {
    var state = started(1)
    state.fail(1)
    #expect(state.pending == nil)
  }

  // The web's reducer on a failed re-plan: the plan on screen stays, to be drawn under the error.
  @Test func aFailedReplanKeepsThePlanThatLanded() {
    var state = started(1)
    state.land(1, 10)
    state.start(2)
    state.fail(2)
    #expect(state.pending == nil)
    #expect(state.landed?.id == 1)
  }

  @Test func aStaleSweepLeavesTheNewerOnesFlagAlone() {
    var newer = started(1)
    newer.start(2)
    var failed = newer
    failed.fail(1)
    #expect(failed.pending?.id == 2)
    var stale = newer
    stale.land(1, 10)
    #expect(stale.pending?.id == 2)
    #expect(stale.landed == nil)
  }

  @Test func aSweepThatLandsAfterTheCardClosedDrawsNothing() {
    var state = started(1)
    state.clear()
    state.land(1, 10)
    #expect(state.isEmpty)
  }

  @Test func onlyTheRunningSweepsOwnPreviewIsDrawn() {
    var state = started(2)
    state.preview(1, preview)
    #expect(state.pending?.preview == nil)
    state.preview(2, preview)
    #expect(state.pending?.preview == preview)
  }

  @Test func aLandingPlanLeavesTheHeldDepartureTimeAlone() {
    var state = PlanState<Int>()
    state.capture(noon)
    state.start(1)
    #expect(state.capturedAt == noon)
    state.land(1, 10)
    #expect(state.capturedAt == noon)
  }

  @Test func askingAgainKeepsTheCardsUpWhileTheNewTimeIsPlanned() {
    var state = PlanState<Int>()
    state.capture(noon)
    state.start(1)
    state.land(1, 10)
    state.capture(noon + 90 * 60_000)
    #expect(state.capturedAt == noon + 90 * 60_000)
    #expect(state.landed?.id == 1)
  }

  @Test func twoAsksInTheSameMinuteCostTheFieldsNothing() {
    #expect(planMinute(noon) == planMinute(noon + 5_000))
    #expect(planMinute(noon) != planMinute(noon + 60_000))
  }

  @Test func closingDirectionsDropsBoth() {
    var state = started(1)
    state.land(1, 10)
    state.start(2)
    state.clear()
    #expect(state.landed == nil)
    #expect(state.pending == nil)
  }

  @Test func closingDirectionsLetsGoOfTheDepartureTimeToo() {
    var state = PlanState<Int>()
    state.capture(noon)
    state.clear()
    #expect(state.capturedAt == nil)
  }
}

/// What asks a plan again (design 2.6), and what un-chooses the chosen card.
@Suite struct PlanAskTests {
  private func ask(
    start: LatLng = union, dest: LatLng = gramercy, lens: String = "naturalist",
    toggles: LensToggles = LensToggles(), pollenOff: Set<String> = [], pricesPollen: Bool = false
  ) -> PlanAsk {
    PlanAsk(
      start: start, dest: dest, lens: lens, toggles: toggles, pollenOff: pollenOff,
      pricesPollen: pricesPollen)
  }

  @Test func movedEndsALensOrASwitchAskAgain() {
    #expect(ask() == ask())
    #expect(ask() != ask(dest: union))
    #expect(ask() != ask(start: gramercy))
    #expect(ask() != ask(lens: "rain"))
    #expect(ask() != ask(toggles: LensToggles(sun: .shade)))
    #expect(ask() != ask(toggles: LensToggles(hills: .none)))
    #expect(ask() != ask(toggles: LensToggles(ferries: false)))
  }

  @Test func theWalkedStreetsSwitchAsksAgainAndReachesTheCore() {
    let familiar = ask(toggles: LensToggles(familiar: .familiar))
    #expect(ask() != familiar)
    #expect(familiar.toggles.familiar == .familiar)
    #expect(ask(toggles: LensToggles(familiar: .new)).toggles.familiar == .new)
    #expect(ask().toggles.familiar == .neutral)
  }

  @Test func pollenTreesAskOnlyForALensThatPricesPollen() {
    #expect(ask(pollenOff: ["oak"]) == ask())
    let pollen = ask(lens: "pollen", pricesPollen: true)
    #expect(pollen != ask(lens: "pollen", pollenOff: ["oak"], pricesPollen: true))
    #expect(
      ask(lens: "pollen", pollenOff: ["oak", "elm"], pricesPollen: true)
        == ask(lens: "pollen", pollenOff: ["elm", "oak"], pricesPollen: true))
  }

  @Test func aLensOrSwitchChangeUnchoosesButMovedEndsAreTheEndpointsRule() {
    #expect(!ask().unchooses(after: nil))
    #expect(!ask(dest: union).unchooses(after: ask()))
    #expect(ask(lens: "rain").unchooses(after: ask()))
    #expect(ask(toggles: LensToggles(sun: .sun)).unchooses(after: ask()))
    #expect(
      !ask(lens: "pollen", pollenOff: ["oak"], pricesPollen: true).unchooses(
        after: ask(lens: "pollen", pricesPollen: true)))
  }

  @Test func onlyAGoneDestinationClearsThePlan() {
    let landed = ask()
    #expect(planStep(previous: landed, next: nil, hasDest: false) == .clear)
    // The start vanished (no fix) or an end left the region: the cards stay.
    #expect(planStep(previous: landed, next: nil, hasDest: true) == .keep)
    #expect(planStep(previous: landed, next: landed, hasDest: true) == .keep)
    #expect(planStep(previous: landed, next: ask(dest: union), hasDest: true) == .ask)
    #expect(planStep(previous: nil, next: landed, hasDest: true) == .ask)
  }

  @Test func theTreesReplanAtTheSameDeparture() {
    let pollen = ask(lens: "pollen", pricesPollen: true)
    #expect(!ask(lens: "pollen", pollenOff: ["oak"], pricesPollen: true).recaptures(after: pollen))
    #expect(ask(dest: union, lens: "pollen", pricesPollen: true).recaptures(after: pollen))
    #expect(ask(lens: "rain").recaptures(after: pollen))
    #expect(pollen.recaptures(after: nil))
  }

  @Test func aForecastReplansOnlyWhenTheRoutesWindsChange() {
    var forecast: [Double?] = [nil, nil, nil]
    var winds = RoutedWinds<[Double?]>()
    var replans = winds.planned(forecast) { forecast }
    #expect(!replans)
    // Another point's forecast landed.
    replans = winds.landed()
    #expect(!replans)
    forecast = [4, 5, nil]
    replans = winds.landed()
    #expect(replans)
    replans = winds.landed()
    #expect(!replans)
    // A forecast landed while the plan ran, after it read its winds.
    replans = winds.planned([1, 1, 1]) { forecast }
    #expect(replans)
    // A plan that prices no pollen reads no winds.
    replans = winds.planned([], read: nil)
    #expect(!replans)
    forecast = [1, 1, 1]
    replans = winds.landed()
    #expect(!replans)
    winds.forget()
    replans = winds.landed()
    #expect(!replans)
  }

  @Test func switchesReachTheCoreAsTheyAre() {
    let toggles = LensToggles(sun: .shade, hills: .some, ferries: false, familiar: .new).core
    #expect(toggles == Toggles(sun: .shade, hills: .some, ferries: false, familiar: .new))
    let linked = LensToggles().with(sun: .sun, hills: nil, ferries: false)
    #expect(linked == LensToggles(sun: .sun, hills: .any, ferries: false))
  }
}

/// How a shared link lands (design 2.11).
@Suite struct LinkLandingTests {
  private func link(_ hash: String) -> LinkState {
    readLink(hash)!
  }

  @Test func theRegionComesFromTheCityThenTheDestinationThenThePin() {
    let named = LinkLanding(link("#to=40.742,-73.98&city=stl"), regions: regions)
    #expect(named.region?.id == "stl")
    #expect(LinkLanding(link("#to=37.8,-122.4"), regions: regions).region?.id == "sf")
    #expect(LinkLanding(link("#pin=38.63,-90.2"), regions: regions).region?.id == "stl")
    #expect(LinkLanding(link("#from=37.8,-122.4"), regions: regions).region == nil)
  }

  @Test func aCameraIsUsedAsItIsAndAPinAloneIsShownAtSixteen() {
    let at = LinkLanding(link("#at=40.7359,-73.9911,15&pin=40.75,-73.97"), regions: regions)
    #expect(at.camera?.center == union)
    #expect(at.camera?.tileZoom == 15)
    #expect(at.ownCamera)
    let pin = LinkLanding(link("#pin=40.7527,-73.9772"), regions: regions)
    #expect(pin.camera?.center == LatLng(lat: 40.7527, lng: -73.9772))
    #expect(pin.camera?.tileZoom == LinkLanding.pinZoom)
    #expect(!pin.ownCamera)
  }

  @Test func aPlaceOrACameraTurnsFollowingOff() {
    #expect(LinkLanding(link("#to=40.742,-73.98"), regions: regions).placesView)
    #expect(LinkLanding(link("#at=40.7,-73.9,12"), regions: regions).placesView)
    #expect(!LinkLanding(link("#city=nyc"), regions: regions).placesView)
  }

  @Test func theLensSwitchesAndChosenCardComeThrough() {
    let state = link("#from=40.7359,-73.9911&to=40.742,-73.98&lens=rain&alt=1&sun=shade&ferries=0")
    #expect(state.lens == "rain")
    #expect(state.alt == 1)
    #expect(state.sun == .shade)
    #expect(state.hills == nil)
    #expect(state.ferries == false)
  }

  @Test func onlyTheSitesLinksAreRead() {
    #expect(readLink("https://scenic.hafa.cc/#to=40.742,-73.98") != nil)
    #expect(readLink("  https://scenic.hafa.cc/#to=40.742,-73.98\n") != nil)
    #expect(readLink("https://example.com/#to=40.742,-73.98") == nil)
    #expect(readLink("union square") == nil)
  }

  @Test func anOutOfRangeCardIsDroppedWhenThePlanLands() {
    #expect(clampSelection(nil, count: 3) == nil)
    #expect(clampSelection(2, count: 3) == 2)
    #expect(clampSelection(3, count: 3) == nil)
    #expect(clampSelection(-1, count: 3) == nil)
    #expect(clampSelection(0, count: 0) == nil)
  }
}

/// The plan's red lines and the turn list's glyphs.
@Suite struct PlanTextTests {
  @Test func eachFailureHasTheWebsLine() {
    let nyc = regions.region("nyc")!
    #expect(
      TripText.planError(ScenicError.OutsideRegion(end: .destination), in: nyc)
        == "That point is outside New York City, and a route cannot leave it.")
    #expect(
      TripText.planError(ScenicError.StartTooFar, in: nyc)
        == "That point is more than 300 m from a walkable street.")
    #expect(TripText.planError(ScenicError.DestTooFar, in: nyc) == TripText.tooFar)
    #expect(
      TripText.planError(ScenicError.Disconnected, in: nyc)
        == "No walkable connection in the street data — likely separated by water.")
    #expect(
      TripText.planError(ScenicError.Fetch(path: "routing/nyc.bin", reason: "offline"), in: nyc)
        == "Couldn't load the routing data. Check your connection.")
    #expect(
      TripText.planError(ScenicError.TooNew(format: "GRPH", found: 13, supported: 12), in: nyc)
        == TripText.loadFailed)
    #expect(TripText.planError(ScenicError.Cancelled, in: nyc) == nil)
  }

  @Test func theStreetsDownloadIsCountedInMegabytes() {
    #expect(
      TripText.gettingStreets(regions.region("stl")!, received: 3_200_000, total: 9_500_000)
        == "Getting St. Louis's streets · 3.2 of 9.5 MB")
  }

  @Test func rowsWearTheWebsGlyphs() {
    func row(
      _ kind: ManeuverKind, turn: Turn? = nil, station: StationAction? = nil, door: Door? = nil
    ) -> DirectionRow {
      DirectionRow(
        kind: kind, turn: turn, station: station, door: door, text: "", figure: "", pill: nil,
        at: union)
    }
    #expect(row(.turn, turn: .slightLeft).glyph == "MdTurnSlightLeft")
    #expect(row(.turn, turn: .around).glyph == "MdUTurnLeft")
    #expect(row(.station, station: .enter, door: .elevator).glyph == "MdElevator")
    #expect(row(.station, station: .exit).glyph == "MdStairs")
    #expect(row(.station, station: .alight).glyph == "MdLogout")
    #expect(row(.station, station: .change).glyph == "MdTransferWithinAStation")
    #expect(row(.arrive).glyph == "MdFlag")
    #expect(row(.start).glyph == "MdOutlineDirectionsWalk")
    #expect(row(.landmark).glyph == "MdAccountBalance")
  }
}
