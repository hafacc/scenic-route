import AppCore
import Foundation
import Testing

/// Times every overlay source on the bench's tiles, through the offline store and the network, when
/// run with `TEST_RUNNER_SCENIC_BENCH=1` (best in Release: `xcodebuild test -configuration Release`).
@Test(.enabled(if: ProcessInfo.processInfo.environment["SCENIC_BENCH"] == "1"))
func benchEveryOverlaySource() throws {
  let repository = URL(fileURLWithPath: #filePath)
    .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
  let regions = try Regions.load(from: repository.appending(path: "shared/fixtures/cities.json"))
  let root = FileManager.default.temporaryDirectory.appending(path: "bench-store")
  let store = try Store.open(
    root: root.path, transport: StoreTransport(), regions: regions.cities.map(\.info))
  let overlays = Overlays.overStore(
    store: store, regions: regions.cities.map(\.info),
    manifest: try Data(contentsOf: repository.appending(path: "shared/tree-cover-manifest.json")))
  var drawn = 0
  OverlayBench.run(overlays: overlays) { timing in
    print(OverlayBench.line(timing))
    drawn += 1
  }
  #expect(drawn == OverlayBench.cases.count * 2)
}
