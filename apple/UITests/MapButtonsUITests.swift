import XCTest

/// The map's icon buttons, which VoiceOver knows by name.
final class MapButtonsUITests: XCTestCase {
  func testEveryMapButtonHasAName() {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launchArguments = [
      "-noLocation", "-fix:37.7793,-122.4193", "-region:sf", "-theme:light",
      "-time:2027-04-21T12:00",
    ]
    app.launch()
    for name in ["Share a link to this view", "Menu"] {
      let button = app.buttons[name].firstMatch
      XCTAssertTrue(button.waitForExistence(timeout: 60), name)
      XCTAssertTrue(button.isHittable, name)
    }
    // Which name depends on whether the map is following.
    let following = app.buttons["Following your location"].exists
    XCTAssertTrue(following || app.buttons["Follow your location"].exists)
  }
}
