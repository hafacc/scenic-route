import Foundation

/// A layer's row in the lens's key, as `shared/fixtures/overlays.json` describes it.
public struct KeyEntry: Decodable, Hashable, Sendable {
  /// A color per theme, as CSS (`#rrggbb` or `rgb(r g b)`).
  public struct Themed: Decodable, Hashable, Sendable {
    /// The light theme's color.
    public let light: String
    /// The dark theme's color.
    public let dark: String

    /// The color for a theme.
    public func color(dark isDark: Bool) -> String { isDark ? dark : light }
  }

  /// The id `cities.json`, `lenses.json` and the core use, such as `treecover`.
  public let id: String
  /// The color the layer paints, or `nil` for a layer with no single color.
  public let swatch: Themed?
  private let label: Label

  private enum Label: Decodable, Hashable, Sendable {
    case plain(String)
    case byRegion([String: String])

    init(from decoder: Decoder) throws {
      let container = try decoder.singleValueContainer()
      if let text = try? container.decode(String.self) {
        self = .plain(text)
      } else {
        self = .byRegion(try container.decode([String: String].self))
      }
    }
  }

  private enum CodingKeys: String, CodingKey {
    case id, swatch, label
  }

  /// The key's name for the layer in a region; the subway's varies by region.
  public func label(in region: String) -> String {
    switch label {
    case .plain(let text): text
    case .byRegion(let names): names[region] ?? names.values.sorted().first ?? id
    }
  }
}

/// The name and swatch of every layer a lens or its extras show.
public struct LayerKeys: Sendable {
  private struct File: Decodable {
    let overlays: [KeyEntry]
  }

  private let entries: [String: KeyEntry]

  /// Reads `overlays.json`.
  public static func load(from url: URL) throws -> LayerKeys {
    let file = try JSONDecoder().decode(File.self, from: Data(contentsOf: url))
    return LayerKeys(entries: Dictionary(uniqueKeysWithValues: file.overlays.map { ($0.id, $0) }))
  }

  /// The key entry for a layer, or `nil` for one no lens shows.
  public func entry(_ id: String) -> KeyEntry? { entries[id] }
}

/// Reads a CSS color, `#rrggbb`, `rgb(r g b)` or `rgba(r, g, b, a)` (commas or spaces), as red,
/// green, blue and alpha in 0...1.
public func cssColor(_ text: String) -> (red: Double, green: Double, blue: Double, alpha: Double)? {
  let trimmed = text.trimmingCharacters(in: .whitespaces)
  if trimmed.hasPrefix("#"), trimmed.count == 7, let value = UInt32(trimmed.dropFirst(), radix: 16)
  {
    return (
      Double((value >> 16) & 0xFF) / 255, Double((value >> 8) & 0xFF) / 255,
      Double(value & 0xFF) / 255, 1
    )
  } else if let open = trimmed.firstIndex(of: "("), trimmed.hasPrefix("rgb"), trimmed.hasSuffix(")")
  {
    let channels = trimmed[trimmed.index(after: open)...].dropLast()
      .split(whereSeparator: { $0 == " " || $0 == "," })
      .compactMap { Double($0) }
    guard channels.count >= 3 else { return nil }
    return (
      channels[0] / 255, channels[1] / 255, channels[2] / 255,
      channels.count > 3 ? channels[3] : 1
    )
  } else {
    return nil
  }
}
