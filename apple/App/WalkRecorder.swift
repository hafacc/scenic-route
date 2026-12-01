import AppCore
import CoreLocation
import CoreMotion
import UIKit

/// Remembers walks with the app closed, and asks for the access that needs.
///
/// While the app is in front or directions are open, ``LocationFeed`` has the location and hands
/// its fixes to the walks; this runs no updates of its own. Otherwise, with the switch on and
/// Always and Motion granted, it waits on significant location changes and a 100 m circle
/// around the last fix, both of which wake or relaunch the app. A wake-up with the phone sensing
/// walking starts a walk by ``WalkRecording``'s rules: the best fixes, in the background without
/// the blue status-bar indicator, until the walk ends; then the walk is matched and the circle
/// moves to where it ended.
///
/// Switching on asks for location While Using (through the feed), then Always, then Motion. A
/// debug launch's `-walking` stands in for Core Motion, which the simulator lacks: granted, and
/// always walking.
@MainActor
@Observable
final class WalkRecorder: NSObject, CLLocationManagerDelegate {
  private static let alwaysAskedKey = "alwaysAsked"
  private static let circle = "lastFix"

  /// The access held, and the next ask.
  private(set) var access: WalkAccess
  /// Whether the location belongs to the feed: the app in front, or directions open.
  @ObservationIgnored var feedActive = false {
    didSet { if feedActive != oldValue { feedChanged() } }
  }
  /// Asks for location While Using, as the feed's own button does.
  @ObservationIgnored var askWhileUsing: () -> Void = {}

  @ObservationIgnored private let history: WalkHistory
  @ObservationIgnored private let regions: Regions
  @ObservationIgnored private let enabled: Bool
  @ObservationIgnored private let standInWalking: Bool
  @ObservationIgnored private let manager = CLLocationManager()
  @ObservationIgnored private let motion = CMMotionActivityManager()
  @ObservationIgnored private var rules = WalkRecording()
  @ObservationIgnored private var asking = false
  @ObservationIgnored private var lastFix: CLLocation?
  @ObservationIgnored private var monitor: CLMonitor?
  @ObservationIgnored private var ticker: Task<Void, Never>?
  @ObservationIgnored private var session: CLBackgroundActivitySession?
  @ObservationIgnored private var watching = false

  /// A recorder for `history` over `regions`; `enabled` false (a launch with no location or a
  /// fixed one) never asks or records.
  init(history: WalkHistory, regions: Regions, enabled: Bool, standInWalking: Bool) {
    self.history = history
    self.regions = regions
    self.enabled = enabled
    self.standInWalking = standInWalking
    access = WalkAccess(
      location: .notAsked, motion: .notAsked,
      alwaysAsked: UserDefaults.standard.bool(forKey: Self.alwaysAskedKey))
    super.init()
    access.motion = motionAccess()
    guard enabled else { return }
    manager.activityType = .fitness
    manager.pausesLocationUpdatesAutomatically = false
    manager.showsBackgroundLocationIndicator = true
    manager.delegate = self
    readLocation(manager.authorizationStatus)
    // Its events after a relaunch come only to a monitor of the same name made at launch.
    Task { [weak self] in
      let monitor = await CLMonitor("walks")
      self?.monitor = monitor
      self?.watch()
      do {
        for try await event in await monitor.events where event.state == .unsatisfied {
          self?.circleLeft()
        }
      } catch {
        WalkHistory.log("circle failed: \(error)")
      }
    }
  }

  /// The switch went on or off: on runs the asks still due, off ends any walk.
  func rememberingChanged() {
    if history.remembering {
      ask()
    } else {
      asking = false
      if rules.stop() { finish() }
    }
    watch()
  }

  /// Asks from the next step on; with nothing left to ask, opens the app's page in Settings.
  func ask() {
    guard enabled else { return }
    asking = true
    advance()
  }

  /// Reads the access again, as after a visit to Settings.
  func refresh() {
    guard enabled else { return }
    readLocation(manager.authorizationStatus)
    access.motion = motionAccess()
    watch()
  }

  /// A fix the feed received, for the circle the next background wait starts from.
  func feedFixed(_ locations: [CLLocation]) {
    if let last = locations.last { lastFix = last }
  }

  private func advance() {
    switch access.next {
    case .whileUsing:
      askWhileUsing()
    case .always:
      access.alwaysAsked = true
      UserDefaults.standard.set(true, forKey: Self.alwaysAskedKey)
      manager.requestAlwaysAuthorization()
    case .motion:
      let now = Date.now
      // Any query raises the Motion & Fitness prompt; its answer is read once it returns.
      motion.queryActivityStarting(from: now.addingTimeInterval(-60), to: now, to: .main) {
        [weak self] _, _ in
        Task { @MainActor [weak self] in
          guard let self else { return }
          access.motion = motionAccess()
          asking = false
          watch()
        }
      }
    case .none:
      asking = false
    }
  }

  // Location set back to ask next time may be asked for Always again.
  private func readLocation(_ status: CLAuthorizationStatus) {
    access.location = Self.locationAccess(status)
    if access.location == .notAsked, access.alwaysAsked {
      access.alwaysAsked = false
      UserDefaults.standard.set(false, forKey: Self.alwaysAskedKey)
    }
  }

  private func motionAccess() -> MotionAccess {
    if standInWalking {
      .granted
    } else if !CMMotionActivityManager.isActivityAvailable() {
      .unavailable
    } else {
      switch CMMotionActivityManager.authorizationStatus() {
      case .authorized: .granted
      case .notDetermined: .notAsked
      default: .refused
      }
    }
  }

  private static func locationAccess(_ status: CLAuthorizationStatus) -> LocationAccess {
    switch status {
    case .notDetermined: .notAsked
    case .authorizedWhenInUse: .whileUsing
    case .authorizedAlways: .always
    default: .refused
    }
  }

  // Waits for wake-ups while a walk could be recorded in the background (the switch on, Always
  // and Motion); stops waiting otherwise, as every wake-up would cost battery for nothing.
  private func watch() {
    let wanted = enabled && history.remembering && access.background
    if wanted != watching {
      watching = wanted
      if wanted {
        manager.startMonitoringSignificantLocationChanges()
      } else {
        manager.stopMonitoringSignificantLocationChanges()
      }
    }
    if wanted {
      moveCircle()
    } else if let monitor {
      Task { await monitor.remove(Self.circle) }
    }
  }

  private func moveCircle() {
    guard watching, let monitor, let center = lastFix?.coordinate else { return }
    Task {
      await monitor.add(
        CLMonitor.CircularGeographicCondition(center: center, radius: 100),
        identifier: Self.circle, assuming: .satisfied)
    }
  }

  private func circleLeft() {
    guard watching, !rules.recording else { return }
    // A fresh fix, which `didUpdateLocations` takes as the wake-up.
    manager.requestLocation()
  }

  private func feedChanged() {
    if feedActive {
      // The feed's fixes take over; the app in front matches what was queued.
      if rules.stop() { stopUpdates() }
    } else {
      wake(at: lastFix)
    }
  }

  private var inBackground: Bool { UIApplication.shared.applicationState == .background }

  // A wake-up: starts a walk if the rules allow, else waits on from this fix.
  private func wake(at location: CLLocation?) {
    guard enabled, !feedActive, !rules.recording, let location else { return }
    lastFix = location
    if history.remembering, access.background {
      onFootRecently { [weak self] onFoot in
        guard let self, !feedActive else { return }
        let inRegion = regions.cities.contains { $0.contains(Self.point(location)) }
        if rules.wake(allowed: true, onFootRecently: onFoot, inRegion: inRegion, at: .now) {
          begin()
        } else {
          moveCircle()
        }
      }
    } else {
      moveCircle()
    }
  }

  // On foot in the last two minutes: a reading that began then, or the latest, which may have
  // begun long before.
  private func onFootRecently(_ answer: @escaping @MainActor (Bool) -> Void) {
    if standInWalking {
      answer(true)
    } else {
      let now = Date.now
      let recent = now.addingTimeInterval(-WalkRecording.recentWalk)
      motion.queryActivityStarting(from: now.addingTimeInterval(-3600), to: now, to: .main) {
        activities, _ in
        let activities = activities ?? []
        let onFoot =
          activities.contains { $0.startDate >= recent && ($0.walking || $0.running) }
          || activities.last.map { $0.walking || $0.running } == true
        Task { @MainActor in answer(onFoot) }
      }
    }
  }

  private func begin() {
    WalkHistory.log("recording a walk")
    // Keeps the process running where iOS lets it start one.
    session = CLBackgroundActivitySession()
    // Always lets these start in the background, as a wake-up with the app closed needs.
    manager.desiredAccuracy = kCLLocationAccuracyBest
    manager.distanceFilter = kCLDistanceFilterNone
    manager.allowsBackgroundLocationUpdates = true
    manager.startUpdatingLocation()
    if !standInWalking {
      motion.startActivityUpdates(to: .main) { [weak self] activity in
        guard let activity else { return }
        let reading = Self.reading(activity)
        Task { @MainActor [weak self] in
          guard let self else { return }
          if rules.motion(reading, at: .now) { finish() }
        }
      }
    }
    // Still for minutes may bring no new reading at all.
    ticker = Task { [weak self] in
      while !Task.isCancelled {
        try? await Task.sleep(for: .seconds(30))
        guard let self, !Task.isCancelled else { return }
        if rules.tick(at: .now) { finish() }
      }
    }
  }

  private func recorded(_ location: CLLocation) {
    guard rules.recording else { return }
    lastFix = location
    history.log([location], front: false)
    let inRegion = regions.cities.contains { $0.contains(Self.point(location)) }
    // The stand-in senses a walk at every fix.
    let ended =
      rules.fix(
        location.coordinate, accuracy: location.horizontalAccuracy, inRegion: inRegion, at: .now)
      || (standInWalking && rules.motion(.walking, at: .now))
    if ended { finish() }
  }

  private func stopUpdates() {
    manager.stopUpdatingLocation()
    manager.allowsBackgroundLocationUpdates = false
    session?.invalidate()
    session = nil
    if !standInWalking { motion.stopActivityUpdates() }
    ticker?.cancel()
    ticker = nil
  }

  // The walk ended: matched while the process still runs, then the wait starts where it ended.
  private func finish() {
    WalkHistory.log("walk ended")
    stopUpdates()
    let application = UIApplication.shared
    nonisolated(unsafe) var task = UIBackgroundTaskIdentifier.invalid
    task = application.beginBackgroundTask(withName: "walk") {
      application.endBackgroundTask(task)
    }
    history.settle(front: false) {
      Task { @MainActor in application.endBackgroundTask(task) }
    }
    moveCircle()
  }

  private static func reading(_ activity: CMMotionActivity) -> WalkMotion {
    if activity.walking {
      .walking
    } else if activity.running {
      .running
    } else if activity.automotive {
      .vehicle
    } else if activity.cycling {
      .cycling
    } else if activity.stationary {
      .still
    } else {
      .unknown
    }
  }

  private static func point(_ location: CLLocation) -> LatLng {
    LatLng(lat: location.coordinate.latitude, lng: location.coordinate.longitude)
  }

  nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
    let status = manager.authorizationStatus
    Task { @MainActor in
      let next = Self.locationAccess(status)
      guard next != access.location else { return }
      readLocation(status)
      if next == .refused || (rules.recording && next != .always) {
        asking = false
        if rules.stop() { finish() }
      } else if asking {
        advance()
      }
      watch()
    }
  }

  nonisolated func locationManager(
    _ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]
  ) {
    Task { @MainActor in
      guard let last = locations.last else { return }
      if rules.recording {
        for location in locations { recorded(location) }
      } else if feedActive || !inBackground {
        lastFix = last
      } else {
        wake(at: last)
      }
    }
  }

  nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {}
}
