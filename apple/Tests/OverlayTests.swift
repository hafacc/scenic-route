import AppCore
import Foundation
import Testing
import UIKit

private let regions = try! Regions.load(
  from: sharedFile("cities.json"))
private let layerKeys = try! LayerKeys.load(
  from: sharedFile("overlays.json"))

private func temporaryFolder() -> URL {
  let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
  try! FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
  return folder
}

@Test func regionInfoCarriesEveryFieldOfCitiesJSON() throws {
  let nyc = try #require(regions.region("nyc")).info
  #expect(nyc.timeZone == "America/New_York")
  #expect(nyc.evergreen == false)
  let sf = try #require(regions.region("sf")).info
  #expect(sf.timeZone == "America/Los_Angeles")
  #expect(sf.evergreen)
}

private let lenses = try! Lenses(
  lenses: sharedFile("lenses.json"),
  factors: sharedFile("factors.json"))

@Test func aRegionShowsTheLensesItCanAnswerAndPollenOnlyInSeason() throws {
  let nyc = try #require(regions.region("nyc"))
  let sf = try #require(regions.region("sf"))
  #expect(
    lenses.offered(in: nyc, inSeason: true).map(\.id)
      == ["naturalist", "rain", "historic", "streetlife", "pollen"])
  #expect(lenses.offered(in: nyc, inSeason: false).map(\.id).contains("pollen") == false)
  #expect(lenses.offered(in: sf, inSeason: true).map(\.id).contains("streetlife") == false)
  let rain = lenses.lens("rain", in: sf, inSeason: true)
  #expect(rain.overlays == ["treecover"])
  #expect(lenses.lens("streetlife", in: sf, inSeason: true).id == lenses.defaultID)
  #expect(lenses.extras(in: try #require(regions.region("stl"))) == ["subway"])
}

@Test func hiddenLayersStayWithTheirLensAndExtrasFollowEveryLens() throws {
  let nyc = try #require(regions.region("nyc"))
  let historic = lenses.lens("historic", in: nyc, inSeason: false)
  let rain = lenses.lens("rain", in: nyc, inSeason: false)
  var choice = LensChoice(lens: "historic")
  choice.toggleLayer("art", in: historic)
  choice.toggleExtra("subway")
  #expect(
    choice.shown(historic, region: nyc, lenses: lenses) == [
      "historic", "legacy", "landmarks", "subway",
    ])
  #expect(
    choice.shown(rain, region: nyc, lenses: lenses) == ["treecover", "scaffolding", "subway"])
  choice.toggleLayer("art", in: historic)
  #expect(choice.isOn("art", in: historic))
}

@Test func theSwitchesCycleInTheWebsOrderAndShowWhereARegionAnswersThem() throws {
  var toggles = LensToggles()
  #expect(toggles == LensToggles(sun: .neutral, hills: .any, ferries: true, familiar: .neutral))
  toggles.cycleSun()
  #expect(toggles.sun == .sun)
  toggles.cycleSun()
  toggles.cycleHills()
  toggles.cycleFamiliar()
  #expect(toggles.sun == .shade && toggles.hills == .some && toggles.familiar == .familiar)
  let nyc = try #require(regions.region("nyc"))
  let stl = try #require(regions.region("stl"))
  #expect(lenses.answers("shade", in: nyc))
  #expect(!lenses.answers("hill", in: nyc) && lenses.answers("hill", in: stl))
  #expect(lenses.answers("ferry", in: nyc) && !lenses.answers("ferry", in: stl))
  #expect(!lenses.answers("familiar", in: nyc))
  #expect(lenses.answers("familiar", in: stl, walksHere: true))
}

// The web's lensExtrasForCity and offeredOverlays: History is this device's, offered only where
// the shell found walks.
@Test func historyIsAnExtraOnlyWhereWalksAreRemembered() throws {
  let nyc = try #require(regions.region("nyc"))
  #expect(lenses.extras(in: nyc) == ["ferries", "subway"])
  #expect(lenses.extras(in: nyc, walksHere: true) == ["ferries", "subway", "walks"])
  let naturalist = lenses.lens("naturalist", in: nyc, inSeason: false)
  let choice = LensChoice(lens: naturalist.id, extras: ["walks"])
  #expect(!choice.shown(naturalist, region: nyc, lenses: lenses).contains("walks"))
  #expect(choice.shown(naturalist, region: nyc, lenses: lenses, walksHere: true).last == "walks")
  let history = try #require(layerKeys.entry("walks"))
  #expect(history.label(in: "nyc") == "History")
}

@Test func theKeyNamesEveryLayerALensShowsAndTheSubwayPerRegion() throws {
  let layers = Set(lenses.all.flatMap(\.overlays) + lenses.extras)
  for id in layers {
    #expect(layerKeys.entry(id) != nil, "\(id) has no key entry")
  }
  let subway = try #require(layerKeys.entry("subway"))
  #expect(subway.label(in: "nyc") == "Subway")
  #expect(subway.label(in: "sf") == "Muni & BART")
  #expect(subway.label(in: "stl") == "MetroLink")
  #expect(subway.label(in: "phl") == "SEPTA & PATCO")
  #expect(layerKeys.entry("genus")?.swatch == nil)
  #expect(layerKeys.entry("historic")?.swatch?.color(dark: true) == "#d98f75")
  #expect(layerKeys.entry("canopy") == nil)
}

@Test func swatchesReadBothCSSForms() throws {
  let hex = try #require(cssColor("#8e3eae"))
  #expect(abs(hex.red - 0x8E / 255.0) < 1e-9)
  let rgb = try #require(cssColor("rgb(20 184 166)"))
  #expect(abs(rgb.green - 184 / 255.0) < 1e-9)
  let translucent = try #require(cssColor("rgba(32, 39, 48, 0.88)"))
  #expect(abs(translucent.alpha - 0.88) < 1e-9)
  #expect(hex.alpha == 1)
  #expect(cssColor("teal") == nil)
}

@Test func aThemeFlipSetsOnlyThePaintThatDiffers() throws {
  let light = try Data(contentsOf: sharedFile("basemap/light.json"))
  let dark = try Data(contentsOf: sharedFile("basemap/dark.json"))
  let toDark = try ThemeChanges(from: light, to: dark)
  let historic = toDark.paint.filter { $0.layer == "historic" }
  #expect(historic.map(\.property) == ["fill-color"])
  #expect(historic.first?.value as? String == "#d98f75")
  #expect(toDark.paint.contains { $0.layer == "background" && $0.property == "background-color" })
  // Width and opacity are the same in both themes, so a flip leaves them.
  #expect(!toDark.paint.contains { $0.property.hasSuffix("width") })
  #expect(try ThemeChanges(from: light, to: light).paint.isEmpty)
  #expect(
    toDark.sources["genus"]?.template == "https://local.scenic.invalid/dark/genus/{z}/{x}/{y}")
  #expect(toDark.sources["genus"]?.raster == true)
  #expect(toDark.sources["tree-dots"]?.raster == false)
  #expect(toDark.sources["canopy"] == nil)
  #expect(camelCaseProperty("circle-stroke-color") == "circleStrokeColor")
  #expect(camelCaseProperty("text-halo-color") == "textHaloColor")
}

@Test func bulletsDrawAtTheScreensRatio() {
  let image = BulletImage(
    id: "nyc-A", width: 17.5, height: 17,
    bullets: [
      Bullet(
        x: 0, y: 0, diamond: false, fill: "#0039a6",
        label: BulletLabel(text: "A", color: "#ffffff", size: 11, room: 12))
    ])
  let drawn = drawBullets(image, ratio: 2)
  #expect(drawn.scale == 2)
  #expect(drawn.size == CGSize(width: 17.5, height: 17))
}

/// A weather service answering from a table, recording every URL asked for.
private actor FakeWeather: WindTransport {
  var asked: [String] = []
  var answers: [String: (Data, Int)]

  init(answers: [String: (Data, Int)]) { self.answers = answers }

  func set(_ url: String, _ answer: (Data, Int)) { answers[url] = answer }

  func get(_ url: URL) async throws -> (Data, Int) {
    asked.append(url.absoluteString)
    return answers[url.absoluteString] ?? (Data(), 500)
  }
}

private final class Delivered: @unchecked Sendable {
  private let lock = NSLock()
  private var ids: [String] = []
  func add(_ id: String) { lock.withLock { ids.append(id) } }
  var all: [String] { lock.withLock { ids.sorted() } }
}

@Test func windIsReadOncePerPointAndHourWithGridURLsKept() async throws {
  let points = windPoints(region: "stl")
  #expect(points.count == 5)
  var answers: [String: (Data, Int)] = [:]
  for point in points {
    let lookup = String(
      format: "https://api.weather.gov/points/%.4f,%.4f", point.lat, point.lng)
    let grid = "https://api.weather.gov/gridpoints/LSX/\(point.id)"
    answers[lookup] = (Data(#"{"properties":{"forecastGridData":"\#(grid)"}}"#.utf8), 200)
    answers[grid] = (Data(#"{"properties":{}}"#.utf8), 200)
  }
  let weather = FakeWeather(answers: answers)
  let folder = temporaryFolder()
  let delivered = Delivered()
  let fetcher = WindFetcher(transport: weather, folder: folder) { id, _ in delivered.add(id) }
  let start = Date(timeIntervalSince1970: 1_800_000_000)
  await fetcher.request(region: "stl", now: start)
  #expect(delivered.all == points.map(\.id).sorted())
  #expect(await weather.asked.count == 10)
  // Within the hour nothing is asked again.
  await fetcher.request(region: "stl", now: start.addingTimeInterval(1800))
  #expect(await weather.asked.count == 10)
  // A new fetcher (a new launch) keeps the grid URLs: grids only.
  let later = WindFetcher(transport: weather, folder: folder) { _, _ in }
  await later.request(region: "stl", now: start)
  #expect(await weather.asked.count == 15)
  #expect(await weather.asked.suffix(5).allSatisfy { $0.contains("/gridpoints/") })
  // A grid that has moved answers 404: looked up again once, then read at its new place.
  let moved = points[0]
  let oldGrid = "https://api.weather.gov/gridpoints/LSX/\(moved.id)"
  let newGrid = "https://api.weather.gov/gridpoints/LSX/moved"
  await weather.set(oldGrid, (Data(), 404))
  await weather.set(
    String(format: "https://api.weather.gov/points/%.4f,%.4f", moved.lat, moved.lng),
    (Data(#"{"properties":{"forecastGridData":"\#(newGrid)"}}"#.utf8), 200))
  await weather.set(newGrid, (Data(#"{"properties":{}}"#.utf8), 200))
  await later.request(region: "stl", now: start.addingTimeInterval(3600))
  let asked = await weather.asked
  #expect(asked.contains(newGrid))
  #expect(asked.filter { $0 == oldGrid }.count == 3)
}

@Test func aFailedReadIsTriedAgainOnTheNextAsk() async throws {
  let weather = FakeWeather(answers: [:])
  let fetcher = WindFetcher(transport: weather, folder: temporaryFolder()) { _, _ in }
  let now = Date(timeIntervalSince1970: 1_800_000_000)
  await fetcher.request(region: "nyc", now: now)
  await fetcher.request(region: "nyc", now: now)
  #expect(await weather.asked.count == 10)
  #expect(await weather.asked.allSatisfy { $0.contains("/points/") })
}
