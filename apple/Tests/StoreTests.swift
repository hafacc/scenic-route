import AppCore
import Foundation
import Testing

/// Answers from a table of URL to status and body, recording every request.
private final class StubServer: URLProtocol, @unchecked Sendable {
  struct Seen {
    let url: String
    let method: String
    let origin: String?
    let timeout: TimeInterval
  }

  nonisolated(unsafe) static var answers: [String: (Int, Data)] = [:]
  nonisolated(unsafe) static var seen: [Seen] = []

  override class func canInit(with request: URLRequest) -> Bool { true }
  override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

  override func startLoading() {
    let url = request.url!
    Self.seen.append(
      Seen(
        url: url.absoluteString, method: request.httpMethod ?? "GET",
        origin: request.value(forHTTPHeaderField: "Origin"), timeout: request.timeoutInterval))
    let (status, body) = Self.answers[url.absoluteString] ?? (404, Data())
    let response = HTTPURLResponse(
      url: url, statusCode: status, httpVersion: "HTTP/1.1",
      headerFields: ["Content-Length": "\(body.count)"])!
    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
    if request.httpMethod != "HEAD" { client?.urlProtocol(self, didLoad: body) }
    client?.urlProtocolDidFinishLoading(self)
  }

  override func stopLoading() {}
}

private func stubbed(_ answers: [String: (Int, Data)], offline: Bool = false) -> StoreTransport {
  StubServer.answers = answers
  StubServer.seen = []
  let configuration = URLSessionConfiguration.ephemeral
  configuration.protocolClasses = [StubServer.self]
  return StoreTransport(configuration: configuration, offline: offline)
}

private func temporaryFolder() -> URL {
  let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
  try! FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
  return folder
}

/// Collects the progress a download reports.
private final class Heard: ProgressListener, @unchecked Sendable {
  var calls: [(path: String, received: UInt64, total: UInt64?)] = []
  func progress(path: String, received: UInt64, total: UInt64?) {
    calls.append((path, received, total))
  }
}

@Suite(.serialized) struct TransportTests {
  @Test func aGetAnswersTheStatusAndTheBodyOfA200Only() throws {
    let transport = stubbed([
      "https://data.example/a": (200, Data("hello".utf8)),
      "https://data.example/b": (500, Data("oops".utf8)),
    ])
    #expect(
      try transport.get(url: "https://data.example/a", timeoutMs: 3000)
        == HttpReply(status: 200, body: Data("hello".utf8)))
    #expect(
      try transport.get(url: "https://data.example/b", timeoutMs: 3000)
        == HttpReply(status: 500, body: Data()))
    #expect(try transport.get(url: "https://data.example/c", timeoutMs: 3000).status == 404)
    #expect(StubServer.seen.map(\.timeout) == [3, 3, 3])
  }

  @Test func theWaitIsTheStoresAndOnlyProtomapsHearsTheOrigin() throws {
    let tile = "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt?key=k"
    let transport = stubbed([tile: (200, Data([1, 2])), "https://data.example/a": (200, Data())])
    _ = try transport.get(url: tile, timeoutMs: 30000)
    _ = try transport.get(url: "https://data.example/a", timeoutMs: 3000)
    #expect(StubServer.seen.map(\.origin) == ["https://scenic.hafa.cc", nil])
    #expect(StubServer.seen.map(\.timeout) == [30, 3])
  }

  @Test func anOfflineTransportFailsWithoutAsking() {
    let transport = stubbed(["https://data.example/a": (200, Data())], offline: true)
    #expect(throws: ScenicError.self) {
      try transport.get(url: "https://data.example/a", timeoutMs: 3000)
    }
    #expect(throws: ScenicError.self) {
      try transport.download(
        url: "https://data.example/a", to: "/dev/null", progress: nil, cancel: DownloadCancel())
    }
    #expect(transport.size(url: "https://data.example/a") == nil)
    #expect(StubServer.seen.isEmpty)
  }

  @Test func aDownloadWritesTheFileOnA200AndReportsItsDataPath() throws {
    let body = Data(repeating: 7, count: 100_000)
    let url = "https://data.example/d/abcd/routing/stl.bin"
    let transport = stubbed([url: (200, body)])
    let folder = temporaryFolder()
    let file = folder.appending(path: "graph.part")
    let heard = Heard()
    #expect(
      try transport.download(url: url, to: file.path, progress: heard, cancel: DownloadCancel())
        == 200)
    #expect(try Data(contentsOf: file) == body)
    #expect(heard.calls.last?.path == "routing/stl.bin")
    #expect(heard.calls.last?.received == 100_000)

    let missing = folder.appending(path: "missing.part")
    #expect(
      try transport.download(
        url: "https://data.example/d/abcd/x.bin", to: missing.path, progress: nil,
        cancel: DownloadCancel())
        == 404)
    #expect(!FileManager.default.fileExists(atPath: missing.path))
  }

  @Test func aStoppedDownloadFailsAsCancelledAndWritesNothing() {
    let url = "https://data.example/d/abcd/routing/nyc.bin"
    let transport = stubbed([url: (200, Data(count: 1000))])
    let file = temporaryFolder().appending(path: "graph.part")
    let cancel = DownloadCancel()
    cancel.cancel()
    #expect(throws: ScenicError.Cancelled) {
      try transport.download(url: url, to: file.path, progress: nil, cancel: cancel)
    }
    #expect(!FileManager.default.fileExists(atPath: file.path))
  }

  @Test func aSizeIsWhatAHeadSays() {
    let transport = stubbed(["https://data.example/a": (200, Data(count: 1234))])
    #expect(transport.size(url: "https://data.example/a") == 1234)
    #expect(transport.size(url: "https://data.example/b") == nil)
    #expect(StubServer.seen.map(\.method) == ["HEAD", "HEAD"])
  }
}

/// A deploy of one viewed unit with one 2 MB file, answered in memory.
private final class OneFileDeploy: Transport, @unchecked Sendable {
  static let path = "tiles/genus/15/1/2.webp"
  static let unitMap = #"{"base":"https://data.example/","units":{"tiles/genus/15":"2afe"}}"#

  func get(url: String, timeoutMs: UInt32) throws -> HttpReply {
    if dataIndexUrls().contains(url) {
      HttpReply(status: 200, body: Data(Self.unitMap.utf8))
    } else if url == "https://data.example/d/2afe/\(Self.path)" {
      HttpReply(status: 200, body: Data(count: 2 * 1024 * 1024))
    } else {
      HttpReply(status: 404, body: Data())
    }
  }

  func download(
    url: String, to: String, progress: ProgressListener?, cancel: DownloadCancel
  ) throws -> UInt16 { 404 }

  func size(url: String) -> UInt64? { nil }
}

// Waits up to two seconds for work the settings run off the main thread.
@MainActor private func eventually(_ condition: () -> Bool) async {
  for _ in 0..<200 where !condition() {
    try? await Task.sleep(for: .milliseconds(10))
  }
}

@MainActor @Test func aCoverageChoiceReachesTheStoreAndTheUsageLineCountsViewedFiles() async throws
{
  let store = try Store.open(
    root: temporaryFolder().path, transport: OneFileDeploy(), regions: [])
  let settings = await OfflineSettings.load(store: store)
  #expect(settings.coverage == "both")
  #expect(settings.usageLine == "Nothing kept yet")

  settings.choose("recent")
  #expect(settings.coverage == "recent")
  await eventually { store.coverage() == "recent" }
  #expect(store.coverage() == "recent")

  _ = try store.read(path: OneFileDeploy.path)
  settings.reloadUsage()
  await eventually { settings.usageLine == "2 MB kept" }
  #expect(settings.usageLine == "2 MB kept")

  settings.clear()
  await eventually { settings.usageLine == "Nothing kept yet" }
  #expect(settings.usageLine == "Nothing kept yet")
}

@Test func coverageChoicesAreTheWebsFour() {
  #expect(CoverageChoice.all.map(\.id) == ["recent", "city", "both", "unlimited"])
  #expect(
    CoverageChoice.all.map(\.label) == [
      "Recent areas only", "One city", "Two cities", "Everything I look at",
    ])
}

@Test func aRegionRowSaysWhereItsDownloadStands() {
  let megabyte: UInt64 = 1024 * 1024
  func row(
    _ downloaded: [RegionDownload], _ running: [String: DownloadProgress] = [:],
    sizes: [String: UInt64] = [:], expensive: Bool = false
  ) -> String {
    DownloadRow.of(
      "stl", downloaded: downloaded, running: running, sizes: sizes, expensive: expensive
    ).detail
  }
  let whole = RegionDownload(region: "stl", complete: true, bytes: 15 * megabyte, wifiOnly: true)
  let lacking = RegionDownload(region: "stl", complete: false, bytes: 15 * megabyte, wifiOnly: true)
  #expect(row([]) == "Download")
  #expect(row([], sizes: ["stl": 15 * megabyte + 1000]) == "Download · about 15 MB")
  #expect(
    row(
      [],
      [
        "stl": DownloadProgress(
          received: 3 * megabyte, total: 15 * megabyte, update: false, wifiOnly: false)
      ])
      == "3 of 15 MB")
  #expect(row([whole]) == "Downloaded · 15 MB")
  #expect(row([lacking]) == "Partly downloaded · 15 MB · tap to finish")
  let updating = ["stl": DownloadProgress(received: 0, total: 0, update: true, wifiOnly: true)]
  #expect(row([lacking], updating) == "Updating…")
  #expect(row([lacking], updating, expensive: true) == "Update waiting for Wi-Fi")
}
