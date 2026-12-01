import AppCore
import CoreLocation
import MapLibre

/// When In Use location: asks for it, keeps the latest fix, and says why there is none.
///
/// It tracks as closely as ``Tracking`` asks: the best fixes while the map follows or directions
/// are open, fixes to ten meters while the map sits idle, and none while the map is out of sight,
/// except through open directions, which go on with the screen locked or the app in the
/// background (the status bar shows it). Each fix calls ``onFix``, in the background too, so the
/// trip's progress is current when the app comes back, and every reading goes to
/// ``onLocations``, for the walks. While walks are remembered the map on screen gets the best
/// fixes, as the web asks for high accuracy only while its switch is on.
///
/// The map's puck shows the same fixes through ``puck``. A debug launch's `fix:` stands in for the
/// device: access is granted and that fix is the only one.
@MainActor
@Observable
final class LocationFeed: NSObject, CLLocationManagerDelegate {
  /// Why there is no fix, each with its own banner.
  enum Problem: Equatable {
    /// Access refused, or restricted.
    case denied
    /// Any other failure.
    case failed
  }

  /// Whether the location may be read and the puck shown.
  private(set) var allowed = false
  /// The latest fix.
  private(set) var fix: LatLng? {
    didSet {
      if fix != oldValue { onFix() }
    }
  }
  /// What went wrong, while its banner hasn't been dismissed.
  private(set) var problem: Problem?
  /// The launch's fixed location, if any.
  let fixed: LatLng?
  /// The map's location source.
  @ObservationIgnored let puck = PuckLocationManager()
  /// Called when the fix changes, or goes.
  @ObservationIgnored var onFix: () -> Void = {}
  /// Called with every reading the device delivers.
  @ObservationIgnored var onLocations: ([CLLocation]) -> Void = { _ in }
  /// Whether the map is on screen: the app in front with nothing over it.
  @ObservationIgnored var shown = true {
    didSet { update() }
  }
  /// Whether the map follows the location.
  @ObservationIgnored var following = false {
    didSet { update() }
  }
  /// Whether a card is chosen, so its directions are open.
  @ObservationIgnored var walking = false {
    didSet { update() }
  }
  /// Whether the streets walked are remembered.
  @ObservationIgnored var remembering = false {
    didSet { update() }
  }

  @ObservationIgnored private let manager = CLLocationManager()
  @ObservationIgnored private var dismissed: Set<Problem> = []
  @ObservationIgnored private var tracking = Tracking.off

  /// A feed of the device's location, of `fixed` alone, or (`enabled` false) of nothing.
  init(enabled: Bool, fixed: LatLng?) {
    self.fixed = fixed
    super.init()
    if let fixed {
      allowed = true
      fix = fixed
      puck.authorize(.authorizedWhenInUse)
      puck.send(CLLocation(latitude: fixed.lat, longitude: fixed.lng))
    } else if enabled {
      manager.activityType = .fitness
      // A pause in the background resumes only once the app is opened; a walker waiting at a
      // light keeps the rest of the walk.
      manager.pausesLocationUpdatesAutomatically = false
      manager.showsBackgroundLocationIndicator = true
      manager.delegate = self
    }
  }

  /// Asks for access if not asked yet, and starts the updates; a refusal already given raises
  /// its banner again.
  func ask() {
    guard fixed == nil, manager.delegate != nil else { return }
    dismissed = []
    switch manager.authorizationStatus {
    case .notDetermined: manager.requestWhenInUseAuthorization()
    case .denied, .restricted: raise(.denied)
    default: update()
    }
  }

  /// Hides a problem's banner until the next ``ask()``.
  func dismiss() {
    if let problem { dismissed.insert(problem) }
    problem = nil
  }

  private func raise(_ kind: Problem) {
    problem = dismissed.contains(kind) ? nil : kind
  }

  // Starts, changes or stops the updates to match the tracking the inputs call for.
  private func update() {
    let inputs = TrackingInputs(
      permitted: fixed == nil && manager.delegate != nil && allowed, shown: shown,
      following: following, walking: walking, remembering: remembering)
    let wanted = inputs.tracking
    guard wanted != tracking else { return }
    tracking = wanted
    if wanted == .off {
      manager.stopUpdatingLocation()
      manager.allowsBackgroundLocationUpdates = false
    } else {
      let idle = wanted == .idle
      manager.desiredAccuracy = idle ? kCLLocationAccuracyNearestTenMeters : kCLLocationAccuracyBest
      manager.distanceFilter = idle ? 10 : 5
      manager.allowsBackgroundLocationUpdates = wanted == .walk
      manager.startUpdatingLocation()
    }
  }

  nonisolated func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
    let status = manager.authorizationStatus
    Task { @MainActor in
      puck.authorize(status)
      allowed = status == .authorizedWhenInUse || status == .authorizedAlways
      if allowed {
        problem = nil
      } else if status == .denied || status == .restricted {
        fix = nil
        raise(.denied)
      }
      update()
    }
  }

  nonisolated func locationManager(
    _ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]
  ) {
    guard let last = locations.last else { return }
    Task { @MainActor in
      onLocations(locations)
      puck.send(last)
      fix = LatLng(lat: last.coordinate.latitude, lng: last.coordinate.longitude)
      problem = nil
    }
  }

  nonisolated func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
    let code = (error as? CLError)?.code
    // Core Location keeps trying after an unknown location; only a lasting failure is one.
    guard code != .locationUnknown else { return }
    let denied = code == .denied
    Task { @MainActor in
      // A momentary failure with a fix in hand changes nothing the reader sees.
      if denied {
        fix = nil
        raise(.denied)
      } else if fix == nil {
        raise(.failed)
      }
    }
  }
}

/// The map's location source: the fixes ``LocationFeed`` already has, so the map runs no location
/// updates of its own and shows none while the feed is stopped.
@MainActor
final class PuckLocationManager: NSObject, @preconcurrency MLNLocationManager {
  weak var delegate: MLNLocationManagerDelegate?
  var headingOrientation: CLDeviceOrientation = .portrait
  /// The access the feed holds.
  private(set) var authorizationStatus: CLAuthorizationStatus = .notDetermined
  private var location: CLLocation?
  private var updating = false

  /// Passes on a change of the feed's access.
  func authorize(_ status: CLAuthorizationStatus) {
    guard status != authorizationStatus else { return }
    authorizationStatus = status
    delegate?.locationManagerDidChangeAuthorization(self)
  }

  /// Passes on a fix.
  func send(_ location: CLLocation) {
    self.location = location
    if updating { delegate?.locationManager(self, didUpdate: [location]) }
  }

  func requestAlwaysAuthorization() {}

  func requestWhenInUseAuthorization() {}

  func startUpdatingLocation() {
    updating = true
    guard let location else { return }
    // Not from inside MapLibre's own call.
    Task { @MainActor in
      if updating { delegate?.locationManager(self, didUpdate: [location]) }
    }
  }

  func stopUpdatingLocation() {
    updating = false
  }

  func startUpdatingHeading() {}

  func stopUpdatingHeading() {}

  func dismissHeadingCalibrationDisplay() {}
}
