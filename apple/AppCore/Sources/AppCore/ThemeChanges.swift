import Foundation

/// One paint property a theme flip sets on a layer, as the web's `paintChanges` lists it.
public struct PaintChange: @unchecked Sendable {
  /// The layer's id.
  public let layer: String
  /// The style property, such as `line-color`.
  public let property: String
  /// The new value as a style JSON object (a string, number, array or dictionary), or `nil` to
  /// reset the property to its default.
  public let value: Any?
}

/// A source drawn from a tile template, as a style describes it.
public struct TiledSource: Hashable, Sendable {
  /// The tile URL template.
  public let template: String
  /// A raster source rather than a vector one.
  public let raster: Bool
  /// The least zoom with tiles.
  public let minZoom: Double
  /// The greatest zoom with tiles.
  public let maxZoom: Double
  /// The tile size in points.
  public let tileSize: Double
}

/// What turns one theme's loaded style into the other's without loading it again: the paint values
/// that differ, and each local source's tile template.
public struct ThemeChanges: @unchecked Sendable {
  /// The paint properties to set, layer by layer in the target style's order.
  public let paint: [PaintChange]
  /// The target style's sources drawn from tile templates, by id.
  public let sources: [String: TiledSource]

  /// The changes from the style `from` to the style `to`, both style JSON.
  public init(from: Data, to: Data) throws {
    let before = try Self.object(from)
    let after = try Self.object(to)
    let oldLayers = Dictionary(
      (before["layers"] as? [[String: Any]] ?? []).compactMap { layer in
        (layer["id"] as? String).map { ($0, layer) }
      }, uniquingKeysWith: { first, _ in first })
    var paint: [PaintChange] = []
    for layer in after["layers"] as? [[String: Any]] ?? [] {
      guard let id = layer["id"] as? String else { continue }
      let old = oldLayers[id]?["paint"] as? [String: Any] ?? [:]
      let new = layer["paint"] as? [String: Any] ?? [:]
      for property in Set(old.keys).union(new.keys).sorted()
      where !Self.same(old[property], new[property]) {
        paint.append(PaintChange(layer: id, property: property, value: new[property]))
      }
    }
    self.paint = paint
    var sources: [String: TiledSource] = [:]
    for (id, source) in after["sources"] as? [String: [String: Any]] ?? [:] {
      if let template = (source["tiles"] as? [String])?.first {
        sources[id] = TiledSource(
          template: template, raster: source["type"] as? String == "raster",
          minZoom: source["minzoom"] as? Double ?? 0, maxZoom: source["maxzoom"] as? Double ?? 22,
          tileSize: source["tileSize"] as? Double ?? 512)
      }
    }
    self.sources = sources
  }

  private static func object(_ data: Data) throws -> [String: Any] {
    guard let object = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
      throw CocoaError(.propertyListReadCorrupt)
    }
    return object
  }

  private static func same(_ left: Any?, _ right: Any?) -> Bool {
    switch (left, right) {
    case (nil, nil): true
    case (let left?, let right?): (left as AnyObject).isEqual(right)
    default: false
    }
  }
}

/// The platform's key for a style property: `line-color` is `lineColor`.
public func camelCaseProperty(_ property: String) -> String {
  let words = property.split(separator: "-")
  return words.enumerated().map { index, word in
    index == 0 ? String(word) : word.prefix(1).uppercased() + word.dropFirst()
  }.joined()
}
