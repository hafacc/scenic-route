import SwiftUI

/// The app's corner radii; every other shape is a capsule, a circle or the system's own.
enum Radius {
  /// A legend's color swatch.
  static let swatch: CGFloat = 3
  /// A highlighted row inside the sheet.
  static let row: CGFloat = 8
  /// A card or box: legends, banners, the warning box.
  static let card: CGFloat = 12
}
