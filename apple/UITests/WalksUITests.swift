import XCTest

/// Drives Settings' History section, the switch, its state line, the count and Forget, and the
/// question before stored maps are cleared.
final class WalksUITests: XCTestCase {
  private var app: XCUIApplication!

  override func setUp() {
    continueAfterFailure = false
  }

  private func launch(_ arguments: [String]) {
    app = XCUIApplication()
    app.launchArguments = ["-region:nyc", "-theme:light", "-screen:settings"] + arguments
    app.launch()
  }

  private var rememberSwitch: XCUIElement {
    app.switches["Remember where I walk"].firstMatch
  }

  // A SwiftUI toggle in a form takes the tap on its switch, at the row's trailing end; a tap
  // while the form is still settling can be dropped, so it is retried.
  private func flip() {
    let before = isOn()
    for _ in 0..<3 where isOn() == before {
      rememberSwitch.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.5)).tap()
      let changed = NSPredicate { _, _ in self.isOn() != before }
      _ = XCTWaiter.wait(
        for: [XCTNSPredicateExpectation(predicate: changed, object: nil)], timeout: 3)
    }
  }

  private func isOn() -> Bool { rememberSwitch.value as? String == "1" }

  /// The section shows above Offline maps with the web's copy; switching on says what is
  /// remembered, and Forget waits for something to forget.
  func testTheHistorySectionShowsTheSwitchCountAndForget() {
    // The simulator has no motion sensing; the stand-in walker grants it.
    launch(["-noLocation", "-walking"])
    XCTAssertTrue(rememberSwitch.waitForExistence(timeout: 30))
    XCTAssertTrue(app.staticTexts["History"].exists)
    let history = app.staticTexts["History"].frame.minY
    XCTAssertLessThan(history, app.staticTexts["Offline maps"].frame.minY)
    if isOn() { flip() }
    XCTAssertTrue(
      app.staticTexts["Remembering only while the app is open."].waitForNonExistence(timeout: 5))
    let forget = app.buttons["Forget my walks"]
    if app.staticTexts["Nothing remembered yet"].exists {
      XCTAssertFalse(forget.isEnabled)
    }
    flip()
    XCTAssertTrue(isOn())
    // No location in this launch, so nothing is remembered with the app closed.
    XCTAssertTrue(
      app.staticTexts["Remembering only while the app is open."].waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["Allow Always"].exists)
    flip()
    XCTAssertFalse(isOn())
  }

  /// Forget asks first: Cancel keeps the walks, and only the question's own Forget erases them.
  func testForgettingAsksFirst() {
    launch(["-noLocation", "-walking", "-walked"])
    let forget = app.buttons["Forget my walks"]
    XCTAssertTrue(forget.waitForExistence(timeout: 30))
    let ready = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in forget.isEnabled && forget.isHittable }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [ready], timeout: 30), .completed)
    forget.tap()
    let question = app.alerts["Forget your walk history?"]
    XCTAssertTrue(question.waitForExistence(timeout: 5))
    XCTAssertTrue(
      question.staticTexts[
        "This erases every street remembered on this device. It can't be undone."
      ].exists)
    question.buttons["Cancel"].tap()
    XCTAssertTrue(question.waitForNonExistence(timeout: 5))
    XCTAssertTrue(forget.isEnabled)
    forget.tap()
    XCTAssertTrue(question.waitForExistence(timeout: 5))
    question.buttons["Forget"].tap()
    let forgotten = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in !forget.isEnabled }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [forgotten], timeout: 10), .completed)
  }

  /// Clearing stored maps asks first: Cancel keeps them, and only the question's own Clear erases
  /// them. Offline, so the map under Settings fetches nothing back.
  func testClearingStoredMapsAsksFirst() {
    launch(["-noLocation", "-offline"])
    let clear = app.buttons["Clear stored maps"]
    XCTAssertTrue(clear.waitForExistence(timeout: 30))
    let usage = app.staticTexts.matching(NSPredicate(format: "label ENDSWITH ' kept'"))
    let kept = usage.firstMatch.exists ? usage.firstMatch.label : nil
    clear.tap()
    let question = app.alerts["Clear stored maps?"]
    XCTAssertTrue(question.waitForExistence(timeout: 5))
    XCTAssertTrue(
      question.staticTexts[
        "This erases the maps kept from places you have looked at. Downloaded regions stay."
      ].exists)
    question.buttons["Cancel"].tap()
    XCTAssertTrue(question.waitForNonExistence(timeout: 5))
    if let kept { XCTAssertEqual(usage.firstMatch.label, kept) }
    clear.tap()
    XCTAssertTrue(question.waitForExistence(timeout: 5))
    question.buttons["Clear"].tap()
    XCTAssertTrue(app.staticTexts["Nothing kept yet"].waitForExistence(timeout: 30))
  }

  /// With location never asked (reset it first: `xcrun simctl privacy <device> reset all
  /// cc.hafa.scenic`), switching on asks While Using, then Always; keeping While Using leaves
  /// walks remembered only while the app is open, and the button then opens Settings.
  func testRefusingAlwaysRemembersOnlyWhileOpen() throws {
    let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    launch(["-walking"])
    // The map asks While Using at launch, before Settings shows.
    let whileUsing = springboard.buttons["Allow While Using App"]
    guard whileUsing.waitForExistence(timeout: 15) else {
      throw XCTSkip("location was already asked; reset it to run this")
    }
    whileUsing.tap()
    XCTAssertTrue(rememberSwitch.waitForExistence(timeout: 30))
    if isOn() { flip() }
    flip()
    let keep = springboard.buttons["Keep Only While Using"]
    XCTAssertTrue(keep.waitForExistence(timeout: 15))
    // A tap while the sheet is still animating in is dropped.
    while keep.exists {
      keep.tap()
      _ = keep.waitForNonExistence(timeout: 2)
    }
    XCTAssertTrue(
      app.staticTexts["Remembering only while the app is open."].waitForExistence(timeout: 5))
    XCTAssertTrue(app.buttons["Open Settings"].waitForExistence(timeout: 5))
  }
}
