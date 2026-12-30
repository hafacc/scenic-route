import AppCore
import CryptoKit
import Foundation
import Testing

/// The repository, found from this file: apple/Tests/GoldenRouteTests.swift.
private let repository = URL(fileURLWithPath: #filePath)
  .deletingLastPathComponent()  // Tests
  .deletingLastPathComponent()  // apple
  .deletingLastPathComponent()  // repository

private let publicFolder = repository.appendingPathComponent("web/public")
private let city = "stl"
private let lens = "historic"
// relative, as the core's own golden tests allow
private let costTolerance = 1e-9

private func readJSON(_ url: URL) throws -> [String: Any] {
  try #require(JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
}

private func sha256(_ url: URL) throws -> String {
  SHA256.hash(data: try Data(contentsOf: url)).map { String(format: "%02x", $0) }.joined()
}

/// Whether the local city files are the ones the golden routes were written from.
private func goldenInputsPresent() -> Bool {
  guard
    let golden = try? readJSON(
      repository.appendingPathComponent("shared/fixtures/routes/\(city).json")),
    let inputs = golden["inputs"] as? [String: [String: Any]]
  else { return false }
  return ["routing/\(city).bin", "transit-schedule/\(city).bin"].allSatisfy { path in
    let recorded = inputs[path]?["sha256"] as? String
    return recorded != nil && recorded == (try? sha256(publicFolder.appendingPathComponent(path)))
  }
}

/// Plans one golden route through the Rust core's bindings and checks it against the web's.
///
/// The St. Louis graph is not committed (`web/public/routing/` is built locally), so the test is
/// skipped where it is missing or has changed since `shared/fixtures/routes/stl.json` was written.
@Test(.enabled(if: goldenInputsPresent(), "the local St. Louis graph is missing or changed"))
func plansTheGoldenRoute() throws {
  let golden = try readJSON(
    repository.appendingPathComponent("shared/fixtures/routes/\(city).json"))
  let cities = try #require(
    try readJSON(repository.appendingPathComponent("shared/fixtures/cities.json"))["cities"]
      as? [[String: Any]])
  let entry = try #require(cities.first { $0["id"] as? String == city })
  let center = try #require(entry["center"] as? [String: Double])
  let version = try readJSON(publicFolder.appendingPathComponent("routing/\(city).version.json"))

  let router = try CityRouter(
    files: CityFiles(
      graph: publicFolder.appendingPathComponent("routing/\(city).bin").path,
      graphHash: try #require(version["hash"] as? String),
      keyHash: try #require(version["keyHash"] as? String),
      center: LatLng(lat: try #require(center["lat"]), lng: try #require(center["lng"])),
      evergreen: entry["evergreen"] as? Bool ?? false,
      maxFerryWaitSeconds: entry["maxFerryWaitSeconds"] as? Double,
      maxTransitWaitSeconds: entry["maxTransitWaitSeconds"] as? Double,
      transitSchedule: publicFolder.appendingPathComponent("transit-schedule/\(city).bin").path,
      ferrySchedule: nil,
      sheds: nil,
      shade: nil,
      pollen: nil
    ))

  let trip = try #require((golden["trips"] as? [[String: Any]])?.first)
  let from = try #require(trip["from"] as? [String: Double])
  let to = try #require(trip["to"] as? [String: Double])
  let ends = try router.snap(
    start: LatLng(lat: try #require(from["lat"]), lng: try #require(from["lng"])),
    dest: LatLng(lat: try #require(to["lat"]), lng: try #require(to["lng"])))
  #expect(Int(ends.start.edge) == (trip["start"] as? [String: Any])?["edge"] as? Int)
  #expect(Int(ends.dest.edge) == (trip["dest"] as? [String: Any])?["edge"] as? Int)

  let local = try #require(trip["departure"] as? String)
  let departure = try #require(
    (golden["departures"] as? [[String: Any]])?.first { $0["local"] as? String == local })
  let day = try #require(golden["departureDay"] as? String).split(separator: "-").compactMap {
    UInt32($0)
  }
  let time = local.split(separator: ":").compactMap { UInt32($0) }
  let clock = LocalClock(
    year: Int32(day[0]), month: day[1], day: day[2], secondsOfDay: time[0] * 3600 + time[1] * 60,
    epochMs: try #require(departure["dateMs"] as? Int64))

  let lenses = try #require(golden["lenses"] as? [String: [String: Any]])
  let weights = try #require(lenses[lens])
  func weight(_ name: String) throws -> Double { try #require(weights[name] as? Double) }
  func toggle(_ name: String) throws -> Bool { try #require(weights[name] as? Bool) }
  let request = RouteRequest(
    clock: clock,
    weights: Weights(
      tree: try weight("tree"), ferry: try weight("ferry"), landmark: try weight("landmark"),
      art: try weight("art"), highway: try weight("highway"), hill: try weight("hill"),
      commercial: try weight("commercial"), industrial: try weight("industrial"),
      historic: try weight("historic"), bridge: try weight("bridge"), shade: try weight("shade"),
      shelter: try weight("shelter"), familiar: try weight("familiar"),
      pollen: try weight("pollen"), transit: try weight("transit"),
      allowFerries: try toggle("allowFerries"), allowTransit: try toggle("allowTransit"),
      allowSheds: try toggle("allowSheds"), allowCrossings: try toggle("allowCrossings")),
    start: ends.start,
    dest: ends.dest)

  let route = try #require(try router.route(request: request).result)
  let expected = try #require((trip["routes"] as? [String: [String: Any]])?[lens])
  // the fixtures' step codes: the edge, or -(edge + 1) when walked b to a
  let steps = route.steps.map { $0.forward ? Int($0.edge) : -(Int($0.edge) + 1) }
  #expect(steps == expected["steps"] as? [Int])
  let cost = try #require(expected["cost"] as? Double)
  #expect(abs(route.cost - cost) <= costTolerance * max(abs(cost), abs(route.cost)))
}
