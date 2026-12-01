import AppCore
import Foundation
import Testing

private let union = LatLng(lat: 40.7359, lng: -73.9911)
private let gramercy = LatLng(lat: 40.7420, lng: -73.9800)
private let brooklyn = LatLng(lat: 40.6782, lng: -73.9442)

private func place(_ point: LatLng, _ label: String) -> TripPlace {
  TripPlace(point: point, label: label)
}

// A point `meters` north of `point`.
private func north(of point: LatLng, meters: Double) -> LatLng {
  LatLng(lat: point.lat + meters / 111_195, lng: point.lng)
}

@Suite struct TripEndpointsTests {
  @Test func aLiveFixIsTheStartUntilADestinationPinsIt() {
    var ends = TripEndpoints()
    ends.setLive(union)
    #expect(ends.start == union)
    #expect(ends.manualStart == nil)
    #expect(ends.startText == "My location")
    ends.set(.dest, place(gramercy, "Gramercy"))
    #expect(ends.manualStart == place(union, "Dropped pin"))
    #expect(ends.takeUnnamed() == UnnamedPoint(end: .start, point: union))
    // Pinned: the start stays put as the fix moves.
    ends.setLive(brooklyn)
    #expect(ends.start == union)
  }

  @Test func aLiveStartIsRetakenOnlyPastTheResnapDistance() {
    var ends = TripEndpoints()
    ends.setLive(union)
    ends.setLive(north(of: union, meters: 20))
    #expect(ends.start == union)
    let far = north(of: union, meters: 30)
    ends.setLive(far)
    #expect(ends.start == far)
  }

  @Test func withNoFixNothingStartsAndNothingIsPinned() {
    var ends = TripEndpoints()
    ends.set(.dest, place(gramercy, "Gramercy"))
    #expect(ends.routing)
    #expect(!ends.hasStart)
    #expect(ends.startText == "")
    ends.setLive(union)
    #expect(ends.manualStart?.point == union)
  }

  @Test func aFixLeavingTheRegionIsNoStart() {
    var ends = TripEndpoints()
    ends.setLive(union)
    ends.setLive(nil)
    #expect(ends.start == nil)
    #expect(ends.startText == "")
  }

  @Test func clearingTheStartPinsTheCurrentFixAgainWhileADestinationExists() {
    var ends = TripEndpoints()
    ends.set(.start, place(brooklyn, "Brooklyn"))
    ends.set(.dest, place(gramercy, "Gramercy"))
    ends.setLive(union)
    #expect(ends.start == brooklyn)
    ends.clearStart()
    #expect(ends.manualStart == place(union, "Dropped pin"))
    ends.setLive(nil)
    ends.clearStart()
    #expect(ends.manualStart == nil)
    #expect(!ends.hasStart)
  }

  @Test func swapTradesTheManualStartAndTheDestination() {
    var ends = TripEndpoints()
    ends.set(.start, place(union, "Union"))
    ends.set(.dest, place(gramercy, "Gramercy"))
    ends.swap()
    #expect(ends.manualStart == place(gramercy, "Gramercy"))
    #expect(ends.dest == place(union, "Union"))
  }

  @Test func swapWithNoManualStartMakesTheDestinationTheStart() {
    var ends = TripEndpoints()
    ends.set(.dest, place(gramercy, "Gramercy"))
    ends.swap()
    #expect(ends.manualStart == place(gramercy, "Gramercy"))
    #expect(ends.dest == nil)
    #expect(ends.routing)
  }

  @Test func aDroppedPointIsADroppedPinUntilItsNameLands() {
    var ends = TripEndpoints()
    ends.drop(.dest, at: gramercy)
    #expect(ends.dest == place(gramercy, "Dropped pin"))
    let waiting = ends.takeUnnamed()
    #expect(waiting == UnnamedPoint(end: .dest, point: gramercy))
    #expect(ends.takeUnnamed() == nil)
    ends.relabel(.dest, at: gramercy, label: "ProHEALTH")
    #expect(ends.dest?.label == "ProHEALTH")
  }

  @Test func aNameForAPointThatMovedIsDropped() {
    var ends = TripEndpoints()
    ends.drop(.dest, at: gramercy)
    ends.drop(.dest, at: brooklyn)
    ends.relabel(.dest, at: gramercy, label: "Gramercy")
    #expect(ends.dest == place(brooklyn, "Dropped pin"))
  }

  @Test func getDirectionsMovesThePinToTheDestination() {
    var ends = TripEndpoints()
    ends.set(.pin, place(gramercy, "Grand Central"))
    #expect(!ends.routing)
    ends.routeToPin()
    #expect(ends.pin == nil)
    #expect(ends.dest == place(gramercy, "Grand Central"))
    #expect(ends.routing)
  }

  @Test func theSearchPinIsNotADestination() {
    var ends = TripEndpoints()
    ends.setLive(union)
    ends.drop(.pin, at: gramercy)
    #expect(ends.dest == nil)
    #expect(ends.manualStart == nil)
    ends.clearPin()
    #expect(ends.pin == nil)
  }

  @Test func clearingTheDestinationKeepsRoutingOpenAndClosingEndsIt() {
    var ends = TripEndpoints()
    ends.set(.start, place(union, "Union"))
    ends.set(.dest, place(gramercy, "Gramercy"))
    ends.clearDest()
    #expect(ends.routing)
    #expect(ends.manualStart != nil)
    ends.close()
    #expect(!ends.routing)
    #expect(ends.manualStart == nil)
    #expect(ends.dest == nil)
  }

  @Test func leavingTheRegionClosesATripAndDropsThePin() {
    var ends = TripEndpoints()
    ends.set(.pin, place(brooklyn, "Brooklyn"))
    ends.set(.dest, place(gramercy, "Gramercy"))
    ends.leaveRegion()
    #expect(!ends.routing)
    #expect(ends.dest == nil)
    #expect(ends.pin == nil)
    #expect(ends.unnamed.isEmpty)
  }

  @Test func endpointsMovedAsTheWebsSelectionSaysIt() {
    var before = TripEndpoints()
    var after = before
    after.set(.dest, place(gramercy, "Gramercy"))
    // No destination before: nothing moved.
    #expect(!TripEndpoints.moved(from: before, to: after))
    before = after
    after.setLive(union)
    // The live fix pinned as a start appearing is not a move.
    #expect(!TripEndpoints.moved(from: before, to: after))
    before = after
    after.relabel(.dest, at: gramercy, label: "ProHEALTH")
    #expect(!TripEndpoints.moved(from: before, to: after))
    after.drop(.start, at: brooklyn)
    #expect(TripEndpoints.moved(from: before, to: after))
    after = before
    after.clearDest()
    #expect(TripEndpoints.moved(from: before, to: after))
  }

  @Test func metersBetweenMatchesTheHaversine() {
    #expect(abs(metersBetween(union, gramercy) - 1155) < 5)
    #expect(metersBetween(union, union) == 0)
  }
}

@Suite struct TripTextTests {
  private let regions = try! Regions.load(
    from: sharedFile("cities.json"))

  @Test func regionsReadInSentencesAsTheWebSpellsThem() {
    #expect(regions.region("nyc")!.inSentence == "New York City")
    #expect(regions.region("sf")!.inSentence == "the Bay Area")
    #expect(regions.region("stl")!.inSentence == "St. Louis")
    #expect(
      TripText.outside(regions.region("sf")!)
        == "That point is outside the Bay Area, and a route cannot leave it.")
  }

  @Test func noticesReplaceTheRowsVerbatim() {
    let nyc = regions.region("nyc")!
    #expect(SearchAnswer.idle.notice(in: nyc) == nil)
    #expect(SearchAnswer.loading.notice(in: nyc) == "Still loading this region's places…")
    #expect(
      SearchAnswer.failed.notice(in: nyc)
        == "Couldn't load this region's places. Check your connection.")
    #expect(SearchAnswer.answered([]).notice(in: nyc) == "No matches in New York City.")
    let row = PlaceRow(text: "Union Square", glyph: .street, lat: 40.7, lng: -74, exact: nil)
    #expect(SearchAnswer.answered([row]).notice(in: nyc) == nil)
    #expect(SearchAnswer.answered([row]).rows == [row])
  }

  @Test func rowsLeadWithTheWebsGlyphs() {
    #expect(RowLook(.address) == RowLook(.address))
    #expect(RowLook(.address).image == "outline_home")
    #expect(RowLook(.station).image == "train_simple_fill")
    #expect(RowLook(.station).subwayBlue)
    #expect(RowLook(.street).image == "signpost")
    #expect(!RowLook(.street).subwayBlue)
    #expect(RowLook(.place).image == "outline_place")
  }

  @Test func pickHintsNameTheEnd() {
    #expect(TripText.pickHint(.start) == "Tap the map to set your start")
    #expect(TripText.pickHint(.dest) == "Tap the map to set your destination")
    #expect(TripText.pickHint(.pin) == "Tap the map to set your destination")
  }

  @Test func theNearestRegionAndTheRegionsInView() {
    #expect(regions.nearest(LatLng(lat: 41.2, lng: -73.9)).id == "nyc")
    #expect(regions.nearest(LatLng(lat: 37.8, lng: -122.4)).id == "sf")
    #expect(regions.region("nyc")!.contains(union))
    #expect(!regions.region("nyc")!.contains(LatLng(lat: 41.2, lng: -73.9)))
    let view = regions.inView(south: 40.7, west: -74.0, north: 40.8, east: -73.9)
    #expect(view.map(\.id) == ["nyc"])
    #expect(regions.inView(south: 0, west: 0, north: 1, east: 1).isEmpty)
  }
}

@Suite @MainActor struct DebouncerTests {
  @Test func onlyTheLastActionRunsAfterTheWait() async throws {
    let debouncer = Debouncer(delay: .milliseconds(50))
    var ran: [Int] = []
    for value in 1...5 {
      debouncer.schedule { ran.append(value) }
      try await Task.sleep(for: .milliseconds(10))
    }
    #expect(ran.isEmpty)
    try await Task.sleep(for: .milliseconds(150))
    #expect(ran == [5])
  }

  @Test func cancelDropsTheWaitingAction() async throws {
    let debouncer = Debouncer(delay: .milliseconds(30))
    var ran = false
    debouncer.schedule { ran = true }
    debouncer.cancel()
    try await Task.sleep(for: .milliseconds(80))
    #expect(!ran)
  }

  @Test func theSearchWaitsThreeHundredMilliseconds() {
    #expect(Debouncer.searchDelay == .milliseconds(300))
  }
}

@Suite struct MarkerDrawingTests {
  @Test func shadedKeepsTheHueAndDarkens() {
    // map-icons.ts: shaded("#0d9488", 0.8), worked by hand.
    #expect(shadedHex("#0d9488", scale: 0.8) == "#0a766d")
    #expect(shadedHex("#ffffff", scale: 0.8) == "#cccccc")
    #expect(shadedHex("#808080", scale: 0.5) == "#404040")
  }

  @Test func theTeardropIsThirtyByForty() {
    let image = drawTeardrop(hex: "#0d9488", scale: 2)
    #expect(image.size == CGSize(width: 30, height: 40))
  }

  @Test func aFramedCenterSitsSouthOfThePointBySheetHalf() {
    let point = LatLng(lat: 40.75, lng: -73.98)
    #expect(center(showing: point, zoom: 15, bottomInset: 0).lat == point.lat)
    let moved = center(showing: point, zoom: 15, bottomInset: 184)
    #expect(moved.lat < point.lat)
    #expect(moved.lng == point.lng)
    // 92 points at zoom 15 (512 point tiles) is about 92 * 0.25 meters a point at 40.75°.
    let meters = metersBetween(point, moved)
    #expect(abs(meters - 92 * 40_075_016 * cos(40.75 * .pi / 180) / (512 * pow(2, 15))) < 1)
  }
}
