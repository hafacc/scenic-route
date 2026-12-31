import AppCore
import Foundation
import Testing

/// A deploy with no data files.
private final class NoFiles: DataFiles {
  func read(path: String) throws -> Data? { nil }
}

private let regions = try! Regions.load(
  from: sharedFile("cities.json"))

private func setUp() {
  LocalTileProtocol.configure(
    overlays: Overlays(
      files: NoFiles(), regions: regions.cities.map(\.info),
      manifest: try! Data(contentsOf: sharedFile("tree-cover-manifest.json"))
    ),
    fonts: sharedFile("basemap/fonts"), ratio: 2)
}

@Test func regionsReadTheSharedList() throws {
  #expect(regions.cities.map(\.id) == ["nyc", "sf", "stl", "phl"])
  #expect(regions.cityZoom == 13)
}

@Test func overlaysAreBoundedByTheRegionsOfferingThem() throws {
  setUp()
  // The Bay Area has no commercial layer; an unknown source is empty too.
  for path in ["light/commercial/14/2617/6333", "light/nonesuch/15/9651/12311"] {
    #expect(
      LocalTileProtocol.answer(URL(string: "https://local.scenic.invalid/\(path)")!).status == 204)
  }
}

@Test func geoJSONIsEmptyUntilTheCoreGathersIt() throws {
  setUp()
  let sheds = LocalTileProtocol.answer(
    URL(string: "https://local.scenic.invalid/geojson/nyc/sheds.json")!)
  #expect(sheds.status == 204)
}

@Test func glyphsComeFromTheBundleOrEmpty() throws {
  setUp()
  let shipped = LocalTileProtocol.answer(
    URL(string: "https://local.scenic.invalid/fonts/Noto%20Sans%20Regular/0-255.pbf")!)
  #expect(shipped.status == 200)
  #expect((shipped.body?.count ?? 0) > 1000)
  let missing = LocalTileProtocol.answer(
    URL(string: "https://local.scenic.invalid/fonts/Noto%20Sans%20Regular/19968-20223.pbf")!)
  #expect(missing.status == 200)
  #expect(missing.body == Data())
}

@Test func geoJSONRoutesIgnoreTheVersionAndOddPathsAreUnknown() throws {
  setUp()
  // Not offered in San Francisco, so empty before any file is read.
  #expect(
    LocalTileProtocol.answer(URL(string: "https://local.scenic.invalid/geojson/sf/sheds.json?v=4")!)
      .status == 204)
  #expect(
    LocalTileProtocol.answer(URL(string: "https://local.scenic.invalid/geojson/sf/sheds.txt")!)
      .status == 404)
  #expect(
    LocalTileProtocol.answer(URL(string: "https://local.scenic.invalid/light/shade-a/x/1/2")!)
      .status == 404)
}
