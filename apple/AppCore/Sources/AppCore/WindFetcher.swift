import Foundation
import os

private let log = Logger(subsystem: "cc.hafa.scenic", category: "wind")

/// A plain HTTP GET: the body and the status.
public protocol WindTransport: Sendable {
  /// Fetches `url` with no headers beyond the platform's own.
  func get(_ url: URL) async throws -> (Data, Int)
}

/// ``WindTransport`` over a URL session.
public struct SessionTransport: WindTransport {
  private let session: URLSession

  /// A transport over `session`, by default an ephemeral one.
  public init(session: URLSession = URLSession(configuration: .ephemeral)) {
    self.session = session
  }

  /// GETs `url`, returning the body and the HTTP status.
  public func get(_ url: URL) async throws -> (Data, Int) {
    let (data, response) = try await session.data(from: url)
    return (data, (response as? HTTPURLResponse)?.statusCode ?? 0)
  }
}

/// Reads the National Weather Service's hourly forecast for a region's wind points, as
/// ``windPoints(region:)`` says and the web's `pollen/wind.ts` does.
///
/// Each point's grid forecast URL is looked up once and kept on disk under `folder` for good; a
/// grid that answers 404 has its URL looked up again once. A region's points are read together,
/// each at most once an hour; a failed read keeps the time of the last good one, so the next ask
/// tries again. Every grid read is handed to `deliver` with its point's id.
public actor WindFetcher {
  private static let api = "https://api.weather.gov"
  private static let hour: TimeInterval = 3600

  private let transport: WindTransport
  private let folder: URL
  private let deliver: @Sendable (String, Data) -> Void
  private var readAt: [String: Date] = [:]
  private var reading: Set<String> = []

  /// A fetcher keeping grid URLs under `folder` and handing grids to `deliver`.
  public init(
    transport: WindTransport, folder: URL, deliver: @escaping @Sendable (String, Data) -> Void
  ) {
    self.transport = transport
    self.folder = folder
    self.deliver = deliver
  }

  /// Reads every point of `region` not read within the hour before `now`, together.
  public func request(region: String, now: Date = .now) async {
    let due = windPoints(region: region).filter { point in
      !reading.contains(point.id)
        && (readAt[point.id].map { now.timeIntervalSince($0) >= Self.hour } ?? true)
    }
    for point in due { reading.insert(point.id) }
    await withTaskGroup(of: (String, Data?).self) { group in
      for point in due {
        group.addTask {
          do {
            return (point.id, try await self.grid(point))
          } catch {
            log.warning(
              "wind forecast for \(point.id, privacy: .public): \(error, privacy: .public)")
            return (point.id, nil)
          }
        }
      }
      for await (id, grid) in group {
        reading.remove(id)
        if let grid {
          readAt[id] = now
          deliver(id, grid)
        }
      }
    }
  }

  private func stored(_ point: WindPoint) -> URL {
    folder.appending(path: point.id)
  }

  private func gridURL(_ point: WindPoint) async throws -> URL {
    if let kept = try? String(contentsOf: stored(point), encoding: .utf8),
      let url = URL(string: kept)
    {
      return url
    } else {
      let address = String(format: "%@/points/%.4f,%.4f", Self.api, point.lat, point.lng)
      let (data, status) = try await transport.get(URL(string: address)!)
      guard status == 200 else { throw WindError.status("points", status) }
      let json = try JSONSerialization.jsonObject(with: data) as? [String: Any]
      let properties = json?["properties"] as? [String: Any]
      guard let text = properties?["forecastGridData"] as? String, let url = URL(string: text)
      else { throw WindError.noGrid }
      try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
      try? text.write(to: stored(point), atomically: true, encoding: .utf8)
      return url
    }
  }

  private func grid(_ point: WindPoint) async throws -> Data {
    var (data, status) = try await transport.get(try await gridURL(point))
    if status == 404 {
      try? FileManager.default.removeItem(at: stored(point))
      (data, status) = try await transport.get(try await gridURL(point))
    }
    guard status == 200 else { throw WindError.status("grid", status) }
    return data
  }
}

/// Why a forecast could not be read.
public enum WindError: Error {
  /// The service answered with this HTTP status.
  case status(String, Int)
  /// The points lookup named no grid forecast.
  case noGrid
}
