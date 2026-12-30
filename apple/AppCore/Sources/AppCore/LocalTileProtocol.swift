import Foundation
import os

private let log = Logger(subsystem: "cc.hafa.scenic", category: "tiles")

/// Answers the map's requests to the app's own host: overlay tiles and GeoJSON from the core, and
/// the label glyphs bundled with the app; and Protomaps basemap tiles, through the offline store.
///
/// The style in `shared/basemap/` names `https://local.scenic.invalid/<theme>/<source>/{z}/{x}/{y}`
/// for tiled overlays, `…/geojson/<region>/<source>.json` for GeoJSON ones and
/// `…/fonts/{fontstack}/{range}.pbf` for glyphs; a query string (`?v=N`, to refetch) is ignored.
/// Register the class in the session configuration MapLibre uses (`protocolClasses`) after
/// ``configure(overlays:fonts:ratio:basemap:drew:)``. Each basemap answer posts
/// ``Foundation/Notification/Name/basemapLoaded`` or ``Foundation/Notification/Name/basemapFailed``
/// when it differs from the one before.
public final class LocalTileProtocol: URLProtocol, @unchecked Sendable {
  /// The host the style's local URLs name.
  public static let host = "local.scenic.invalid"

  /// What a local URL answers.
  public struct Answer: Sendable {
    /// The HTTP status: 200 with a body, 204 for an empty tile or no features.
    public let status: Int
    /// The body, for a 200.
    public let body: Data?
    /// The body's content type, for a 200.
    public let contentType: String?
  }

  private struct Setup: Sendable {
    let overlays: Overlays
    let fonts: URL
    let ratio: UInt32
    let basemap: (@Sendable (String) throws -> HttpReply)?
    let drew: (@Sendable (String) -> Void)?
  }

  private static let pngSignature = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])
  private static let setup = OSAllocatedUnfairLock<Setup?>(initialState: nil)
  private static let basemapWorked = OSAllocatedUnfairLock<Bool?>(initialState: nil)
  // A few at once: a tile waiting on the network holds its thread, and a pan's cancelled tiles
  // should give way to the new ones rather than queue behind them.
  private static let queue: OperationQueue = {
    let queue = OperationQueue()
    queue.name = "cc.hafa.scenic.local-tiles"
    queue.qualityOfService = .userInitiated
    queue.maxConcurrentOperationCount = 6
    return queue
  }()

  // The load's operation while it waits or runs; nil once stopped.
  private let operation = OSAllocatedUnfairLock<Operation?>(initialState: nil)

  /// Draws overlays with `overlays` at the screen's pixel `ratio`, reads glyphs from `fonts`, and
  /// answers basemap requests with `basemap`; `drew` hears the source of every tile answered with
  /// something to draw.
  public static func configure(
    overlays: Overlays, fonts: URL, ratio: UInt32,
    basemap: (@Sendable (String) throws -> HttpReply)? = nil,
    drew: (@Sendable (String) -> Void)? = nil
  ) {
    setup.withLock {
      $0 = Setup(overlays: overlays, fonts: fonts, ratio: ratio, basemap: basemap, drew: drew)
    }
  }

  override public class func canInit(with request: URLRequest) -> Bool {
    request.url?.host == host || request.url?.host == StoreTransport.basemapHost
  }

  override public class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

  /// What a local URL answers.
  public static func answer(_ url: URL) -> Answer {
    guard let setup = setup.withLock({ $0 }) else {
      return Answer(status: 503, body: nil, contentType: nil)
    }
    if url.host == StoreTransport.basemapHost {
      return basemapTile(setup, url: url)
    }
    let parts = Array(url.pathComponents.dropFirst())
    switch parts.count {
    case 3 where parts[0] == "fonts":
      // A range we don't ship answers an empty glyph set, so labels in it draw with what there is.
      for font in parts[1].split(separator: ",") {
        let file = setup.fonts.appending(path: String(font)).appending(path: parts[2])
        if let data = try? Data(contentsOf: file) {
          return Answer(status: 200, body: data, contentType: "application/x-protobuf")
        }
      }
      return Answer(status: 200, body: Data(), contentType: "application/x-protobuf")
    case 3 where parts[0] == "geojson" && parts[2].hasSuffix(".json"):
      return features(setup, region: parts[1], source: String(parts[2].dropLast(".json".count)))
    case 5:
      guard let zoom = UInt32(parts[2]), let tileX = UInt32(parts[3]), let tileY = UInt32(parts[4])
      else { return Answer(status: 404, body: nil, contentType: nil) }
      return tile(
        setup, source: parts[1], zoom: zoom, tileX: tileX, tileY: tileY, dark: parts[0] == "dark")
    default:
      return Answer(status: 404, body: nil, contentType: nil)
    }
  }

  private static func tile(
    _ setup: Setup, source: String, zoom: UInt32, tileX: UInt32, tileY: UInt32, dark: Bool
  ) -> Answer {
    if !setup.overlays.knows(source: source) {
      log.error("no overlay draws the source \(source, privacy: .public)")
    }
    let started = ContinuousClock.now
    do {
      let bytes = try setup.overlays.tile(
        source: source, z: zoom, x: tileX, y: tileY, dark: dark, ratio: setup.ratio)
      let elapsed = ContinuousClock.now - started
      log.debug(
        "\(source, privacy: .public) \(zoom)/\(tileX)/\(tileY)\(dark ? " dark" : "", privacy: .public) in \(elapsed, privacy: .public)"
      )
      guard let bytes else { return Answer(status: 204, body: nil, contentType: nil) }
      setup.drew?(source)
      if bytes.starts(with: pngSignature) {
        return Answer(status: 200, body: bytes, contentType: "image/png")
      } else {
        return Answer(status: 200, body: bytes, contentType: "application/x-protobuf")
      }
    } catch {
      log.error("\(source, privacy: .public) \(zoom)/\(tileX)/\(tileY): \(error, privacy: .public)")
      return Answer(status: 502, body: nil, contentType: nil)
    }
  }

  private static func basemapTile(_ setup: Setup, url: URL) -> Answer {
    guard let basemap = setup.basemap else {
      return Answer(status: 503, body: nil, contentType: nil)
    }
    let answer: Answer
    do {
      let reply = try basemap(url.absoluteString)
      answer =
        reply.status == 200
        ? Answer(status: 200, body: reply.body, contentType: "application/x-protobuf")
        : Answer(status: Int(reply.status), body: nil, contentType: nil)
    } catch {
      log.debug("basemap \(url.path, privacy: .public): \(error, privacy: .public)")
      answer = Answer(status: 502, body: nil, contentType: nil)
    }
    // A 404 or 204 is ground Protomaps has no tile for, which is no failure; any other refusal
    // (a rejected key, a rate limit) is one, as on the web.
    let worked = [200, 204, 404].contains(answer.status)
    let changed = basemapWorked.withLock { last in
      defer { last = worked }
      return last != worked
    }
    if changed {
      NotificationCenter.default.post(name: worked ? .basemapLoaded : .basemapFailed, object: nil)
    }
    return answer
  }

  private static func features(_ setup: Setup, region: String, source: String) -> Answer {
    if !setup.overlays.knows(source: source) {
      log.error("no overlay draws the source \(source, privacy: .public)")
    }
    let started = ContinuousClock.now
    do {
      let bytes = try setup.overlays.features(source: source, region: region)
      let elapsed = ContinuousClock.now - started
      log.debug(
        "\(source, privacy: .public) in \(region, privacy: .public) in \(elapsed, privacy: .public)"
      )
      guard let bytes else { return Answer(status: 204, body: nil, contentType: nil) }
      return Answer(status: 200, body: bytes, contentType: "application/geo+json")
    } catch {
      log.error(
        "\(source, privacy: .public) in \(region, privacy: .public): \(error, privacy: .public)")
      return Answer(status: 502, body: nil, contentType: nil)
    }
  }

  // The answer is worked out on the queue and handed to the client on the thread that started
  // the load, as URLProtocol requires; a load stopped first is never answered.
  override public func startLoading() {
    guard let url = request.url else { return }
    // Core Foundation's run loop calls are safe from any thread.
    nonisolated(unsafe) let runLoop = CFRunLoopGetCurrent()
    let work = BlockOperation()
    work.addExecutionBlock { [weak self, unowned work] in
      guard !work.isCancelled else { return }
      let answer = Self.answer(url)
      CFRunLoopPerformBlock(runLoop, CFRunLoopMode.commonModes.rawValue) {
        self?.deliver(answer, url: url)
      }
      CFRunLoopWakeUp(runLoop)
    }
    operation.withLock { $0 = work }
    Self.queue.addOperation(work)
  }

  override public func stopLoading() {
    operation.withLock {
      $0?.cancel()
      $0 = nil
    }
  }

  private func deliver(_ answer: Answer, url: URL) {
    guard operation.withLock({ $0 }) != nil else { return }
    var headers = ["Cache-Control": "no-store"]
    if let type = answer.contentType { headers["Content-Type"] = type }
    let response = HTTPURLResponse(
      url: url, statusCode: answer.status, httpVersion: "HTTP/1.1", headerFields: headers)!
    client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
    if let body = answer.body { client?.urlProtocol(self, didLoad: body) }
    client?.urlProtocolDidFinishLoading(self)
  }
}

extension Notification.Name {
  /// Posted, off the main thread, when a basemap tile could not be had after one could.
  public static let basemapFailed = Notification.Name("cc.hafa.scenic.basemapFailed")
  /// Posted, off the main thread, when a basemap tile loads after one could not.
  public static let basemapLoaded = Notification.Name("cc.hafa.scenic.basemapLoaded")
}
