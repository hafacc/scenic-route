import XCTest

/// Drives the trip sheet and the map by touch, from a state the debug launch options set: St.
/// Louis at noon on a fixed day, with no location, reading live data.
final class TripUITests: XCTestCase {
  /// A start and destination across downtown St. Louis.
  private static let start = (lat: 38.6270, lng: -90.1994)
  private static let dest = (lat: 38.6362, lng: -90.2330)
  private static let trip =
    "#from=\(start.lat),\(start.lng)&to=\(dest.lat),\(dest.lng)&city=stl"
  // Plans and the region's data can take a while on first run.
  private static let patience: TimeInterval = 180

  private var app: XCUIApplication!

  override func setUp() {
    continueAfterFailure = false
  }

  private func launch(_ arguments: [String]) {
    app = XCUIApplication()
    app.launchArguments =
      [
        "-noLocation", "-lens:naturalist", "-hidden:", "-extras:", "-pollenOff:",
        "-theme:light", "-time:2027-04-21T12:00", "-wind:250,4",
      ] + arguments
    app.launch()
  }

  // By role, since a field's label follows its placeholder.
  private func field(_ role: String) -> XCUIElement { app.textFields["field-\(role)"].firstMatch }

  private func value(_ element: XCUIElement) -> String { element.value as? String ?? "" }

  // Waits for an element to settle on screen: right after launch, under load, it can still sit
  // off screen mid-transition, and a tap there fails.
  private func waitHittable(_ element: XCUIElement, timeout: TimeInterval = 30) {
    let predicate = NSPredicate { _, _ in element.isHittable }
    let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [expectation], timeout: timeout), .completed)
  }

  // Waits for an element's value to satisfy `test`.
  private func waitFor(
    _ element: XCUIElement, timeout: TimeInterval = 30, _ test: @escaping (String) -> Bool
  ) {
    let predicate = NSPredicate { _, _ in test(element.value as? String ?? "") }
    let expectation = XCTNSPredicateExpectation(predicate: predicate, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [expectation], timeout: timeout), .completed)
  }

  // By label: the handle is adjustable, so its type is not a plain button's.
  private var handle: XCUIElement {
    app.descendants(matching: .any)["Sheet Grabber"].firstMatch
  }

  // Waits for an element to stop moving, as when the sheet changes size under it.
  private func settled(_ element: XCUIElement) {
    var last = CGRect.null
    let still = NSPredicate { _, _ in
      defer { last = element.frame }
      return element.frame == last
    }
    let expectation = XCTNSPredicateExpectation(predicate: still, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [expectation], timeout: 30), .completed)
  }

  /// Search a place, pick its row, then "Get directions" makes it the destination.
  func testSearchAPlaceAndGetDirections() {
    launch(["-link:#at=38.6270,-90.1994,15&city=stl"])
    let search = field("idle")
    XCTAssertTrue(search.waitForExistence(timeout: 30))
    waitHittable(search)
    search.tap()
    search.typeText("busch stadium")
    let row = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'Busch'")).firstMatch
    XCTAssertTrue(row.waitForExistence(timeout: Self.patience))
    let picked = row.label
    row.tap()
    XCTAssertEqual(value(search), picked)
    app.buttons["Get directions"].tap()
    XCTAssertTrue(app.buttons["Close directions"].waitForExistence(timeout: 10))
    XCTAssertEqual(value(field("dest")), picked)
    XCTAssertTrue(field("start").exists)
  }

  /// Pick a start on the map, swap the ends, clear the destination, and close the card.
  func testPickSwapClearAndClose() {
    launch(["-link:#to=\(Self.dest.lat),\(Self.dest.lng)&city=stl"])
    let start = field("start")
    XCTAssertTrue(start.waitForExistence(timeout: 30))
    XCTAssertTrue(app.staticTexts["Set a start point or wait for your location to load"].exists)
    app.buttons["Pick start on the map"].tap()
    XCTAssertTrue(app.staticTexts["Tap the map to set your start"].waitForExistence(timeout: 10))
    // Right of the legends and above the sheet.
    app.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.45)).tap()
    XCTAssertTrue(start.waitForExistence(timeout: 30))
    waitFor(start) { !$0.isEmpty && $0 != "Pick a starting point" }
    let startLabel = value(start)
    let destLabel = value(field("dest"))
    app.buttons["Swap start and destination"].tap()
    waitFor(field("dest")) { $0 == startLabel }
    XCTAssertEqual(value(start), destLabel)
    app.buttons["Clear destination"].tap()
    waitFor(field("dest")) { $0.isEmpty || $0 == "Where to?" }
    app.buttons["Close directions"].firstMatch.tap()
    XCTAssertTrue(field("idle").waitForExistence(timeout: 10))
    XCTAssertFalse(app.buttons["Swap start and destination"].exists)
  }

  /// A trip's cards land; tapping one shows its directions, and Back offers them all again.
  func testCardsAndAChosenCard() {
    launch(["-link:\(Self.trip)"])
    let first = app.buttons["card-1"]
    XCTAssertTrue(first.waitForExistence(timeout: Self.patience))
    XCTAssertTrue(first.label.hasPrefix("1 "))
    XCTAssertTrue(app.buttons["card-2"].exists)
    first.tap()
    let back = app.buttons["Back to the other routes"]
    XCTAssertTrue(back.waitForExistence(timeout: 10))
    let firstRow = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Walk '"))
    XCTAssertTrue(firstRow.firstMatch.waitForExistence(timeout: 30))
    XCTAssertTrue(app.buttons["Navigate this route in Google Maps"].exists)
    XCTAssertFalse(app.buttons["card-2"].exists)
    back.tap()
    XCTAssertTrue(app.buttons["card-2"].waitForExistence(timeout: Self.patience))
  }

  /// Minimize turns the chosen card into its next step and itself into Expand, in one place.
  func testMinimizeAndExpandDirections() {
    launch(["-link:\(Self.trip)&alt=1&sun=neutral&hills=any&ferries=1"])
    let back = app.buttons["Back to the other routes"]
    XCTAssertTrue(back.waitForExistence(timeout: Self.patience))
    let minimize = app.buttons["Minimize directions"]
    waitHittable(minimize)
    let close = app.buttons["Close directions"].firstMatch
    // The system draws a sheet short of full height at about 0.96 of its size.
    for button in [minimize, close] {
      XCTAssertGreaterThanOrEqual(button.frame.width, 42)
      XCTAssertGreaterThanOrEqual(button.frame.height, 42)
    }
    let column = minimize.frame.midX
    XCTAssertLessThan(column, close.frame.midX)
    minimize.tap()
    // The row under it reads the same, so the corner's is told by its place.
    let expands = app.buttons.matching(NSPredicate(format: "label == 'Expand directions'"))
    XCTAssertTrue(expands.firstMatch.waitForExistence(timeout: 10))
    XCTAssertFalse(back.exists)
    let corner = expands.allElementsBoundByIndex.first { abs($0.frame.midX - column) < 1 }
    XCTAssertNotNil(corner)
    corner?.tap()
    XCTAssertTrue(back.waitForExistence(timeout: 10))
  }

  /// The pin's sheets end the same gap under their last row, at the default text size, the two
  /// largest short of the accessibility ones and one of those.
  func testTheGapUnderTheSearchFieldGetDirectionsAndThePickHint() {
    for size in Self.textSizes {
      launch(["-link:#at=38.6270,-90.1994,15&city=stl"] + textSize(size))
      let search = field("idle")
      XCTAssertTrue(search.waitForExistence(timeout: 30))
      // As tall as the field it ends.
      let pick = app.buttons["Pick destination on the map"]
      assertGap(under: pick, half: size.row / 2, "the search field at \(size.name)")
      pick.tap()
      let hint = app.staticTexts["Tap the map to set your destination"]
      XCTAssertTrue(hint.waitForExistence(timeout: 10))
      assertGap(under: hint, half: size.row / 2, "the pick hint at \(size.name)")
      app.coordinate(withNormalizedOffset: CGVector(dx: 0.8, dy: 0.45)).tap()
      let directions = app.buttons["Get directions"]
      XCTAssertTrue(directions.waitForExistence(timeout: 10))
      assertGap(under: directions, "Get directions at \(size.name)")
    }
  }

  /// A trip's sheets end the same gap under their last row, a list's once scrolled to its end.
  func testTheGapUnderCardsDirectionsAndTheMinimizedRow() {
    for size in Self.textSizes {
      launch(["-link:\(Self.trip)"] + textSize(size))
      XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
      settled(app.buttons["card-1"])
      let cards = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH 'card-'"))
      let last = cards.element(boundBy: cards.count - 1)
      assertGap(under: last, "the cards at \(size.name)")
      app.buttons["card-1"].tap()
      XCTAssertTrue(app.buttons["Back to the other routes"].waitForExistence(timeout: 10))
      // Larger text can make the last step taller than its glyph.
      if size.name == "L" {
        assertGapUnderTheLastStep("the directions")
        handle.tap()
        waitFor(handle) { $0 == "Expanded" }
        assertGapUnderTheLastStep("the directions at full height", scale: 1)
      }
      app.buttons["Minimize directions"].tap()
      let row = app.buttons.matching(NSPredicate(format: "label == 'Expand directions'"))
      XCTAssertTrue(row.firstMatch.waitForExistence(timeout: 10))
      let widest = row.allElementsBoundByIndex.max { $0.frame.width < $1.frame.width }!
      assertGap(under: widest, "the minimized row at \(size.name)")
    }
  }

  /// The lines a trip can wait on or fail with end the same gap above the sheet's edge.
  func testTheGapUnderATripsLines() {
    launch(["-link:#to=\(Self.dest.lat),\(Self.dest.lng)&city=stl"])
    let waiting = app.staticTexts["Set a start point or wait for your location to load"]
    XCTAssertTrue(waiting.waitForExistence(timeout: 30))
    assertGap(under: waiting, "the waiting line")
    launch(["-link:#from=\(Self.start.lat),\(Self.start.lng)&to=41.5,-73.0&city=stl"])
    let error = app.staticTexts.matching(NSPredicate(format: "label CONTAINS 'outside'")).firstMatch
    XCTAssertTrue(error.waitForExistence(timeout: 30))
    assertGap(under: error, "the error line")
  }

  /// The picked lens is named with no trip open and never beside a trip's buttons, whichever lens
  /// it is and however the sheet stands.
  func testTheLensIsNamedOnlyWithNoTripOpen() {
    launch(["-link:\(Self.trip)"])
    XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
    for lens in ["Rain", "Naturalist"] {
      pick(lens)
      assertNamed(lens, false)
    }
    let card = app.buttons["card-1"]
    let landed = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in card.exists && card.isEnabled }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [landed], timeout: Self.patience), .completed)
    card.tap()
    XCTAssertTrue(app.buttons["Minimize directions"].waitForExistence(timeout: 10))
    assertNamed("Naturalist", false)
    app.buttons["Minimize directions"].tap()
    assertNamed("Naturalist", false)
    app.buttons["Close directions"].firstMatch.tap()
    for lens in ["Naturalist", "Rain"] {
      pick(lens)
      assertNamed(lens, true)
    }
  }

  // By its place: XCTest finds no hit point in a chip that moved for the picked one's name.
  private func pick(_ lens: String) {
    app.buttons[lens].firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
  }

  // An unnamed chip is a circle.
  private func assertNamed(_ lens: String, _ named: Bool, line: UInt = #line) {
    let chip = app.buttons[lens].firstMatch
    let picked = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in chip.isSelected }, object: nil)
    XCTAssertEqual(XCTWaiter().wait(for: [picked], timeout: 10), .completed, line: line)
    settled(chip)
    if named {
      XCTAssertGreaterThan(chip.frame.width, 45, line: line)
    } else {
      XCTAssertLessThan(chip.frame.width, 35, line: line)
    }
  }

  // A text size and the least height its fields and minimized row take.
  private static let textSizes: [(name: String, row: CGFloat)] = [
    ("L", 44), ("XXL", 44), ("XXXL", 44), ("AccessibilityL", 52),
  ]

  private func textSize(_ size: (name: String, row: CGFloat)) -> [String] {
    ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategory\(size.name)"]
  }

  // Asserts that `element`'s foot, or that of what stands `half` of the sheet's points either side
  // of its middle, ends 34 points above the screen's bottom: 26 above a floating sheet's edge,
  // which the system keeps 8 points up, drawing the sheet at 0.96 of its size.
  private func assertGap(
    under element: XCUIElement, half: CGFloat? = nil, scale: CGFloat = 0.96, _ what: String,
    line: UInt = #line
  ) {
    let gap = { [app] in
      app!.frame.maxY - (half.map { element.frame.midY + $0 * scale } ?? element.frame.maxY)
    }
    // The sheet follows its rows once they settle.
    let fits = XCTNSPredicateExpectation(
      predicate: NSPredicate { _, _ in abs(gap() - 34) <= 1.5 }, object: nil)
    _ = XCTWaiter().wait(for: [fits], timeout: 5)
    settled(element)
    XCTAssertEqual(gap(), 34, accuracy: 1.5, "under \(what)", line: line)
  }

  // Drags the turn list up until its last row stops, then measures to that row's glyph, 28 points
  // tall and centered 2 above the row's middle.
  private func assertGapUnderTheLastStep(
    _ what: String, scale: CGFloat = 0.96, line: UInt = #line
  ) {
    let arrive = app.descendants(matching: .any).matching(
      NSPredicate(format: "label BEGINSWITH 'Arrive'")
    ).firstMatch
    let from = app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.85))
    var last = CGRect.null
    for _ in 0..<20 {
      from.press(forDuration: 0.05, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -250)))
      guard arrive.exists else { continue }
      settled(arrive)
      if arrive.frame == last { break }
      last = arrive.frame
    }
    XCTAssertTrue(arrive.exists, line: line)
    assertGap(under: arrive, half: 12, scale: scale, what, line: line)
  }

  /// The genus key folds to one row, stays folded over a relaunch, and unfolds with a genus
  /// switched off still off.
  func testFoldTheGenusKey() {
    let link = ["-link:#at=38.6270,-90.1994,15&city=stl"]
    launch(link)
    let key = app.buttons["Genus colors"]
    XCTAssertTrue(key.waitForExistence(timeout: Self.patience))
    waitHittable(key)
    if value(key) == "Collapsed" { key.tap() }
    waitFor(key) { $0 == "Expanded" }
    XCTAssertGreaterThanOrEqual(key.frame.height, 44)
    let oak = app.switches["Oak"]
    XCTAssertEqual(value(oak), "On")
    oak.tap()
    // Near the edges, which the taps past the glass reach.
    key.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.05)).tap()
    waitFor(key) { $0 == "Collapsed" }
    XCTAssertGreaterThanOrEqual(key.frame.height, 44)
    XCTAssertFalse(oak.exists)
    key.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.95)).tap()
    XCTAssertTrue(oak.waitForExistence(timeout: 10))
    XCTAssertEqual(value(oak), "Off")
    key.tap()
    waitFor(key) { $0 == "Collapsed" }
    app.terminate()
    launch(link)
    XCTAssertTrue(key.waitForExistence(timeout: Self.patience))
    waitFor(key) { $0 == "Collapsed" }
    key.tap()
    waitFor(key) { $0 == "Expanded" }
  }

  /// Both legends share their edges and columns: New York's layer card over its genus key, open
  /// and folded.
  func testTheLegendsLineUp() {
    launch(["-link:#at=40.7215,-73.98,14&city=nyc"])
    let key = app.buttons["Genus colors"]
    XCTAssertTrue(key.waitForExistence(timeout: Self.patience))
    waitHittable(key)
    if value(key) == "Collapsed" { key.tap() }
    waitFor(key) { $0 == "Expanded" }
    let layers = app.otherElements["Layers"]
    let genera = app.otherElements["Genus colors"]
    XCTAssertEqual(layers.frame.minX, genera.frame.minX, accuracy: 0.5)
    XCTAssertEqual(layers.frame.maxX, genera.frame.maxX, accuracy: 0.5)
    for (layer, genus) in [("Ferry routes", "Oak"), ("Subway", "London planetree")] {
      let (above, below) = (app.switches[layer].frame, app.switches[genus].frame)
      XCTAssertEqual(above.minX, below.minX, accuracy: 0.5)
      XCTAssertEqual(above.width, below.width, accuracy: 0.5)
    }
    let (cardWidth, cardEdge) = (genera.frame.width, genera.frame.minX)
    key.tap()
    waitFor(key) { $0 == "Collapsed" }
    XCTAssertEqual(key.frame.minX, cardEdge, accuracy: 0.5)
    XCTAssertEqual(key.frame.width, cardWidth, accuracy: 0.5)
    XCTAssertEqual(key.frame.width, layers.frame.width, accuracy: 0.5)
    // The folded row's square and word stand under the squares and names of the first column.
    let column = app.switches["Ferry routes"].frame.minX + 4
    let words = key.frame.inset(by: UIEdgeInsets(top: 0, left: 34, bottom: 0, right: 60))
    let dark = { (red: Int, green: Int, blue: Int) in max(red, green, blue) < 150 }
    let picture = Pixels(app.screenshot(), points: app.frame.width)
    let word = picture.firstX(in: words, where: dark)
    let mint = picture.firstX(in: key.frame) { red, green, blue in
      abs(red - 20) < 12 && abs(green - 184) < 12 && abs(blue - 166) < 12
    }
    XCTAssertEqual(mint ?? 0, column, accuracy: 1)
    XCTAssertEqual(word ?? 0, column + 20, accuracy: 1.5)
  }

  /// The chip nearest the sheet's handle takes a tap at its center and near its top, at the
  /// sheet's resting, middle and large sizes and with a trip's cards put down.
  func testTheChipsUnderTheHandleTakeTaps() {
    let trip = "-link:#from=40.7359,-73.9911&to=40.7527,-73.9772&city=nyc"
    let sizes: [(name: String, link: String, handleTaps: Int)] = [
      ("resting", "-link:#at=40.7215,-73.98,14&city=nyc", 0),
      ("middle", trip, 0),
      ("cards put down", trip, 1),
      ("large", trip + "&alt=1", 1),
    ]
    for size in sizes {
      // How far under the chip's top the tap lands; nil at its center.
      for depth in [nil, 4] as [CGFloat?] {
        launch([size.link])
        let what = "\(size.name), \(depth.map { "\($0) points down" } ?? "center")"
        let chips = ["Naturalist", "Rain", "Historic", "Street life", "Pollen"]
          .map { app.buttons[$0].firstMatch }
        XCTAssertTrue(chips[0].waitForExistence(timeout: 30))
        if size.link.hasSuffix("alt=1") {
          XCTAssertTrue(
            app.buttons["Back to the other routes"].waitForExistence(timeout: Self.patience))
        } else if size.link == trip {
          XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
        }
        settled(chips[0])
        for _ in 0..<size.handleTaps {
          handle.tap()
          settled(chips[0])
        }
        let middle = app.frame.midX
        let chip = chips.filter { $0.exists && !$0.isSelected }.min {
          abs($0.frame.midX - middle) < abs($1.frame.midX - middle)
        }!
        let height = chip.frame.height
        chip.coordinate(
          withNormalizedOffset: CGVector(dx: 0.5, dy: depth.map { $0 / height } ?? 0.5)
        ).tap()
        let picked = XCTNSPredicateExpectation(
          predicate: NSPredicate { _, _ in chip.isSelected }, object: nil)
        XCTAssertEqual(XCTWaiter().wait(for: [picked], timeout: 10), .completed, what)
        app.terminate()
      }
    }
  }

  /// The handle's tap steps the sheet up, then from the top back down, and it drags the sheet.
  func testTheHandleSizesTheSheet() {
    launch(["-link:\(Self.trip)&alt=1&sun=neutral&hills=any&ferries=1"])
    XCTAssertTrue(app.buttons["Back to the other routes"].waitForExistence(timeout: Self.patience))
    waitFor(handle) { $0 == "Half screen" }
    for size in ["Expanded", "Collapsed", "Half screen"] {
      settled(handle)
      handle.tap()
      waitFor(handle) { $0 == size }
    }
    settled(handle)
    let grip = handle.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
    grip.press(forDuration: 0.1, thenDragTo: grip.withOffset(CGVector(dx: 0, dy: -400)))
    waitFor(handle) { $0 == "Expanded" }
  }

  /// In every region, every lens lists its layers in the same two columns, filled in order.
  func testEveryLensListsItsLayersInTwoColumns() {
    for (city, center) in [
      ("nyc", "40.7215,-73.98"), ("sf", "37.7749,-122.4194"), ("stl", "38.6370,-90.2300"),
      ("phl", "39.9500,-75.1650"),
    ] {
      launch(["-link:#at=\(center),14&city=\(city)"])
      let layers = app.otherElements["Layers"]
      XCTAssertTrue(layers.waitForExistence(timeout: Self.patience))
      var columns: [CGFloat] = []
      for lens in ["Naturalist", "Rain", "Historic", "Street life", "Pollen"] {
        let chip = app.buttons[lens].firstMatch
        guard chip.waitForExistence(timeout: 10) else { continue }
        // By its place: XCTest finds no hit point in a chip that moved for the picked one's name.
        chip.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5)).tap()
        let picked = XCTNSPredicateExpectation(
          predicate: NSPredicate { _, _ in chip.isSelected }, object: nil)
        XCTAssertEqual(
          XCTWaiter().wait(for: [picked], timeout: 10), .completed, "\(city) \(lens)")
        let rows = layers.switches.allElementsBoundByIndex.map { $0.frame }
        XCTAssertFalse(rows.isEmpty, "\(city) \(lens)")
        if columns.isEmpty {
          columns = [rows[0].minX, rows[0].maxX + 12]
        }
        for (index, row) in rows.enumerated() {
          XCTAssertEqual(
            row.minX, columns[index % 2], accuracy: 0.5, "\(city) \(lens) row \(index)")
          XCTAssertEqual(row.width, rows[0].width, accuracy: 0.5, "\(city) \(lens) row \(index)")
          XCTAssertEqual(
            row.minY, rows[index - index % 2].minY, accuracy: 0.5, "\(city) \(lens) row \(index)")
        }
      }
      app.terminate()
    }
  }

  /// A link's chosen card opens straight to its directions; closing ends the trip.
  func testALinksChosenCardAndClose() {
    launch(["-link:\(Self.trip)&alt=1&sun=neutral&hills=any&ferries=1"])
    XCTAssertTrue(app.buttons["Back to the other routes"].waitForExistence(timeout: Self.patience))
    app.buttons["Close directions"].firstMatch.tap()
    XCTAssertTrue(field("idle").waitForExistence(timeout: 10))
    XCTAssertFalse(app.buttons["card-1"].exists)
  }

  /// Dragging the start dot moves the start, renames it, and plans again.
  func testDragTheStartMarker() {
    // The camera sits south of the start, so the start dot shows above the sheet.
    let tileZoom = 16.0
    let south = 0.0015
    launch([
      "-link:\(Self.trip)&at=\(Self.start.lat - south),\(Self.start.lng),\(tileZoom)"
    ])
    XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
    let start = field("start")
    waitFor(start) { $0 != "Dropped pin" && !$0.isEmpty }
    let before = value(start)
    // Mercator points per degree of latitude at this zoom (512 point tiles, MapLibre zoom - 1).
    let worldPoints = 512 * pow(2, tileZoom - 1)
    func mercatorY(_ lat: Double) -> Double {
      let sinLat = sin(lat * .pi / 180)
      return 0.5 - log((1 + sinLat) / (1 - sinLat)) / (4 * .pi)
    }
    let above = (mercatorY(Self.start.lat - south) - mercatorY(Self.start.lat)) * worldPoints
    let frame = app.frame
    let dot = app.coordinate(withNormalizedOffset: .zero).withOffset(
      CGVector(dx: frame.width / 2, dy: frame.height / 2 - above))
    waitHittable(start)
    // Under load the camera can still be settling onto the link's center when the cards land, so
    // a press can miss the dot; it is pressed again, from where the dot should be, until it moves.
    let moved = NSPredicate { _, _ in
      let now = self.value(start)
      return now != before && now != "Dropped pin" && !now.isEmpty
    }
    for _ in 0..<3 where !moved.evaluate(with: nil) {
      dot.press(forDuration: 0.4, thenDragTo: dot.withOffset(CGVector(dx: 120, dy: -40)))
      _ = XCTWaiter().wait(
        for: [XCTNSPredicateExpectation(predicate: moved, object: nil)], timeout: 20)
    }
    waitFor(start, timeout: 60) { $0 != before && $0 != "Dropped pin" && !$0.isEmpty }
    XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
  }

  /// A shared link typed into a field is opened, not searched.
  func testALinkTypedIntoTheSearchOpensIt() {
    launch(["-link:#at=38.6270,-90.1994,15&city=stl"])
    let search = field("idle")
    XCTAssertTrue(search.waitForExistence(timeout: 30))
    waitHittable(search)
    search.tap()
    search.typeText("https://scenic.hafa.cc/\(Self.trip)\n")
    XCTAssertTrue(app.buttons["Close directions"].waitForExistence(timeout: 10))
    XCTAssertTrue(app.buttons["card-1"].waitForExistence(timeout: Self.patience))
  }
}

/// A screenshot's pixels, read in the screen's points.
private struct Pixels {
  private let bytes: [UInt8]
  private let width: Int
  private let height: Int
  private let scale: CGFloat

  /// The pixels of `screenshot`, whose screen is `points` wide.
  init(_ screenshot: XCUIScreenshot, points: CGFloat) {
    let image = screenshot.image.cgImage!
    (width, height) = (image.width, image.height)
    scale = CGFloat(width) / points
    var bytes = [UInt8](repeating: 0, count: width * height * 4)
    let context = CGContext(
      data: &bytes, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
      space: CGColorSpace(name: CGColorSpace.sRGB)!,
      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
    self.bytes = bytes
  }

  /// The leftmost place in `frame`, a few points either side of its middle, whose color passes.
  func firstX(in frame: CGRect, where passes: (Int, Int, Int) -> Bool) -> CGFloat? {
    let rows = Int((frame.midY - 5) * scale)...Int((frame.midY + 5) * scale)
    let columns = Int(frame.minX * scale)..<Int(frame.maxX * scale)
    let found = columns.first { column in
      rows.contains { row in
        let at = (row * width + column) * 4
        return passes(Int(bytes[at]), Int(bytes[at + 1]), Int(bytes[at + 2]))
      }
    }
    return found.map { CGFloat($0) / scale }
  }
}
