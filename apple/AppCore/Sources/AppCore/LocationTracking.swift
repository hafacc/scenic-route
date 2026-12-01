/// How closely the location is tracked, from none to a walk that goes on behind the lock screen.
public enum Tracking: Sendable {
  /// No updates.
  case off
  /// Fixes to ten meters, for the dot while the map sits idle.
  case idle
  /// The best fixes, while the map follows the walker or walks are remembered.
  case precise
  /// The best fixes, going on with the screen locked or the app in the background.
  case walk
}

/// What the app asks of the location, and the tracking that calls for.
public struct TrackingInputs: Equatable, Sendable {
  /// Whether the location may be read.
  public var permitted: Bool
  /// Whether the map is on screen: the app in front with nothing over it.
  public var shown: Bool
  /// Whether the map follows the location.
  public var following: Bool
  /// Whether a card is chosen, so its directions are open.
  public var walking: Bool
  /// Whether the streets walked are remembered, which needs the best fixes, as the web asks for
  /// high accuracy only while its switch is on.
  public var remembering: Bool

  /// The inputs as given.
  public init(
    permitted: Bool, shown: Bool, following: Bool, walking: Bool, remembering: Bool = false
  ) {
    self.permitted = permitted
    self.shown = shown
    self.following = following
    self.walking = walking
    self.remembering = remembering
  }

  /// The tracking these call for: open directions keep it going anywhere, else only the map on
  /// screen, at its best while following or remembering.
  public var tracking: Tracking {
    if !permitted {
      .off
    } else if walking {
      .walk
    } else if !shown {
      .off
    } else {
      following || remembering ? .precise : .idle
    }
  }
}
