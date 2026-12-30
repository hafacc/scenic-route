import AppCore
import Foundation
import Observation

/// What moves under a still map: the time the overlays draw at, and the wind the pollen leans on.
///
/// The core draws at ``epochMs``, now unless the launch fixed it, moved to now when the app comes to
/// the foreground. ``timeVersion`` counts the hours seen, so the time-dependent sources refetch when
/// the hour changes; ``pollenVersion`` counts changes of the wind the pollen tiles lean on.
@MainActor
@Observable
final class LiveMap {
  /// The instant the overlays draw at, in milliseconds since the epoch.
  private(set) var epochMs: Int64
  /// Bumped when the hour changes.
  private(set) var timeVersion = 0
  /// Bumped when the pollen's wind may have changed.
  private(set) var pollenVersion = 0
  /// Bumped when any point's forecast lands, which may change a pollen route's winds.
  private(set) var forecasts = 0

  @ObservationIgnored private let overlays: Overlays
  @ObservationIgnored private let fixedTime: Bool
  @ObservationIgnored private let fixedWind: Bool
  @ObservationIgnored private var hour: Int64
  @ObservationIgnored private var viewPoint: (region: String, point: WindPoint)?
  @ObservationIgnored private var grids: [String: Data] = [:]
  @ObservationIgnored private var fetcher: WindFetcher?
  @ObservationIgnored private var timer: Timer?
  @ObservationIgnored private let points: [(region: String, point: WindPoint)]

  private static let hourMs: Int64 = 3_600_000

  /// Draws with `overlays` at `fixedEpochMs`, or now; `wind` fixes the pollen's wind.
  init(overlays: Overlays, regions: Regions, fixedEpochMs: Int64?, wind: LaunchOptions.Wind?) {
    self.overlays = overlays
    fixedTime = fixedEpochMs != nil
    fixedWind = wind != nil
    let now = fixedEpochMs ?? Self.now()
    epochMs = now
    hour = now / Self.hourMs
    points = regions.cities.flatMap { city in windPoints(region: city.id).map { (city.id, $0) } }
    overlays.setTime(epochMs: now)
    if let wind {
      overlays.setWindOverride(fromDeg: wind.fromDeg, speed: wind.speed)
    }
    let folder = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
      .appending(path: "nws-grid")
    fetcher = WindFetcher(transport: SessionTransport(), folder: folder) { [weak self] id, grid in
      Task { @MainActor in self?.landed(id, grid) }
    }
  }

  private static func now() -> Int64 { Int64(Date.now.timeIntervalSince1970 * 1000) }

  /// Starts the clock, which checks the hour every half minute.
  func start() {
    guard !fixedTime, timer == nil else { return }
    timer = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in
      Task { @MainActor in self?.tick() }
    }
  }

  /// Moves the time to now, as on coming to the foreground.
  func tick() {
    guard !fixedTime else { return }
    let now = Self.now()
    epochMs = now
    overlays.setTime(epochMs: now)
    if now / Self.hourMs != hour {
      hour = now / Self.hourMs
      timeVersion += 1
      requestWind()
    }
  }

  /// Follows the map's center: the nearest forecast point picks the pollen's wind.
  func cameraIdle(lat: Double, lng: Double, pollen: Bool) {
    overlays.setViewCenter(lat: lat, lng: lng)
    let nearest = nearestPoint(lat: lat, lng: lng)
    if nearest?.point.id != viewPoint?.point.id {
      // The core starts at the first point too, so only a move from a known point redraws.
      let moved = viewPoint != nil
      viewPoint = nearest
      if pollen && moved { pollenVersion += 1 }
    }
    if pollen { requestWind() }
  }

  /// Reads the forecasts of the view point's region, each at most once an hour.
  func requestWind() {
    guard !fixedWind, let fetcher, let region = viewPoint?.region else { return }
    Task { await fetcher.request(region: region) }
  }

  // The forecast's JSON is read off the main thread.
  private func landed(_ id: String, _ grid: Data) {
    guard grids[id] != grid else { return }
    grids[id] = grid
    let overlays = overlays
    Task.detached(priority: .utility) {
      guard (try? overlays.setWindForecast(pointId: id, grid: grid)) != nil else { return }
      await MainActor.run { [weak self] in
        guard let self else { return }
        forecasts += 1
        if id == viewPoint?.point.id { pollenVersion += 1 }
      }
    }
  }

  // The web's nearestPoint: the least squared distance, east scaled by the latitude's cosine.
  private func nearestPoint(lat: Double, lng: Double) -> (region: String, point: WindPoint)? {
    points.min { first, second in
      distance(first.point, lat, lng) < distance(second.point, lat, lng)
    }
  }

  private func distance(_ point: WindPoint, _ lat: Double, _ lng: Double) -> Double {
    let north = point.lat - lat
    let east = (point.lng - lng) * cos(lat * .pi / 180)
    return north * north + east * east
  }
}
