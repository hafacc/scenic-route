import XCTest

/// The menu's rows and choices, and About's list of every region's sources.
final class MenuUITests: XCTestCase {
  private var app: XCUIApplication!

  override func setUp() {
    continueAfterFailure = false
  }

  private func launch(_ theme: String, _ arguments: [String] = []) {
    app = XCUIApplication()
    app.launchArguments =
      ["-noLocation", "-region:sf", "-theme:\(theme)", "-time:2027-04-21T12:00"] + arguments
    app.launch()
  }

  private func keep(_ name: String) {
    let picture = XCTAttachment(screenshot: app.screenshot())
    picture.name = name
    picture.lifetime = .keepAlways
    add(picture)
  }

  // Scrolls until a row can be tapped, since About's list builds its rows as they come near.
  private func reach(_ element: XCUIElement) {
    for _ in 0..<12 where !(element.exists && element.isHittable) {
      app.swipeUp(velocity: .slow)
    }
    XCTAssertTrue(element.exists && element.isHittable)
  }

  func testTheMenuNamesEachRowOnce() {
    launch("light")
    let menu = app.buttons["Menu"].firstMatch
    XCTAssertTrue(menu.waitForExistence(timeout: 60))
    menu.tap()
    XCTAssertTrue(app.buttons["Feedback"].waitForExistence(timeout: 10))
    XCTAssertFalse(app.staticTexts["Tell me about a problem or an idea"].exists)
    keep("ios-menu-light")
    app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Theme'")).firstMatch.tap()
    XCTAssertTrue(app.buttons["Dark"].waitForExistence(timeout: 10))
    XCTAssertTrue(app.buttons["System"].exists)
    XCTAssertFalse(app.buttons["Dark theme"].exists)
    keep("ios-theme-light")
  }

  func testAboutListsEveryRegion() {
    for theme in ["light", "dark"] {
      launch(theme, ["-screen:about"])
      XCTAssertTrue(app.navigationBars["About"].waitForExistence(timeout: 60))
      keep("ios-about-\(theme)")
      let canopy = app.staticTexts["2017 LiDAR tree canopy · NYC OTI / NYC Parks"]
      let city = app.staticTexts["New York City"].firstMatch
      reach(city)
      XCTAssertFalse(canopy.exists)
      // Every region is closed at first, the map's own too.
      let own = app.staticTexts["Bay Area"].firstMatch
      reach(own)
      XCTAssertFalse(app.staticTexts["Tree canopy"].exists)
      city.tap()
      XCTAssertTrue(canopy.waitForExistence(timeout: 10))
      keep("ios-about-open-\(theme)")
      // Opening another leaves the first open.
      reach(own)
      own.tap()
      for _ in 0..<12 where !canopy.exists { app.swipeDown(velocity: .slow) }
      XCTAssertTrue(canopy.exists)
      // A row under the bar still counts as hittable, but the bar takes its tap.
      let bar = app.navigationBars["About"].frame.maxY
      for _ in 0..<12 where !city.exists || city.frame.minY < bar {
        app.swipeDown(velocity: .slow)
      }
      city.tap()
      XCTAssertTrue(canopy.waitForNonExistence(timeout: 10))
      reach(app.staticTexts["Tree pollen"].firstMatch)
      keep("ios-about-all-\(theme)")
      reach(app.staticTexts["Source code"].firstMatch)
      XCTAssertTrue(app.staticTexts["Privacy policy"].firstMatch.exists)
      keep("ios-about-end-\(theme)")
    }
  }
}
