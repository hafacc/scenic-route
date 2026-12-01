import Foundation

/// One lens of the main map, as `shared/fixtures/lenses.json` describes it.
public struct Lens: Decodable, Identifiable, Hashable, Sendable {
  /// The id the web's links and settings use, such as `naturalist`.
  public let id: String
  /// The name its chip shows.
  public let name: String
  /// The chip's fill, as a CSS hex.
  public let color: String
  /// The layers it shows, in its order.
  public let overlays: [String]
  /// The routing factors a region must answer for the lens to show.
  public let needs: [String]
  /// Whether it shows only while something it routes around is in flower.
  public let seasonal: Bool

  /// The lens with only the layers a region offers.
  func narrowed(to region: Region) -> Lens {
    Lens(
      id: id, name: name, color: color, overlays: overlays.filter(region.offers), needs: needs,
      seasonal: seasonal)
  }
}

/// The lenses and the extra layers every lens offers, with the web's rules for which a region shows.
public struct Lenses: Sendable {
  private struct LensFile: Decodable {
    let `default`: String
    let extras: [String]
    let lenses: [Lens]
  }

  private struct FactorFile: Decodable {
    struct Factor: Decodable {
      let key: String
      let overlay: String?
      let icon: String
    }
    struct Sheds: Decodable {
      let icon: String
    }
    let factors: [Factor]
    let sheds: Sheds
  }

  /// Every lens, in bar order.
  public let all: [Lens]
  /// The lens shown before any is picked.
  public let defaultID: String
  /// The layers listed after a lens's own, off until asked for, in their order.
  public let extras: [String]
  /// The layer that answers each routing factor; a factor with none is answered everywhere.
  private let factorLayers: [String: String?]
  private let glyphs: [String: String]

  /// Reads `lenses.json` and `factors.json`.
  public init(lenses: URL, factors: URL) throws {
    let lensFile = try JSONDecoder().decode(LensFile.self, from: Data(contentsOf: lenses))
    let factorFile = try JSONDecoder().decode(FactorFile.self, from: Data(contentsOf: factors))
    all = lensFile.lenses
    defaultID = lensFile.default
    extras = lensFile.extras
    factorLayers = Dictionary(uniqueKeysWithValues: factorFile.factors.map { ($0.key, $0.overlay) })
    var glyphs = Dictionary(uniqueKeysWithValues: factorFile.factors.map { ($0.key, $0.icon) })
    glyphs["sheds"] = factorFile.sheds.icon
    glyphs["unwalked"] = "MdExplore"
    self.glyphs = glyphs
  }

  /// The web's glyph for a card chip's key (a factor, "sheds" or "unwalked"), named as the
  /// app's image asset is.
  public func chipGlyph(_ key: String) -> String? { glyphs[key] }

  /// Whether a region answers a routing factor, as the web's `cityFactors`: `familiar` is this
  /// device's walks, which only `walksHere` (the switch on and some street here remembered) says.
  public func answers(_ factor: String, in region: Region, walksHere: Bool = false) -> Bool {
    if factor == "familiar" {
      return walksHere
    } else if let layer = factorLayers[factor] ?? nil {
      return region.offers(layer)
    } else {
      return true
    }
  }

  /// The lenses a region shows, each with only the layers it offers, as the web's
  /// `lensesForCity`: those whose every need the region answers, a seasonal one only in season.
  public func offered(in region: Region, inSeason: Bool) -> [Lens] {
    all.filter { lens in
      lens.needs.allSatisfy { answers($0, in: region) } && (!lens.seasonal || inSeason)
    }
    .map { $0.narrowed(to: region) }
  }

  /// The lens to show for a stored choice: that lens if the region shows it, else its first.
  ///
  /// The choice itself is kept, so a region or day that offers it again restores it.
  public func lens(_ id: String, in region: Region, inSeason: Bool) -> Lens {
    let offered = offered(in: region, inSeason: inSeason)
    return offered.first { $0.id == id } ?? offered.first
      ?? all.first { $0.id == defaultID }!.narrowed(to: region)
  }

  /// The extras a region offers, in order, as the web's `lensExtrasForCity`: History only where
  /// `walksHere`, since the walks are this device's, not the region's.
  public func extras(in region: Region, walksHere: Bool = false) -> [String] {
    extras.filter { region.offers($0) || ($0 == "walks" && walksHere) }
  }
}

/// The reader's layer choices in lens mode, kept as the web keeps them in its settings.
public struct LensChoice: Codable, Equatable, Sendable {
  /// The lens last picked, which a region may not show.
  public var lens: String
  /// Each lens's own layers switched off.
  public var hidden: [String: [String]]
  /// Extras switched on, for every lens at once.
  public var extras: [String]

  /// A choice with nothing hidden and no extras.
  public init(lens: String, hidden: [String: [String]] = [:], extras: [String] = []) {
    self.lens = lens
    self.hidden = hidden
    self.extras = extras
  }

  /// The layers to draw, as the web's `shownLensOverlays`: the lens's own less those hidden in it,
  /// then the region's extras that are on, History among them only where `walksHere`.
  public func shown(_ lens: Lens, region: Region, lenses: Lenses, walksHere: Bool = false)
    -> [String]
  {
    let hiddenHere = hidden[lens.id] ?? []
    return lens.overlays.filter { !hiddenHere.contains($0) }
      + lenses.extras(in: region, walksHere: walksHere).filter(extras.contains)
  }

  /// Whether a layer of a lens, or an extra, is drawn.
  public func isOn(_ layer: String, in lens: Lens) -> Bool {
    if lens.overlays.contains(layer) {
      return !(hidden[lens.id] ?? []).contains(layer)
    } else {
      return extras.contains(layer)
    }
  }

  /// Switches one of a lens's own layers; kept for that lens only.
  public mutating func toggleLayer(_ layer: String, in lens: Lens) {
    hidden[lens.id] = toggled(hidden[lens.id] ?? [], layer)
  }

  /// Switches an extra; shared by every lens, so it stays on through a change of lens.
  public mutating func toggleExtra(_ layer: String) {
    extras = toggled(extras, layer)
  }

  private func toggled(_ layers: [String], _ layer: String) -> [String] {
    layers.contains(layer) ? layers.filter { $0 != layer } : layers + [layer]
  }
}

/// The routing switches beside the lens row, as the web's `Toggles`, kept as its settings keep them.
public struct LensToggles: Codable, Equatable, Sendable {
  /// Whether routes seek the sun, the shade, or neither.
  public enum Sun: String, Codable, CaseIterable, Sendable {
    case sun, shade, neutral
  }

  /// How hard routes avoid climbing.
  public enum Hills: String, Codable, CaseIterable, Sendable {
    case any, some, none
  }

  /// Whether routes prefer streets this device has walked, ones it hasn't, or neither.
  public enum Familiar: String, Codable, CaseIterable, Sendable {
    case familiar, new, neutral
  }

  /// The sun switch.
  public var sun: Sun
  /// The hills switch.
  public var hills: Hills
  /// Whether a route may cross by ferry.
  public var ferries: Bool
  /// The walked-streets switch.
  public var familiar: Familiar

  /// The web's `DEFAULT_TOGGLES`: everything ignored, ferries allowed.
  public init(
    sun: Sun = .neutral, hills: Hills = .any, ferries: Bool = true, familiar: Familiar = .neutral
  ) {
    self.sun = sun
    self.hills = hills
    self.ferries = ferries
    self.familiar = familiar
  }

  /// Moves the sun switch to its next state.
  public mutating func cycleSun() { sun = Self.next(after: sun) }

  /// Moves the hills switch to its next state.
  public mutating func cycleHills() { hills = Self.next(after: hills) }

  /// Moves the walked-streets switch to its next state.
  public mutating func cycleFamiliar() { familiar = Self.next(after: familiar) }

  private static func next<Value: CaseIterable & Equatable>(after current: Value) -> Value {
    let values = Array(Value.allCases)
    return values[(values.firstIndex(of: current)! + 1) % values.count]
  }
}
