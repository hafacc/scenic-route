import AppCore
import Foundation
import SwiftUI

/// The state a debug build can be opened in from launch arguments, so screenshots repeat.
///
/// `-region:<id>` picks a region, `-at:<lat>,<lng>,<zoom>` places the camera (tile zoom, as the
/// web's `at=`), `-theme:<light|dark>` overrides the system's, `-lens:<id>` picks a lens,
/// `-hidden:<id>,<id>` switches those of its layers off, `-extras:<id>,<id>` switches those extras
/// on, `-genera:<id>,<id>` shows only those genera, `-pollenOff:<key>,<key>` switches those pollen
/// sources off, `-time:<when>` fixes the time the overlays draw at (an ISO
/// local time in the region, such as `2026-06-15T14:00`, or milliseconds since the epoch),
/// `-wind:<from degrees>,<m/s>` fixes the pollen's wind, `-noLocation` never asks for or shows
/// the location, `-bench` times every overlay source's tiles and prints the result, `-offline`
/// makes the store's every request fail, `-pointerFile:<path>` reads the unit map from that file,
/// `-download:<region>` downloads that region at launch, `-screen:settings` opens Settings
/// (`-screen:downloads` scrolled to the downloaded regions; `-screen:about` opens About), `-fix:<lat>,<lng>` stands in a fixed location for the device's, `-query:<text>` opens the search with that text typed,
/// `-link:<url>` opens a shared link (or a bare `#…` hash) as tapping it would, and
/// `-detent:peek` minimizes the sheet once a card is chosen, `-dumpCards` prints each landed
/// plan's cards and its highlighted card's directions as JSON, and `-walking` stands in for Core
/// Motion (which the simulator lacks): granted, and always sensing a walk, and `-walked` queues a
/// fix, so there is a walk to forget. Release builds ignore them all.
struct LaunchOptions {
  /// A camera position: degrees and tile zoom.
  struct Camera {
    let lat: Double
    let lng: Double
    let tileZoom: Double
  }

  /// A fixed wind: where it blows from and how fast.
  struct Wind {
    let fromDeg: Double
    let speed: Double
  }

  var region: String?
  var camera: Camera?
  var colorScheme: ColorScheme?
  var lens: String?
  var hidden: [String]?
  var extras: [String]?
  var genera: [Int]?
  var pollenOff: [String]?
  var time: String?
  var wind: Wind?
  var location = true
  var bench = false
  var offline = false
  var pointerFile: String?
  var download: String?
  var screen: String?
  var fix: LatLng?
  var query: String?
  var link: LinkState?
  var detent: String?
  var dumpCards = false
  var walking = false
  var walked = false

  /// The options this process was launched with.
  static let current: LaunchOptions = {
    var options = LaunchOptions()
    #if DEBUG
      for argument in ProcessInfo.processInfo.arguments.dropFirst() {
        let (name, value) = split(argument)
        let numbers = (value ?? "").split(separator: ",").compactMap { Double($0) }
        switch name {
        case "-region": options.region = value
        case "-at":
          if numbers.count == 3 {
            options.camera = Camera(lat: numbers[0], lng: numbers[1], tileZoom: numbers[2])
          }
        case "-theme": options.colorScheme = value == "dark" ? .dark : .light
        case "-lens": options.lens = value
        case "-hidden": options.hidden = list(value)
        case "-extras": options.extras = list(value)
        case "-genera": options.genera = list(value).compactMap { Int($0) }
        case "-pollenOff": options.pollenOff = list(value)
        case "-time": options.time = value
        case "-wind":
          if numbers.count == 2 { options.wind = Wind(fromDeg: numbers[0], speed: numbers[1]) }
        case "-noLocation": options.location = false
        case "-bench": options.bench = true
        case "-offline": options.offline = true
        case "-pointerFile": options.pointerFile = value
        case "-download": options.download = value
        case "-screen": options.screen = value
        case "-fix":
          if numbers.count == 2 { options.fix = LatLng(lat: numbers[0], lng: numbers[1]) }
        case "-query": options.query = value
        case "-link": options.link = value.flatMap(readLink)
        case "-detent": options.detent = value
        case "-dumpCards": options.dumpCards = true
        case "-walking": options.walking = true
        case "-walked": options.walked = true
        default: break
        }
      }
    #endif
    return options
  }()

  /// The fixed time in milliseconds since the epoch, reading a local time in `timeZone`.
  func epochMs(timeZone: String) -> Int64? {
    guard let time else { return nil }
    if let milliseconds = Int64(time) { return milliseconds }
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX")
    formatter.timeZone = TimeZone(identifier: timeZone)
    for format in ["yyyy-MM-dd'T'HH:mm:ss", "yyyy-MM-dd'T'HH:mm", "yyyy-MM-dd"] {
      formatter.dateFormat = format
      if let date = formatter.date(from: time) {
        return Int64(date.timeIntervalSince1970 * 1000)
      }
    }
    return nil
  }

  private static func list(_ value: String?) -> [String] {
    (value ?? "").split(separator: ",").map(String.init)
  }

  /// The pollen sources switched off: the link's, else the launch's.
  var pollenOffAtLaunch: [String]? { link?.pollenOff ?? pollenOff }

  /// The stored lens choice with the launch's lens, hidden layers and extras laid over it.
  func choice(over stored: LensChoice) -> LensChoice {
    var choice = stored
    if let lens = link?.lens ?? lens { choice.lens = lens }
    if let hidden { choice.hidden[choice.lens] = hidden }
    if let extras { choice.extras = extras }
    return choice
  }

  private static func split(_ argument: String) -> (String, String?) {
    guard let colon = argument.firstIndex(of: ":") else { return (argument, nil) }
    return (String(argument[..<colon]), String(argument[argument.index(after: colon)...]))
  }
}
