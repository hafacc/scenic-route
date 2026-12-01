import AppCore
import SwiftUI

/// The routing factors a region answers, which decide the switches the bar shows.
struct SwitchesOffered {
  /// The sun switch.
  let shade: Bool
  /// The hills switch.
  let hill: Bool
  /// The walked-streets switch.
  let familiar: Bool
  /// The ferry switch.
  let ferry: Bool

  /// The switches a router's graph answers, as the web's `graphFactors`, with the walked
  /// streets where `walksHere` says, as the web's shell fills them in.
  init(factors: [String], walksHere: Bool) {
    shade = factors.contains("shade")
    hill = factors.contains("hill")
    familiar = walksHere
    ferry = factors.contains("ferry")
  }

  /// The switches a region answers, as the web's `cityFactors`.
  init(lenses: Lenses, region: Region, walksHere: Bool) {
    shade = lenses.answers("shade", in: region)
    hill = lenses.answers("hill", in: region)
    familiar = lenses.answers("familiar", in: region, walksHere: walksHere)
    ferry = lenses.answers("ferry", in: region)
  }
}

/// The sheet's first row, as the web's lens-bar.svelte on a phone: the lens row, then beside a
/// divider the routing switches the region answers, which never scroll away, then ``trailing``,
/// beside which the picked lens drops its name when the lenses don't all fit. It grows with the
/// text size up to the largest short of the accessibility sizes, where the row still fits.
struct LensBar<Trailing: View>: View {
  let lenses: [Lens]
  let active: String
  let offered: SwitchesOffered
  @Binding var toggles: LensToggles
  let pick: (String) -> Void
  /// What follows the switches.
  @ViewBuilder var trailing: Trailing
  /// Whether ``trailing`` narrows the row.
  var crowded = false

  var body: some View {
    HStack(spacing: 0) {
      LensRow(lenses: lenses, active: active, crowded: crowded, pick: pick)
        .frame(maxWidth: .infinity, alignment: .leading)
      Rectangle()
        .fill(themed(light: "#e2e8f0", dark: "#475569"))
        .frame(width: 1, height: 24)
        .padding(.horizontal, 8)
      SwitchRow(offered: offered, toggles: $toggles)
      trailing.padding(.leading, 8)
    }
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .sensoryFeedback(.selection, trigger: active)
    .sensoryFeedback(.selection, trigger: toggles)
  }
}

extension LensBar where Trailing == EmptyView {
  /// A bar that ends with its switches.
  init(
    lenses: [Lens], active: String, offered: SwitchesOffered, toggles: Binding<LensToggles>,
    pick: @escaping (String) -> Void
  ) {
    self.init(
      lenses: lenses, active: active, offered: offered, toggles: toggles, pick: pick
    ) {}
  }

  /// This bar with `content` after its switches, `crowded` while there is some.
  func trailing<Content: View>(
    crowded: Bool, @ViewBuilder _ content: () -> Content
  ) -> LensBar<Content> {
    LensBar<Content>(
      lenses: lenses, active: active, offered: offered, toggles: $toggles, pick: pick,
      trailing: content, crowded: crowded)
  }
}

/// The lens chips, as lens-row.svelte: only the picked one is named and filled with its color. A
/// crowded row whose chips don't all fit leaves that name out too.
private struct LensRow: View {
  let lenses: [Lens]
  let active: String
  let crowded: Bool
  let pick: (String) -> Void
  @ScaledMetric(relativeTo: .body) private var side: CGFloat = 32

  var body: some View {
    Group {
      if crowded {
        ViewThatFits(in: .horizontal) {
          chips(named: true)
          scroller(named: false)
        }
      } else {
        scroller(named: true)
      }
    }
    // Outside the scroller, which takes no taps past its own height.
    .padding(.vertical, (side - max(side, 44)) / 2)
  }

  private func scroller(named: Bool) -> some View {
    LensScroller(active: active) { chips(named: named) }
  }

  private func chips(named: Bool) -> some View {
    HStack(spacing: 4) {
      ForEach(lenses) { lens in
        LensChip(lens: lens, picked: lens.id == active, named: named) { pick(lens.id) }
          .id(lens.id)
      }
    }
  }
}

/// A sideways scroller that keeps the picked chip in view and fades the edge that hides more.
private struct LensScroller<Content: View>: View {
  /// Which ends have chips past them.
  private struct Hidden: Equatable {
    var before = false
    var after = false
  }

  let active: String
  @ViewBuilder let content: Content
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var hidden = Hidden()

  var body: some View {
    ScrollViewReader { scroller in
      ScrollView(.horizontal, showsIndicators: false) { content }
        .scrollClipDisabled()
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .onScrollGeometryChange(for: Hidden.self) { geometry in
          Hidden(
            before: geometry.visibleRect.minX > 1,
            after: geometry.visibleRect.maxX < geometry.contentSize.width - 1)
        } action: { _, now in
          hidden = now
        }
        .mask { fades }
        .onChange(of: active) { _, id in
          withAnimation(reduceMotion ? nil : .default) { scroller.scrollTo(id, anchor: .center) }
        }
        // A trip's buttons narrow the row, which can push the picked chip out of view.
        .onGeometryChange(for: CGFloat.self) {
          $0.size.width
        } action: { _ in
          scroller.scrollTo(active, anchor: .center)
        }
    }
  }

  private var fades: some View {
    GeometryReader { row in
      let edge = min(16 / max(row.size.width, 1), 0.5)
      LinearGradient(
        stops: [
          .init(color: hidden.before ? .clear : .black, location: 0),
          .init(color: .black, location: edge),
          .init(color: .black, location: 1 - edge),
          .init(color: hidden.after ? .clear : .black, location: 1),
        ], startPoint: .leading, endPoint: .trailing)
    }
    // Past the row's own height, where the chips' taps and shadow reach.
    .padding(.vertical, -6)
  }
}

/// A lens's chip: its glyph, and its name while it is picked and `named`.
private struct LensChip: View {
  let lens: Lens
  let picked: Bool
  let named: Bool
  let pick: () -> Void
  @ScaledMetric(relativeTo: .body) private var glyph: CGFloat = 16
  @ScaledMetric(relativeTo: .body) private var side: CGFloat = 32
  @ScaledMetric(relativeTo: .body) private var inset: CGFloat = 10

  var body: some View {
    Button(action: pick) {
      HStack(spacing: 6) {
        Image(lensGlyph(lens.id))
          .resizable()
          .frame(width: glyph, height: glyph)
        if picked, named {
          Text(lens.name)
            .webFont(12, weight: .semibold)
            .lineLimit(1)
        }
      }
      .foregroundStyle(picked ? Color.white : themed(light: "#475569", dark: "#cbd5e1"))
      .padding(.horizontal, picked && named ? inset : 0)
      .frame(minWidth: side, minHeight: side)
      .background(
        Capsule().fill(
          picked
            ? Color(uiColor(lens.color))
            : themed(light: "#f1f5f9", dark: "rgba(51, 65, 85, 0.6)"))
      )
      .shadow(color: .black.opacity(picked ? 0.1 : 0), radius: 1, y: 1)
      .frame(minHeight: 44)
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .accessibilityLabel(lens.name)
    .accessibilityAddTraits(picked ? .isSelected : [])
    .accessibilityShowsLargeContentViewer {
      Image(lensGlyph(lens.id))
      Text(lens.name)
    }
  }
}

/// What a switch shows in one state: its glyph and tint, and for VoiceOver the thing it sets and
/// the state it is in.
private struct SwitchFace {
  let glyph: String
  let tint: Color
  let label: String
  let value: String
}

private let gray = themed(light: "#94a3b8", dark: "#64748b")
private let hillTint = themed(light: "#966c5c", dark: "#c29684")
private let walkTint = themed(light: "#4f46e5", dark: "#818cf8")

private func sunFace(_ sun: LensToggles.Sun) -> SwitchFace {
  let (glyph, tint, value) =
    switch sun {
    case .sun: ("wb_sunny", themed(light: "#f59e0b", dark: "#fbbf24"), "Walk in the sun")
    case .shade: ("wb_shade", themed(light: "#0284c7", dark: "#38bdf8"), "Walk in the shade")
    case .neutral: ("wb_twilight", gray, "Ignored")
    }
  return SwitchFace(glyph: glyph, tint: tint, label: "Sun and shade", value: value)
}

private func hillFace(_ hills: LensToggles.Hills) -> SwitchFace {
  let (glyph, tint, value) =
    switch hills {
    case .any: ("terrain", gray, "Ignored")
    case .some: ("outline_terrain", hillTint, "Fewer hills")
    case .none: ("mountain_off", hillTint, "Avoid hills")
    }
  return SwitchFace(glyph: glyph, tint: tint, label: "Hills", value: value)
}

private func familiarFace(_ familiar: LensToggles.Familiar) -> SwitchFace {
  let (glyph, tint, value) =
    switch familiar {
    case .familiar: ("MdHistory", walkTint, "Prefer streets in your history")
    case .new: ("explore", walkTint, "Prefer streets not in your history")
    case .neutral: ("MdHistory", gray, "Ignored")
    }
  return SwitchFace(glyph: glyph, tint: tint, label: "History", value: value)
}

private func ferryFace(_ allowed: Bool) -> SwitchFace {
  SwitchFace(
    glyph: "directions_boat", tint: allowed ? themed(light: "#2563eb", dark: "#60a5fa") : gray,
    label: "Ferries", value: allowed ? "On" : "Off")
}

/// The routing switches, as the web's toggle-row.svelte: each tap moves a switch to its next state.
///
/// A switch the region can't answer is left out rather than greyed, since grey reads as a state.
private struct SwitchRow: View {
  let offered: SwitchesOffered
  @Binding var toggles: LensToggles
  @ScaledMetric(relativeTo: .body) private var glyph: CGFloat = 18
  @ScaledMetric(relativeTo: .body) private var side: CGFloat = 32

  var body: some View {
    HStack(spacing: 0) {
      if offered.shade { button(sunFace(toggles.sun)) { toggles.cycleSun() } }
      if offered.hill { button(hillFace(toggles.hills)) { toggles.cycleHills() } }
      if offered.familiar {
        button(familiarFace(toggles.familiar)) { toggles.cycleFamiliar() }
      }
      if offered.ferry {
        button(ferryFace(toggles.ferries), hint: "") { toggles.ferries.toggle() }
          .accessibilityAddTraits(.isToggle)
      }
    }
    .padding(.vertical, (side - max(side, 44)) / 2)
  }

  private func button(
    _ face: SwitchFace, hint: String = "Changes to the next choice", action: @escaping () -> Void
  ) -> some View {
    Button(action: action) {
      Image(face.glyph)
        .resizable()
        .frame(width: glyph, height: glyph)
        .foregroundStyle(face.tint)
        .frame(width: side, height: max(side, 44))
        .contentShape(.rect)
    }
    .buttonStyle(.plain)
    .accessibilityLabel(face.label)
    .accessibilityValue(face.value)
    .accessibilityHint(hint)
    .accessibilityShowsLargeContentViewer {
      Image(face.glyph)
      Text("\(face.label): \(face.value)")
    }
  }
}

/// A color that follows the theme, from a CSS color per theme.
func themed(light: String, dark: String) -> Color {
  let (lightColor, darkColor) = (uiColor(light), uiColor(dark))
  return Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? darkColor : lightColor })
}

/// The web's glyph for a lens, from web/src/lenses/icons.ts, as an image in the asset catalog.
func lensGlyph(_ id: String) -> String {
  switch id {
  case "rain": "umbrella"
  case "historic": "maps_home_work"
  case "streetlife": "storefront"
  case "pollen": "grain"
  default: "tree_fill"
  }
}
