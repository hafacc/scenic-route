import AppCore
import SwiftUI

/// Which trees the genus and pollen layers draw, as the web's tree filters: genera switched on,
/// for this visit only, and pollen sources switched off and the genus key's fold, kept on the
/// device.
@MainActor
@Observable
final class TreeFilters {
  private static let pollenKey = "pollenOff"
  private static let collapsedKey = "genusCollapsed"
  /// Every genus id: the core's twelve, the last for other and unmapped trees.
  static let allGenera = Set(0..<12)

  /// The genera the genus wash and tree dots show; every one to start.
  private(set) var genera = allGenera
  /// Whether the genus key is folded, which draws every tree in the canopy's mint.
  private(set) var genusCollapsed: Bool
  /// The pollen sources switched off, by key.
  private(set) var pollenOff: Set<String>
  /// Bumped when ``genera`` or ``genusCollapsed`` changes, refetching the genus tiles.
  private(set) var genusVersion = 0
  /// Bumped when ``pollenOff`` changes, refetching the pollen tiles.
  private(set) var pollenVersion = 0

  private let overlays: Overlays

  /// Filters as this device left them, with a debug launch's genera and pollen laid over them.
  init(overlays: Overlays, launch: LaunchOptions) {
    self.overlays = overlays
    pollenOff = Set(UserDefaults.standard.stringArray(forKey: Self.pollenKey) ?? [])
    genusCollapsed = UserDefaults.standard.bool(forKey: Self.collapsedKey)
    overlays.setPollenOff(keys: Array(pollenOff))
    overlays.setGenusPlain(plain: genusCollapsed)
    if let genera = launch.genera { setGenera(Set(genera)) }
    if let off = launch.pollenOffAtLaunch { setPollenOff(Set(off)) }
  }

  /// Switches one genus.
  func toggleGenus(_ id: Int) {
    setGenera(genera.symmetricDifference([id]))
  }

  /// Folds or unfolds the genus key; the genera switched off stay so for when it unfolds.
  func toggleGenusCollapsed() {
    genusCollapsed.toggle()
    UserDefaults.standard.set(genusCollapsed, forKey: Self.collapsedKey)
    overlays.setGenusPlain(plain: genusCollapsed)
    genusVersion += 1
  }

  /// Every genus on, or none.
  func setAllGenera(_ on: Bool) {
    setGenera(on ? Self.allGenera : [])
  }

  /// Switches one pollen source.
  func togglePollen(_ key: String) {
    setPollenOff(pollenOff.symmetricDifference([key]))
  }

  /// Every listed pollen source on, or every one off.
  func setAllPollen(_ on: Bool, keys: [String]) {
    setPollenOff(on ? pollenOff.subtracting(keys) : pollenOff.union(keys))
  }

  private func setGenera(_ next: Set<Int>) {
    genera = next
    overlays.setGenusEnabled(mask: UInt16(next.reduce(0) { $0 | 1 << $1 }))
    genusVersion += 1
  }

  /// Switches off exactly these pollen sources, as a link's `pollen-off` does.
  func setPollenOff(_ next: Set<String>) {
    pollenOff = next
    UserDefaults.standard.set(Array(next).sorted(), forKey: Self.pollenKey)
    overlays.setPollenOff(keys: Array(next))
    pollenVersion += 1
  }
}

/// The legend's word for a stage of flowering.
private func phaseWord(_ phase: PollenPhase?) -> String? {
  switch phase {
  case .early: "early"
  case .peak: "peak"
  case .ending: "ending"
  case nil: nil
  }
}

/// The numbers both legends share, so their edges and columns line up.
enum LegendMetrics {
  /// The widest a legend card gets.
  static let width: CGFloat = 304
  /// A card's side padding.
  static let padding: CGFloat = 12
  /// How far a row, and a title, sits inside that padding.
  static let inset: CGFloat = 4
  /// A row's height.
  static let rowHeight: CGFloat = 24
  /// The gap between the two columns.
  static let columnGap: CGFloat = 12
  /// The gap between a swatch or arrow and the words after it.
  static let glyphGap: CGFloat = 8
  /// The tallest a long list gets before it scrolls.
  static let scrollHeight: CGFloat = 220

  /// The columns every legend lists its squares and names in: two equal ones, or one at large text.
  static func columns(at textSize: DynamicTypeSize) -> [GridItem] {
    let count = textSize.wantsOneColumn ? 1 : 2
    return Array(
      repeating: GridItem(.flexible(), spacing: columnGap, alignment: .leading), count: count)
  }
}

extension DynamicTypeSize {
  /// Whether text is large enough that a legend's names need a whole line each.
  fileprivate var wantsOneColumn: Bool { self >= .xLarge }
}

/// The genus wash's legend, as the web's: a swatch and name per genus, each a switch, and a
/// button that clears them all or brings them all back; its title folds it to one mint row.
struct GenusLegend: View {
  let rows: [GenusRow]
  let filters: TreeFilters

  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @Environment(\.dynamicTypeSize) private var textSize

  var body: some View {
    if filters.genusCollapsed {
      FoldedGenusLegend(unfold: fold).transition(.opacity)
    } else {
      let anyOn = !filters.genera.isEmpty
      LegendPanel(
        title: "Genus canopy", label: "Genus colors", fold: fold, action: anyOn ? "Clear" : "All"
      ) {
        filters.setAllGenera(!anyOn)
      } content: {
        if textSize.wantsOneColumn {
          ScrollView { grid }
            .frame(maxHeight: LegendMetrics.scrollHeight)
            .scrollBounceBehavior(.basedOnSize)
        } else {
          grid
        }
      }
      .transition(.opacity)
    }
  }

  private var grid: some View {
    LazyVGrid(columns: LegendMetrics.columns(at: textSize), spacing: 0) {
      ForEach(rows, id: \.id) { row in
        let on = filters.genera.contains(Int(row.id))
        LegendRow(color: row.color, name: row.common, on: on, muted: false, phase: nil, lines: 2) {
          filters.toggleGenus(Int(row.id))
        }
      }
    }
  }

  private func fold() {
    withAnimation(reduceMotion ? nil : .snappy(duration: 0.25)) { filters.toggleGenusCollapsed() }
  }
}

/// The folded genus legend: one row, all of it a button that brings the genera back.
private struct FoldedGenusLegend: View {
  let unfold: () -> Void

  var body: some View {
    Button(action: unfold) {
      HStack(spacing: LegendMetrics.glyphGap) {
        Swatch(
          fill: themed(light: plainTreeColor(dark: false), dark: plainTreeColor(dark: true)))
        Text("TREES").fontWeight(.semibold)
        FoldChevron(systemImage: "chevron.right")
        Spacer(minLength: 12)
        Text("BY GENUS").fontWeight(.medium)
      }
      .font(.caption2)
      .foregroundStyle(.secondary)
      .lineLimit(1)
      .padding(.horizontal, LegendMetrics.inset)
      .padding(.horizontal, LegendMetrics.padding)
      .frame(height: 44)
      .frame(maxWidth: .infinity)
      .contentShape(.rect)
      .glassEffect(.regular, in: .rect(cornerRadius: Radius.card))
    }
    .buttonStyle(.plain)
    .accessibilityLabel("Genus colors")
    .accessibilityValue("Collapsed")
    .accessibilityHint("Shows trees by genus")
    .accessibilityShowsLargeContentViewer { Text("Trees by genus") }
  }
}

/// The arrow that says which way a legend's title folds it, as wide as a swatch.
private struct FoldChevron: View {
  let systemImage: String

  var body: some View {
    Image(systemName: systemImage)
      .fontWeight(.semibold)
      .foregroundStyle(.secondary)
      .frame(width: 12, height: 14)
  }
}

/// A legend's color, with a hairline so the pale ones keep an edge on light glass.
private struct Swatch: View {
  let fill: Color
  var strength = 1.0

  var body: some View {
    RoundedRectangle(cornerRadius: Radius.swatch)
      .fill(fill)
      .opacity(strength)
      .overlay {
        RoundedRectangle(cornerRadius: Radius.swatch).strokeBorder(.primary.opacity(0.1))
      }
      .frame(width: 12, height: 12)
  }
}

/// The pollen layer's legend, as the web's: a row per source in flowering order with its stage,
/// each a switch, the wind the wash leans on, and a button that clears or restores them all.
struct PollenLegend: View {
  let rows: [PollenRow]
  let wind: String
  let filters: TreeFilters

  var body: some View {
    let flowering = rows.contains { $0.phase != nil }
    let keys = rows.map(\.key)
    let anyOn = keys.contains { !filters.pollenOff.contains($0) }
    LegendPanel(
      title: "Tree pollen", label: "Tree pollen",
      action: flowering ? (anyOn ? "Clear" : "All") : nil
    ) {
      filters.setAllPollen(!anyOn, keys: keys)
    } content: {
      if flowering {
        VStack(alignment: .leading, spacing: 0) {
          // A dozen rows would take half the screen, so they scroll, as on the web.
          ScrollView {
            VStack(spacing: 0) {
              ForEach(rows, id: \.key) { row in
                LegendRow(
                  color: row.color, name: row.common, on: !filters.pollenOff.contains(row.key),
                  muted: row.phase == nil && row.key != "unnamed", phase: phaseWord(row.phase)
                ) {
                  filters.togglePollen(row.key)
                }
              }
            }
          }
          .frame(maxHeight: LegendMetrics.scrollHeight)
          .scrollBounceBehavior(.basedOnSize)
          Text(wind)
            .font(.caption2)
            .foregroundStyle(.secondary)
            .padding(.top, 4)
            .padding(.horizontal, LegendMetrics.inset)
        }
      } else {
        Text("No tree pollen on this date.")
          .font(.caption)
          .foregroundStyle(.secondary)
          .padding(.horizontal, LegendMetrics.inset)
      }
    }
  }
}

/// One layer of the lens's key: its swatch, name, the strength it draws at, and whether it shows.
struct LayerKeyRow: Identifiable {
  /// The overlay id.
  let id: String
  /// The swatch, as CSS.
  let color: String
  /// The name in this region.
  let name: String
  /// The strength the layer draws at today.
  let strength: Double
  /// Whether it shows.
  let on: Bool
}

/// The lens's layer key over the map, as the web's layer-list.svelte: the lens's own layers, then
/// the extras, each a switch, on the columns of the tree legend under it; it is the only place a
/// layer is hidden or shown.
struct LayerKey: View {
  let own: [LayerKeyRow]
  let extras: [LayerKeyRow]
  let toggleOwn: (String) -> Void
  let toggleExtra: (String) -> Void

  @Environment(\.dynamicTypeSize) private var textSize

  var body: some View {
    if !own.isEmpty || !extras.isEmpty {
      LazyVGrid(columns: LegendMetrics.columns(at: textSize), spacing: 0) {
        ForEach(own) { line($0, toggle: toggleOwn) }
        ForEach(extras) { line($0, toggle: toggleExtra) }
      }
      .padding(LegendMetrics.padding)
      .glassEffect(.regular, in: .rect(cornerRadius: Radius.card))
      .accessibilityElement(children: .contain)
      .accessibilityLabel("Layers")
    }
  }

  private func line(_ row: LayerKeyRow, toggle: @escaping (String) -> Void) -> some View {
    LegendRow(
      color: row.color, name: row.name, on: row.on, muted: false, phase: nil,
      strength: row.strength, lines: 2
    ) { toggle(row.id) }
  }
}

/// A glass legend panel: a small uppercase title, which can fold it, an optional text button beside
/// it, and rows.
private struct LegendPanel<Content: View>: View {
  let title: String
  /// What VoiceOver calls the panel, and its title where that folds it.
  let label: String
  /// Folds the panel away; a panel without one has a plain title.
  var fold: (() -> Void)?
  let action: String?
  let perform: () -> Void
  @ViewBuilder let content: Content

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      HStack(spacing: LegendMetrics.glyphGap) {
        if fold != nil { FoldChevron(systemImage: "chevron.down") }
        Text(title.uppercased())
          .fontWeight(.semibold)
          .minimumScaleFactor(0.8)
          .accessibilityHidden(fold != nil)
        Spacer(minLength: 12)
        if let action {
          Text(action.uppercased())
            .fontWeight(.medium)
            .accessibilityHidden(true)
        }
      }
      .font(.caption2)
      .foregroundStyle(.secondary)
      .lineLimit(1)
      .padding(.horizontal, LegendMetrics.inset)
      .frame(height: 24)
      content
    }
    .padding(.horizontal, LegendMetrics.padding)
    .padding(.top, 6)
    .padding(.bottom, 10)
    .glassEffect(.regular, in: .rect(cornerRadius: Radius.card))
    // Over the glass, which takes no taps past its edge: 44 points tall, down to the rows.
    .overlay(alignment: .top) { titleButtons.offset(y: -10) }
    .accessibilityElement(children: .contain)
    .accessibilityLabel(label)
  }

  private var titleButtons: some View {
    HStack(spacing: 0) {
      if let fold {
        Button(action: fold) { Color.clear.contentShape(.rect) }
          .accessibilityLabel(label)
          .accessibilityValue("Expanded")
          .accessibilityHint("Shows all trees in one color")
          .accessibilityShowsLargeContentViewer { Text(title) }
      } else {
        Spacer(minLength: 0)
      }
      if let action {
        Button(action: perform) { Color.clear.contentShape(.rect) }
          .frame(width: 76)
          .accessibilityLabel(action)
          .accessibilityShowsLargeContentViewer { Text(action) }
      }
    }
    .buttonStyle(.plain)
    .frame(height: 44)
  }
}

/// One legend row: a swatch and name that switch a tree on or off, with its stage where it has one.
private struct LegendRow: View {
  let color: String
  let name: String
  let on: Bool
  /// Not in flower, so the name is greyed.
  let muted: Bool
  let phase: String?
  /// The strength the map draws the layer at, which its swatch fades to.
  var strength = 1.0
  /// The most lines the name takes.
  var lines = 1
  let toggle: () -> Void

  var body: some View {
    Button(action: toggle) {
      HStack(spacing: LegendMetrics.glyphGap) {
        Swatch(fill: Color(uiColor(color)), strength: strength)
        Text(name)
          .lineLimit(lines)
          .foregroundStyle(muted ? .tertiary : .primary)
        if let phase {
          Spacer(minLength: 4)
          Text(phase.uppercased())
            .font(.caption2)
            .foregroundStyle(.secondary)
        }
      }
      .font(.caption)
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(.horizontal, LegendMetrics.inset)
      .frame(minHeight: LegendMetrics.rowHeight)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .opacity(on ? 1 : 0.4)
    .accessibilityAddTraits(.isToggle)
    .accessibilityValue(on ? "On" : "Off")
    .accessibilityShowsLargeContentViewer { Text(name) }
  }
}
