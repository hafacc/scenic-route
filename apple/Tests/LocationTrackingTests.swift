import AppCore
import Testing

private let front = TrackingInputs(permitted: true, shown: true, following: false, walking: false)

private func with(_ change: (inout TrackingInputs) -> Void) -> TrackingInputs {
  var inputs = front
  change(&inputs)
  return inputs
}

@Suite struct LocationTrackingTests {
  @Test func theMapOnScreenTracksBestOnlyWhileFollowing() {
    #expect(front.tracking == .idle)
    #expect(with { $0.following = true }.tracking == .precise)
  }

  @Test func openDirectionsKeepTrackingInTheBackground() {
    #expect(with { $0.walking = true }.tracking == .walk)
    #expect(
      with {
        $0.walking = true
        $0.shown = false
      }.tracking == .walk)
  }

  @Test func closedDirectionsStopTrackingInTheBackground() {
    #expect(with { $0.shown = false }.tracking == .off)
    #expect(
      with {
        $0.shown = false
        $0.following = true
      }.tracking == .off)
  }

  // The web asks for high accuracy only while its switch is on.
  @Test func rememberingWalksTracksBestOnScreenAndNothingMoreBehind() {
    #expect(with { $0.remembering = true }.tracking == .precise)
    #expect(
      with {
        $0.remembering = true
        $0.shown = false
      }.tracking == .off)
  }

  @Test func noPermissionTracksNothing() {
    #expect(with { $0.permitted = false }.tracking == .off)
    #expect(
      with {
        $0.permitted = false
        $0.walking = true
        $0.following = true
      }.tracking == .off)
  }
}
