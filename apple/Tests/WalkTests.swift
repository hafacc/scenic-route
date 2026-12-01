import AppCore
import CoreLocation
import Foundation
import Testing

private let regions = try! Regions.load(
  from: sharedFile("cities.json"))

private let start = Date(timeIntervalSince1970: 1_800_000_000)

private func at(_ seconds: TimeInterval) -> Date { start.addingTimeInterval(seconds) }

// Fifth Avenue at 14th Street, and points due north of it.
private let fifth = CLLocationCoordinate2D(latitude: 40.7362, longitude: -73.99334)
private func north(_ meters: Double) -> CLLocationCoordinate2D {
  CLLocationCoordinate2D(latitude: fifth.latitude + meters / 111_195, longitude: fifth.longitude)
}

private func recording() -> WalkRecording {
  var rules = WalkRecording()
  _ = rules.wake(allowed: true, onFootRecently: true, inRegion: true, at: at(0))
  return rules
}

@Suite struct WalkRecordingTests {
  @Test func aWakeUpStartsAWalkOnlyWhenAllowedOnFootAndInARegion() {
    for (allowed, onFoot, inRegion) in [
      (false, true, true), (true, false, true), (true, true, false),
    ] {
      var rules = WalkRecording()
      let started = rules.wake(
        allowed: allowed, onFootRecently: onFoot, inRegion: inRegion, at: at(0))
      #expect(!started && !rules.recording)
    }
    var rules = WalkRecording()
    let started = rules.wake(allowed: true, onFootRecently: true, inRegion: true, at: at(0))
    #expect(started && rules.recording)
    let again = rules.wake(allowed: true, onFootRecently: true, inRegion: true, at: at(0))
    #expect(!again)
  }

  @Test func threeMinutesStillEndsTheWalk() {
    var rules = recording()
    let ends = [
      rules.motion(.still, at: at(0)), rules.motion(.still, at: at(60)), rules.tick(at: at(179)),
      rules.tick(at: at(180)),
    ]
    #expect(ends == [false, false, false, true])
    #expect(!rules.recording)
  }

  @Test func walkingAgainRestartsTheStillClock() {
    var rules = recording()
    let ends = [
      rules.motion(.still, at: at(0)), rules.motion(.walking, at: at(170)),
      rules.motion(.still, at: at(175)), rules.tick(at: at(300)), rules.tick(at: at(355)),
    ]
    #expect(ends == [false, false, false, false, true])
  }

  @Test func thirtySecondsInAVehicleOrOnABikeEndsTheWalk() {
    for ride in [WalkMotion.vehicle, .cycling] {
      var rules = recording()
      let ends = [
        rules.motion(ride, at: at(0)), rules.motion(.unknown, at: at(29)),
        rules.fix(fifth, accuracy: 5, inRegion: true, at: at(30)),
      ]
      #expect(ends == [false, false, true])
    }
  }

  @Test func tenMinutesWithNothingOnFootOrThreeHoursInAllEndTheWalk() {
    var quiet = recording()
    let quietEnds = [
      quiet.motion(.unknown, at: at(300)), quiet.tick(at: at(599)), quiet.tick(at: at(600)),
    ]
    #expect(quietEnds == [false, false, true])
    var long = recording()
    var ends: [Bool] = []
    for minute in stride(from: 9.0, through: 180, by: 9) {
      ends.append(long.motion(.walking, at: at(minute * 60)))
    }
    #expect(ends.dropLast() == Array(repeating: false, count: ends.count - 1))
    #expect(ends.last == true)
  }

  @Test func stillEndsTheWalkOnlyWhenSureFixesStopMovingTwentyMeters() {
    // Fixes jittering under 20 m don't move: three minutes from the still reading ends it.
    var parked = recording()
    let parkedEnds = [
      parked.fix(fifth, accuracy: 5, inRegion: true, at: at(0)), parked.motion(.still, at: at(10)),
      parked.fix(north(15), accuracy: 5, inRegion: true, at: at(100)),
      parked.fix(fifth, accuracy: 5, inRegion: true, at: at(189)), parked.tick(at: at(190)),
    ]
    #expect(parkedEnds == [false, false, false, false, true])
    // A misread sensor on a walker: a sure fix 25 m on is movement, and the three minutes
    // count from it.
    var walking = recording()
    let walkingEnds = [
      walking.fix(fifth, accuracy: 5, inRegion: true, at: at(0)),
      walking.motion(.still, at: at(10)),
      walking.fix(north(25), accuracy: 5, inRegion: true, at: at(40)), walking.tick(at: at(190)),
      walking.tick(at: at(219)), walking.tick(at: at(220)),
    ]
    #expect(walkingEnds == [false, false, false, false, false, true])
    // A fix less sure than 30 m says nothing, even 60 m on or outside every region.
    var unsure = recording()
    let unsureEnds = [
      unsure.fix(fifth, accuracy: 5, inRegion: true, at: at(0)), unsure.motion(.still, at: at(10)),
      unsure.fix(north(60), accuracy: 31, inRegion: false, at: at(40)), unsure.tick(at: at(190)),
    ]
    #expect(unsureEnds == [false, false, false, true])
  }

  @Test func movingFixesKeepAWalkWithNoReadingOnFoot() {
    var rules = recording()
    var ends: [Bool] = []
    for step in 0...14 {
      ends.append(
        rules.fix(north(Double(step) * 25), accuracy: 5, inRegion: true, at: at(Double(step) * 60)))
    }
    // The last movement was at 840 s.
    ends += [rules.tick(at: at(1439)), rules.tick(at: at(1440))]
    #expect(ends == Array(repeating: false, count: 16) + [true])
  }

  @Test func aFixOutsideEveryRegionEndsTheWalk() {
    var rules = recording()
    let ends = [
      rules.fix(fifth, accuracy: 5, inRegion: true, at: at(0)),
      rules.fix(fifth, accuracy: 5, inRegion: false, at: at(1)),
      rules.fix(fifth, accuracy: 5, inRegion: false, at: at(2)),
    ]
    #expect(ends == [false, true, false])
  }

  @Test func stoppingSaysWhetherAWalkWasRecorded() {
    var rules = recording()
    let ends = [
      rules.stop(), rules.stop(), rules.motion(.vehicle, at: at(0)), rules.tick(at: at(600)),
    ]
    #expect(ends == [true, false, false, false])
  }
}

/// The stop rule's cases both apps run: shared/fixtures/walk-stop.json.
private struct StopCases: Decodable {
  struct Constants: Decodable {
    let stillMs, rideMs, quietMs, longestMs: Double
    let moveMeters, sureAccuracyMeters: Double
  }
  struct Case: Decodable {
    let name: String
    let events: [Event]
  }
  struct Event: Decodable {
    let atMs: Double
    let kind: String
    let recording: Bool
    let inRegion: Bool?
    let motion: String?
    let lat: Double?
    let lng: Double?
    let accuracy: Double?
  }
  let constants: Constants
  let cases: [Case]
}

private let stopCases = try! JSONDecoder().decode(
  StopCases.self,
  from: Data(contentsOf: sharedFile("walk-stop.json")))

@Suite struct WalkStopFixtureTests {
  @Test func theConstantsAreTheSharedOnes() {
    let constants = stopCases.constants
    #expect(WalkRecording.stillLimit * 1000 == constants.stillMs)
    #expect(WalkRecording.rideLimit * 1000 == constants.rideMs)
    #expect(WalkRecording.quietLimit * 1000 == constants.quietMs)
    #expect(WalkRecording.longest * 1000 == constants.longestMs)
    #expect(WalkRecording.moveDistance == constants.moveMeters)
    #expect(WalkRecording.sureAccuracy == constants.sureAccuracyMeters)
  }

  @Test(arguments: stopCases.cases.map(\.name))
  func theSharedCase(_ name: String) throws {
    let stopCase = try #require(stopCases.cases.first { $0.name == name })
    let motions: [String: WalkMotion] = [
      "walking": .walking, "running": .running, "still": .still, "vehicle": .vehicle,
      "cycling": .cycling, "unknown": .unknown,
    ]
    var rules = WalkRecording()
    for (index, event) in stopCase.events.enumerated() {
      let now = at(event.atMs / 1000)
      switch event.kind {
      case "start":
        let inRegion = try #require(event.inRegion as Bool?)
        _ = rules.wake(allowed: true, onFootRecently: true, inRegion: inRegion, at: now)
      case "motion":
        _ = rules.motion(try #require(motions[event.motion ?? ""]), at: now)
      case "fix":
        let place = CLLocationCoordinate2D(
          latitude: try #require(event.lat), longitude: try #require(event.lng))
        let inRegion = try #require(event.inRegion as Bool?)
        // No accuracy reads as CLLocation's own: negative.
        _ = rules.fix(place, accuracy: event.accuracy ?? -1, inRegion: inRegion, at: now)
      case "tick":
        _ = rules.tick(at: now)
      case "stop":
        _ = rules.stop()
      default:
        Issue.record("unknown event \(event.kind)")
      }
      #expect(rules.recording == event.recording, "event \(index) (\(event.kind) at \(event.atMs))")
    }
  }
}

@Suite struct WalkAccessTests {
  @Test func switchingOnAsksWhileUsingThenAlwaysThenMotion() {
    var access = WalkAccess(location: .notAsked, motion: .notAsked, alwaysAsked: false)
    #expect(access.next == .whileUsing)
    access.location = .whileUsing
    #expect(access.next == .always)
    access.location = .always
    #expect(access.next == .motion)
    access.motion = .granted
    #expect(access.next == .none)
    #expect(access.background)
    #expect(access.action == nil)
  }

  @Test func anyRefusalRemembersOnlyWhileOpen() {
    let refusals = [
      WalkAccess(location: .refused, motion: .notAsked, alwaysAsked: false),
      WalkAccess(location: .whileUsing, motion: .notAsked, alwaysAsked: true),
      WalkAccess(location: .always, motion: .refused, alwaysAsked: true),
    ]
    for access in refusals {
      #expect(!access.background)
      #expect(access.next == .none)
      #expect(access.action == .openSettings)
    }
  }

  @Test func theButtonAsksWhilePromptsRemainAndHidesWithoutMotionSensing() {
    #expect(WalkAccess(location: .notAsked, motion: .notAsked, alwaysAsked: false).action == .ask)
    #expect(WalkAccess(location: .whileUsing, motion: .notAsked, alwaysAsked: false).action == .ask)
    #expect(WalkAccess(location: .always, motion: .notAsked, alwaysAsked: true).action == .ask)
    #expect(
      WalkAccess(location: .always, motion: .unavailable, alwaysAsked: true).action == nil)
  }
}

// The web's settings-walks-section.svelte count.
@Test func theCountReadsAsTheWebs() {
  #expect(rememberedLine(0) == "Nothing remembered yet")
  #expect(rememberedLine(1) == "1 block remembered")
  #expect(rememberedLine(12) == "12 blocks remembered")
}

@Test func aFixKeepsItsOwnTimeAndDropsWhatIOSDoesNotKnow() throws {
  let when = Date(timeIntervalSince1970: 1_800_000_000.25)
  let coordinate = CLLocationCoordinate2D(latitude: 40.7359, longitude: -73.9911)
  let moving = CLLocation(
    coordinate: coordinate, altitude: 0, horizontalAccuracy: 8, verticalAccuracy: -1,
    course: -1, speed: 1.4, timestamp: when)
  let fix = try #require(WalkFix(moving))
  #expect(fix.lat == 40.7359 && fix.lng == -73.9911)
  #expect(fix.accuracy == 8 && fix.speed == 1.4)
  #expect(fix.atMs == 1_800_000_000_250)
  let noSpeed = CLLocation(
    coordinate: coordinate, altitude: 0, horizontalAccuracy: 8, verticalAccuracy: -1,
    course: -1, speed: -1, timestamp: when)
  #expect(try #require(WalkFix(noSpeed)).speed == nil)
  let invalid = CLLocation(
    coordinate: coordinate, altitude: 0, horizontalAccuracy: -1, verticalAccuracy: -1,
    course: -1, speed: 1, timestamp: when)
  #expect(WalkFix(invalid) == nil)
}

/// Counts the walks' change notices.
private final class Heard: WalksListener, @unchecked Sendable {
  var changes = 0
  func changed() { changes += 1 }
}

// The web's "forgetting clears every city", over the app's own file.
@Test func theWalksFileIsKeptOutOfBackupsAndForgettingEmptiesIt() throws {
  let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    .appending(path: "walks")
  let walks = try WalkFile.open(in: folder, regions: regions)
  #expect(FileManager.default.fileExists(atPath: folder.appending(path: "walks.sqlite").path))
  let values = try folder.resourceValues(forKeys: [.isExcludedFromBackupKey])
  #expect(values.isExcludedFromBackup == true)
  #expect(walks.count() == 0)
  #expect(!walks.here(region: "nyc", nowMs: 1_800_000_000_000))
  let heard = Heard()
  walks.subscribe(listener: heard)
  let version = walks.version()
  walks.log(fixes: [
    WalkFix(lat: 40.7359, lng: -73.9911, accuracy: 5, speed: 1.4, atMs: 1_800_000_000_000)
  ])
  try walks.forget()
  #expect(heard.changes == 1)
  #expect(walks.version() != version)
  #expect(try WalkFile.open(in: folder, regions: regions).count() == 0)
}
