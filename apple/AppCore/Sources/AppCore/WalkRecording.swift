import CoreLocation
import Foundation

/// What the phone's motion sensor says the walker is doing.
public enum WalkMotion: Sendable, Equatable {
  /// Walking.
  case walking
  /// Running.
  case running
  /// Not moving.
  case still
  /// In a car, bus or train.
  case vehicle
  /// On a bike.
  case cycling
  /// Nothing the sensor is sure of.
  case unknown

  /// Whether the walker is on foot.
  public var onFoot: Bool { self == .walking || self == .running }
}

/// When a walk is remembered with the app closed, as rules the background recorder follows:
/// inputs in, whether to record out.
///
/// A wake-up starts a walk when the switch is on with Always and Motion granted, the phone sensed
/// walking or running in the last two minutes, and the fix is inside a region. The walk ends after
/// three minutes sensing stillness with the fixes not moving, thirty seconds in a vehicle or on a
/// bike, ten minutes with neither a reading on foot nor moving fixes, three hours in all, at a sure
/// fix outside every region, or when the switch or access goes. Stillness alone never ends it, so a
/// phone that misreads a walk as still doesn't cut it short while the fixes move. Android follows
/// the same rule.
public struct WalkRecording: Equatable, Sendable {
  /// How recently the phone must have sensed walking for a wake-up to start a walk.
  public static let recentWalk: TimeInterval = 120
  /// How long still ends a walk.
  public static let stillLimit: TimeInterval = 180
  /// How far a sure fix must be from where the fixes last moved to count as moving.
  public static let moveDistance: CLLocationDistance = 20
  /// The largest accuracy radius of a fix that says where the walk is: the walk matcher's own.
  public static let sureAccuracy: CLLocationAccuracy = 30
  /// How long in a vehicle or on a bike ends a walk.
  public static let rideLimit: TimeInterval = 30
  /// How long with no reading on foot ends a walk, as when the sensor goes quiet.
  public static let quietLimit: TimeInterval = 600
  /// The longest a walk is recorded.
  public static let longest: TimeInterval = 3 * 60 * 60

  /// Whether a walk is being recorded.
  public private(set) var recording = false
  private var stillSince: Date?
  // Where and when the fixes last moved.
  private var movedFrom: CLLocation?
  private var movedAt: Date?
  private var ridingSince: Date?
  private var onFootAt: Date?
  private var startedAt: Date?

  /// Not recording.
  public init() {}

  /// A wake-up with the app closed at `now`; true when it starts a walk.
  public mutating func wake(allowed: Bool, onFootRecently: Bool, inRegion: Bool, at now: Date)
    -> Bool
  {
    if !recording, allowed, onFootRecently, inRegion {
      recording = true
      stillSince = nil
      ridingSince = nil
      onFootAt = now
      startedAt = now
      return true
    } else {
      return false
    }
  }

  /// The motion sensor's latest reading at `now`; true when it ends the walk.
  public mutating func motion(_ motion: WalkMotion, at now: Date) -> Bool {
    guard recording else { return false }
    switch motion {
    case .walking, .running:
      stillSince = nil
      ridingSince = nil
      onFootAt = now
    case .still:
      ridingSince = nil
      stillSince = stillSince ?? now
    case .vehicle, .cycling:
      stillSince = nil
      ridingSince = ridingSince ?? now
    case .unknown:
      break
    }
    return check(at: now)
  }

  /// A fix at `place`, `accuracy` meters sure, taken while recording; true when it ends the walk.
  public mutating func fix(
    _ place: CLLocationCoordinate2D, accuracy: CLLocationAccuracy, inRegion: Bool, at now: Date
  ) -> Bool {
    guard recording else { return false }
    let sure = accuracy >= 0 && accuracy <= Self.sureAccuracy
    let here = CLLocation(latitude: place.latitude, longitude: place.longitude)
    if sure, !inRegion {
      return end()
    } else {
      if sure, movedFrom.map({ $0.distance(from: here) >= Self.moveDistance }) ?? true {
        movedFrom = here
        movedAt = now
      }
      return check(at: now)
    }
  }

  /// Time passing with no new reading; true when it ends the walk.
  public mutating func tick(at now: Date) -> Bool {
    recording && check(at: now)
  }

  /// The switch or access went, or the app took over; true when a walk was being recorded.
  public mutating func stop() -> Bool { end() }

  private mutating func check(at now: Date) -> Bool {
    // Stillness and quiet both count from the later of their reading and the last movement.
    func latest(_ date: Date) -> Date { max(date, movedAt ?? date) }
    let still = stillSince.map { now.timeIntervalSince(latest($0)) >= Self.stillLimit } ?? false
    let riding = ridingSince.map { now.timeIntervalSince($0) >= Self.rideLimit } ?? false
    let quiet = onFootAt.map { now.timeIntervalSince(latest($0)) >= Self.quietLimit } ?? false
    let long = startedAt.map { now.timeIntervalSince($0) >= Self.longest } ?? false
    return still || riding || quiet || long ? end() : false
  }

  private mutating func end() -> Bool {
    let was = recording
    recording = false
    stillSince = nil
    movedFrom = nil
    movedAt = nil
    ridingSince = nil
    onFootAt = nil
    startedAt = nil
    return was
  }
}

/// The location access the app holds.
public enum LocationAccess: Sendable, Equatable {
  /// Not asked yet.
  case notAsked
  /// While the app is in use.
  case whileUsing
  /// Always.
  case always
  /// Refused or restricted.
  case refused
}

/// The Motion & Fitness access the app holds.
public enum MotionAccess: Sendable, Equatable {
  /// Not asked yet.
  case notAsked
  /// Granted.
  case granted
  /// Refused or restricted.
  case refused
  /// The device has no motion sensing, as the simulator.
  case unavailable
}

/// What remembering walks with the app closed needs, and the next thing to ask for.
///
/// Switching on asks, in order, for location While Using, then Always, then Motion; any refusal
/// leaves walks remembered only while the app is open.
public struct WalkAccess: Sendable, Equatable {
  /// The next ask.
  public enum Step: Sendable, Equatable {
    /// Location While Using.
    case whileUsing
    /// Location Always, from While Using.
    case always
    /// Motion & Fitness.
    case motion
    /// Nothing left that a prompt can grant.
    case none
  }

  /// What the button beside the "only while open" line does.
  public enum Action: Sendable, Equatable {
    /// Asks again from the next step.
    case ask
    /// Opens the app's page in Settings, since iOS no longer shows a prompt.
    case openSettings
  }

  /// The location access.
  public var location: LocationAccess
  /// The motion access.
  public var motion: MotionAccess
  /// Whether iOS has shown the Always sheet, which it shows once per install.
  public var alwaysAsked: Bool

  /// Access as given.
  public init(location: LocationAccess, motion: MotionAccess, alwaysAsked: Bool) {
    self.location = location
    self.motion = motion
    self.alwaysAsked = alwaysAsked
  }

  /// Whether walks are remembered with the app closed too.
  public var background: Bool { location == .always && motion == .granted }

  /// The next ask.
  public var next: Step {
    switch location {
    case .notAsked: .whileUsing
    case .whileUsing: alwaysAsked ? .none : .always
    case .always: motion == .notAsked ? .motion : .none
    case .refused: .none
    }
  }

  /// The button beside the "only while open" line; none while the background is in effect or
  /// nothing the reader allows would bring it.
  public var action: Action? {
    if background || motion == .unavailable {
      nil
    } else {
      next == .none ? .openSettings : .ask
    }
  }
}

/// The History section's count, as the web's: `Nothing remembered yet`, `1 block remembered`,
/// `12 blocks remembered`.
public func rememberedLine(_ count: Int) -> String {
  count == 0 ? "Nothing remembered yet" : "\(count) block\(count == 1 ? "" : "s") remembered"
}
