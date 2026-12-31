import AppCore
import SwiftUI

/// The sheet over the map, the web's bottom card: the lens row and switches on top in every
/// state, then the search field and "Get directions", or the routing card's two fields with what
/// they wait on and the route cards, or a chosen card's header and turn list, or the hint of an
/// armed pick button; and while a field is typed in, its rows.
struct TripSheet: View {
  @Bindable var trip: TripModel
  let lensBar: LensBar<EmptyView>
  /// The active lens's color, the sheet's tint.
  let tint: Color
  /// The chips' glyphs.
  let lenses: Lenses

  @FocusState private var focus: TripField?
  @Environment(\.dynamicTypeSize) private var textSize
  @State private var keyboardUp = false

  /// The sheet content's coordinate space, which the cards' list is measured in.
  static let space = "tripSheet"

  var body: some View {
    VStack(alignment: .leading, spacing: SheetMetrics.spacing) {
      lensBar.trailing(crowded: trip.endpoints.routing) {
        if trip.endpoints.routing { TripControls(trip: trip) }
      }
      Group {
        if let armed = trip.armed {
          Text(TripText.pickHint(armed.end))
            .font(.subheadline)
            .foregroundStyle(.secondary)
            // One row, as the sheet's height leaves it.
            .lineLimit(1)
            .minimumScaleFactor(0.5)
            .dynamicTypeSize(...DynamicTypeSize.accessibility1)
            .frame(maxWidth: .infinity, minHeight: SheetMetrics.row(at: textSize))
        } else if trip.endpoints.routing, let card = trip.chosenCard, let index = trip.chosen {
          if trip.detent == SheetDetent.peek {
            PeekRow(trip: trip, card: card, tint: tint)
          } else {
            ChosenCard(trip: trip, card: card, index: index, tint: tint, lenses: lenses)
          }
        } else if trip.endpoints.routing {
          routing
        } else {
          idle
        }
      }
      .transition(.opacity)
      if let field = trip.focused {
        results(field)
      } else {
        Spacer(minLength: 0)
      }
    }
    .padding(.horizontal, 16)
    .padding(.top, SheetMetrics.top)
    .coordinateSpace(.named(Self.space))
    // Rows too tall for the sheet, as a trip's at its peek, go under its foot, never its top.
    .frame(minHeight: 0, maxHeight: .infinity, alignment: .top)
    // Down to the sheet's own edge; the keyboard still lifts it.
    .ignoresSafeArea(.container, edges: .bottom)
    .animation(.easeInOut(duration: 0.25), value: phase)
    .onGeometryChange(for: CGFloat.self) {
      $0.safeAreaInsets.bottom
    } action: { inset in
      keyboardUp = inset > SheetMetrics.homeInset + 1
    }
    // Under the chips, which take the taps where the two meet.
    .background(alignment: .top) { SheetHandle(trip: trip) }
    .tint(tint)
    .onChange(of: focus) { _, field in
      if let field { trip.focus(field) }
    }
    .onChange(of: trip.focused) { _, field in
      if focus != field { focus = field }
    }
    .onAppear { focus = trip.focused }
    .sensoryFeedback(.selection, trigger: trip.chosen) { _, chosen in chosen != nil }
    .sensoryFeedback(.impact(weight: .light), trigger: trip.pinTaps)
    .sensoryFeedback(.error, trigger: trip.error) { _, error in error != nil }
  }

  private var phase: SheetPhase {
    let chosen = trip.walking
    return SheetPhase(
      armed: trip.armed, routing: trip.endpoints.routing, pin: trip.endpoints.pin != nil,
      chosen: chosen, minimized: chosen && trip.detent == SheetDetent.peek, focused: trip.focused,
      finding: trip.findingRoutes, waiting: trip.waitsForStart, error: trip.error,
      cards: trip.cardsVersion)
  }

  private var idle: some View {
    VStack(spacing: 12) {
      fieldRow(
        .idle, placeholder: "Where to?", leading: "magnifyingglass",
        clearLabel: "Clear the search", pickLabel: "Pick destination on the map")
      if trip.endpoints.pin != nil, trip.focused == nil {
        Button {
          trip.getDirections()
        } label: {
          Label {
            Text("Get directions").fontWeight(.semibold)
          } icon: {
            Image("directions_walk").resizable().frame(width: 18, height: 18)
          }
          .frame(maxWidth: .infinity, minHeight: 32)
        }
        .buttonStyle(.borderedProminent)
        .buttonBorderShape(.capsule)
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
      }
    }
  }

  private var routing: some View {
    VStack(alignment: .leading, spacing: 12) {
      HStack(spacing: 8) {
        VStack(spacing: 8) {
          fieldRow(
            .start,
            placeholder: trip.offersMyLocation ? "My location" : "Pick a starting point",
            leading: "location", clearLabel: "Reset start to your location",
            pickLabel: "Pick start on the map")
          fieldRow(
            .dest, placeholder: "Where to?", leading: "magnifyingglass",
            clearLabel: "Clear destination", pickLabel: "Pick destination on the map")
        }
        if trip.focused == nil {
          Button {
            trip.swap()
          } label: {
            Label("Swap start and destination", systemImage: "arrow.up.arrow.down").fillsHitArea()
          }
          .hitArea()
          .labelStyle(.iconOnly)
          .font(.body.weight(.medium))
          .foregroundStyle(.secondary)
          .buttonStyle(.borderless)
          .dynamicTypeSize(...DynamicTypeSize.accessibility1)
          .accessibilityShowsLargeContentViewer {
            Label("Swap start and destination", systemImage: "arrow.up.arrow.down")
          }
        }
      }
      if trip.focused == nil {
        if let error = trip.error {
          // Never squeezed, so the sheet's fit measures every line.
          Text(error)
            .font(.subheadline)
            .foregroundStyle(themed(light: "#dc2626", dark: "#f87171"))
            .fixedSize(horizontal: false, vertical: true)
        } else if trip.waitsForStart {
          Text(TripText.noStart)
            .font(.footnote)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity)
        } else if trip.findingRoutes {
          GhostRow(trip: trip, tint: tint)
        } else {
          if trip.subwayMissing {
            SubwayWarning(trip: trip)
          }
          if !trip.cards.isEmpty {
            CardList(trip: trip, lenses: lenses).id(trip.cardsVersion).transition(.opacity)
          }
        }
      }
    }
    .onGeometryChange(for: CGFloat.self) {
      $0.frame(in: .named(Self.space)).maxY
    } action: {
      bottom in
      trip.routingMeasured(bottom: bottom)
    }
  }

  private func fieldRow(
    _ field: TripField, placeholder: String, leading: String, clearLabel: String,
    pickLabel: String
  ) -> some View {
    HStack(spacing: 8) {
      HStack(spacing: 8) {
        Image(systemName: leading)
          .foregroundStyle(.secondary)
          .frame(minWidth: 20)
        TextField(
          placeholder,
          text: Binding(get: { trip.text(field) }, set: { trip.type(field, $0) })
        )
        .focused($focus, equals: field)
        .submitLabel(.search)
        .onSubmit { trip.submit(field) }
        .autocorrectionDisabled()
        .textInputAutocapitalization(.never)
        .accessibilityLabel(placeholder)
        .accessibilityIdentifier("field-\(field)")
        HStack(spacing: 0) {
          if trip.canClear(field) || (trip.focused == field && !(trip.drafts[field] ?? "").isEmpty)
          {
            fieldButton(clearLabel, systemImage: "xmark") { trip.clear(field) }
              .foregroundStyle(.secondary)
          }
          fieldButton(pickLabel, systemImage: "scope") { trip.arm(field) }
            .foregroundStyle(trip.armed == field ? tint : .secondary)
            .accessibilityAddTraits(trip.armed == field ? .isSelected : [])
        }
      }
      .buttonStyle(.borderless)
      .padding(.leading, 16)
      .padding(.trailing, 6)
      .frame(minHeight: SheetMetrics.row(at: textSize))
      .background(.fill.tertiary, in: .capsule)
      .dynamicTypeSize(...DynamicTypeSize.accessibility1)
      if trip.focused == field {
        Button("Cancel") {
          focus = nil
          trip.cancelTyping()
        }
        .buttonStyle(.borderless)
      }
    }
  }

  private func fieldButton(
    _ title: String, systemImage: String, action: @escaping () -> Void
  ) -> some View {
    Button(action: action) {
      Label(title, systemImage: systemImage)
        .labelStyle(.iconOnly)
        .frame(width: 36, height: 44)
        .contentShape(.rect)
    }
  }

  private func results(_ field: TripField) -> some View {
    let answer = trip.answers[field] ?? .idle
    return List {
      if field == .start, trip.offersMyLocation {
        Button {
          trip.useMyLocation()
        } label: {
          Label("My location", systemImage: "location")
            .foregroundStyle(tint)
        }
      }
      if let notice = answer.notice(in: trip.region) {
        VStack(alignment: .leading, spacing: 6) {
          Text(notice)
            .font(.subheadline)
            .foregroundStyle(.secondary)
          if answer == .loading, let progress = trip.indexProgress, let total = progress.total,
            total > 0
          {
            ProgressView(value: Double(progress.received), total: Double(total))
          }
        }
      }
      ForEach(Array(answer.rows.enumerated()), id: \.offset) { _, row in
        Button {
          trip.pick(row, in: field)
        } label: {
          ResultRow(row: row)
        }
      }
    }
    .listStyle(.plain)
    .scrollContentBackground(.hidden)
    .contentMargins(
      .bottom, keyboardUp ? 0 : SheetMetrics.fullGap - SheetMetrics.listFoot, for: .scrollContent
    )
    .foregroundStyle(.primary)
  }
}

/// What the sheet shows, any change of which fades.
private struct SheetPhase: Equatable {
  let armed: TripField?
  let routing: Bool
  let pin: Bool
  let chosen: Bool
  let minimized: Bool
  let focused: TripField?
  let finding: Bool
  let waiting: Bool
  let error: String?
  let cards: Int
}

/// A search row: the web's glyph, then its line, on two when the address needs it.
private struct ResultRow: View {
  let row: PlaceRow

  var body: some View {
    let look = RowLook(row.glyph)
    HStack(alignment: .firstTextBaseline, spacing: 12) {
      Image(look.image)
        .resizable()
        .frame(width: 16, height: 16)
        .foregroundStyle(
          look.subwayBlue
            ? AnyShapeStyle(themed(light: "#0062cf", dark: "#4d94ff"))
            : AnyShapeStyle(.secondary)
        )
        // Centered on the first line's capitals.
        .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 2 }
      Text(row.text)
        .lineLimit(2)
        .truncationMode(.tail)
        .foregroundStyle(.primary)
    }
  }
}

/// The one ghost card while the first plan runs: badge "1" in the lens color, "Finding routes…"
/// (then the first route's line) and a small spinner; while the region's streets download, how
/// much of them has come.
private struct GhostRow: View {
  let trip: TripModel
  let tint: Color

  var body: some View {
    HStack(alignment: .top, spacing: 10) {
      CardBadge(index: 0, color: tint)
      VStack(alignment: .leading, spacing: 4) {
        Text(trip.findingLine)
          .webFont(14, weight: .semibold)
          .lineLimit(1)
        ProgressView()
          .controlSize(.mini)
        if let streets = trip.streets {
          Text(
            TripText.gettingStreets(trip.region, received: streets.received, total: streets.total)
          )
          .font(.footnote)
          .foregroundStyle(.secondary)
          ProgressView(value: Double(streets.received), total: Double(streets.total))
        }
      }
      Spacer(minLength: 0)
    }
    .padding(.horizontal, 8)
    .padding(.vertical, 6)
    .frame(minHeight: 44)
    .accessibilityElement(children: .combine)
  }
}

/// A card's number in its color, 20 points across at the default text size, growing with it up
/// to the largest size short of the accessibility ones.
struct CardBadge: View {
  let index: Int
  let color: Color

  var body: some View {
    BadgeCircle(index: index, color: color)
      .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
      .accessibilityHidden(true)
  }
}

/// The badge itself, scaled with Dynamic Type under the cap its parent sets.
private struct BadgeCircle: View {
  let index: Int
  let color: Color
  @ScaledMetric(relativeTo: .body) private var diameter: CGFloat = 20
  @Environment(\.colorScheme) private var colorScheme

  var body: some View {
    Text("\(index + 1)")
      .webFont(10, weight: .semibold)
      .foregroundStyle(.white)
      .frame(width: diameter, height: diameter)
      .background(color, in: .circle)
      // A dark route's color would sink into the dark sheet.
      .overlay {
        if colorScheme == .dark { Circle().strokeBorder(.white.opacity(0.3)) }
      }
  }
}

/// The web's amber box above the cards while no subway timetable has loaded: why the routes
/// leave the subway out, and a button that plans again.
private struct SubwayWarning: View {
  let trip: TripModel

  var body: some View {
    HStack(spacing: 8) {
      Image(systemName: "tram.fill")
        .font(.caption)
        .accessibilityHidden(true)
      Text(TripText.subwayMissing)
        .font(.footnote)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
      Button(TripText.tryAgain) { trip.retry() }
        .font(.footnote.weight(.semibold))
        .foregroundStyle(themed(light: "#92400e", dark: "#fcd34d"))
        .buttonStyle(.borderless)
        .frame(minHeight: 44)
    }
    .foregroundStyle(themed(light: "#78350f", dark: "#fef3c7"))
    .padding(.horizontal, 12)
    .padding(.vertical, 4)
    .background(
      themed(light: "#fffbeb", dark: "#3b2106"), in: .rect(cornerRadius: Radius.card)
    )
    .overlay(
      RoundedRectangle(cornerRadius: Radius.card)
        .strokeBorder(themed(light: "#fcd34d", dark: "#92400e"))
    )
    .accessibilityElement(children: .contain)
  }
}

/// The cards, best first: dimmed and untappable under a moving bar while a new plan runs.
private struct CardList: View {
  let trip: TripModel
  let lenses: Lenses
  @State private var listTop: CGFloat = 0
  @State private var listContent: CGFloat = 0

  var body: some View {
    List {
      ForEach(Array(trip.cards.enumerated()), id: \.offset) { index, card in
        Button {
          trip.choose(index)
        } label: {
          HStack(spacing: 10) {
            CardBadge(index: index, color: Color(uiColor(card.color)))
            VStack(alignment: .leading, spacing: 2) {
              CardLine(card: card, legs: true)
              if !card.chips.isEmpty {
                ChipRow(chips: card.chips, lenses: lenses)
              }
            }
          }
          .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
          .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(index + 1) \(card.line)")
        .accessibilityIdentifier("card-\(index + 1)")
        .listRowInsets(
          EdgeInsets(top: index == 0 ? 0 : 6, leading: 8, bottom: 6, trailing: 8)
        )
        .listRowSeparator(.hidden)
        .listRowBackground(Color.clear)
      }
    }
    .listStyle(.plain)
    .scrollContentBackground(.hidden)
    .contentMargins(
      .bottom, SheetMetrics.bottomGap - SheetMetrics.listFoot, for: .scrollContent
    )
    .onScrollGeometryChange(for: CGFloat.self) { geometry in
      geometry.contentSize.height + geometry.contentInsets.top + geometry.contentInsets.bottom
    } action: { _, content in
      listContent = content
      trip.cardsMeasured(top: listTop, content: content)
    }
    .onGeometryChange(for: CGFloat.self) {
      $0.frame(in: .named(TripSheet.space)).minY
    } action: {
      top in
      listTop = top
      trip.cardsMeasured(top: top, content: listContent)
    }
    .opacity(trip.replanning ? 0.5 : 1)
    .disabled(trip.replanning)
    .overlay(alignment: .top) {
      if trip.replanning { SlidingBar(tint: Color.accentColor) }
    }
  }
}

/// The platform's stand-in for the web's sliding 2 point bar: an indeterminate bar in the tint,
/// which under Reduce Motion fades in place.
private struct SlidingBar: View {
  let tint: Color
  @Environment(\.accessibilityReduceMotion) private var reduceMotion
  @State private var phase = false

  var body: some View {
    GeometryReader { size in
      let width = size.size.width
      Capsule()
        .fill(tint)
        .frame(width: reduceMotion ? width : width / 3, height: 2)
        .opacity(reduceMotion && !phase ? 0.3 : 1)
        .offset(x: reduceMotion ? 0 : phase ? width : -width / 3)
    }
    .frame(height: 2)
    .clipped()
    .onAppear {
      withAnimation(
        reduceMotion
          ? .easeInOut(duration: 1.1).repeatForever()
          : .linear(duration: 1.1).repeatForever(autoreverses: false)
      ) { phase = true }
    }
    .accessibilityHidden(true)
  }
}

/// A card's summary: "{N} min" · "{distance}" then its legs in order, one line, truncating.
struct CardLine: View {
  let card: RouteCard
  /// Whether the legs follow on the line; a chosen card's header puts them in the chips row.
  let legs: Bool

  var body: some View {
    HStack(spacing: 0) {
      Text(card.time)
      Dot()
      Text(card.distance)
      if legs { CardLegs(legs: card.legs, lead: true) }
    }
    .webFont(14, weight: .semibold)
    .lineLimit(1)
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(card.line)
  }
}

/// A card's legs in trip order: "{N} min on" with a pill per line, or a boat pill and
/// "{N} min".
struct CardLegs: View {
  let legs: [CardLeg]
  /// Whether a dot leads the first leg.
  let lead: Bool

  var body: some View {
    HStack(spacing: 0) {
      ForEach(Array(legs.enumerated()), id: \.offset) { index, leg in
        if lead || index > 0 { Dot() }
        switch leg {
        case .rides(let minutes, let lines):
          Text("\(minutes) on")
          ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
            LinePillView(pill: line).padding(.leading, 4)
          }
        case .ferry(let minutes):
          FerryPill().padding(.trailing, 4)
          Text(minutes)
        }
      }
    }
  }
}

/// The gray " · " between a line's parts.
private struct Dot: View {
  var body: some View {
    Text("·")
      .foregroundStyle(.tertiary)
      .padding(.horizontal, 4)
  }
}

/// A train's bullet: a 20 point capsule in the line's colors.
struct LinePillView: View {
  let pill: LinePill
  /// The turn list's 28 point bubble rather than the card's capsule.
  var bubble = false

  var body: some View {
    Text(pill.text)
      .webFont(11, weight: .bold)
      .foregroundStyle(Color(uiColor(pill.textColor)))
      .lineLimit(1)
      .padding(.horizontal, 6)
      .frame(minWidth: bubble ? 28 : 20, minHeight: bubble ? 28 : 20)
      .background(Color(uiColor(pill.color)), in: .capsule)
      .fixedSize()
  }
}

/// A boat's bullet: the ferry layer's glyph in white on its blue.
private struct FerryPill: View {
  var body: some View {
    Image("PiBoatFill")
      .resizable()
      .frame(width: 12, height: 12)
      .foregroundStyle(.white)
      .padding(.horizontal, 6)
      .frame(minWidth: 20, minHeight: 20)
      .background(themed(light: "#2563eb", dark: "#60a5fa"), in: .capsule)
      .accessibilityHidden(true)
  }
}

/// A card's chips, scrolling sideways: each factor's glyph and whole number in its tint, bold on
/// the best card for it.
struct ChipRow: View {
  let chips: [CardChip]
  let lenses: Lenses
  /// What leads the row: a chosen card's legs.
  var lead: [CardLeg] = []
  @ScaledMetric(relativeTo: .body) private var glyphSide: CGFloat = 14

  var body: some View {
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: 10) {
        if !lead.isEmpty {
          CardLegs(legs: lead, lead: false)
            .webFont(12, weight: .semibold)
        }
        ForEach(chips, id: \.key) { chip in
          HStack(spacing: 2) {
            if let glyph = lenses.chipGlyph(chip.key) {
              Image(glyph)
                .resizable()
                .frame(width: glyphSide, height: glyphSide)
            }
            Text("\(chip.percent)")
              .webFont(12, weight: chip.best ? .bold : .medium, monospacedDigits: true)
          }
          .foregroundStyle(Color(uiColor(chip.color)))
          .accessibilityElement(children: .ignore)
          .accessibilityLabel("\(chip.label) \(chip.percent)")
        }
      }
    }
    .scrollDisabled(false)
  }
}

/// The sheet's handle, drawn and worded as the system's: a tap above the chips steps the sheet up,
/// and from its tallest back down.
private struct SheetHandle: View {
  let trip: TripModel
  @Environment(\.colorScheme) private var scheme

  var body: some View {
    Color.clear
      .frame(width: 100, height: 14)
      .contentShape(.rect)
      .onTapGesture { cycle() }
      .overlay(alignment: .top) {
        Capsule()
          .fill(Color(uiColor: .tertiaryLabel))
          .frame(width: 60, height: 4)
          .padding(.top, 6)
          // Darkens the glass behind by a fixed step, or lightens it, as the system's does.
          .blendMode(scheme == .dark ? .plusLighter : .plusDarker)
      }
      .accessibilityElement()
      .accessibilityLabel("Sheet Grabber")
      .accessibilityValue(size)
      .accessibilityHint("Adjusts the size of the sheet")
      .accessibilityAddTraits(.isButton)
      .accessibilityAction { cycle() }
      .accessibilityAdjustableAction { direction in
        trip.stepSheet(up: direction == .increment)
      }
      .accessibilityHidden(trip.detentSteps.count < 2)
  }

  private var size: String {
    switch trip.detent {
    case SheetDetent.peek: "Collapsed"
    case SheetDetent.full: "Expanded"
    default: "Half screen"
    }
  }

  private func cycle() {
    if !trip.stepSheet(up: true), let lowest = trip.detentSteps.first { trip.detent = lowest }
  }
}

/// The trip's buttons in the sheet's top corner: Minimize while a route is chosen, which turns to
/// Expand while the sheet is down, then Close outermost.
private struct TripControls: View {
  let trip: TripModel

  var body: some View {
    HStack(spacing: 12) {
      if trip.chosenCard != nil {
        let minimized = trip.detent == SheetDetent.peek
        button(
          minimized ? "Expand directions" : "Minimize directions",
          systemImage: minimized ? "chevron.up" : "chevron.down"
        ) { trip.detent = minimized ? SheetDetent.half : SheetDetent.peek }
      }
      button("Close directions", systemImage: "xmark") { trip.close() }
    }
    .labelStyle(.iconOnly)
    .font(.system(size: 15, weight: .medium))
    .foregroundStyle(.secondary)
    .buttonStyle(.borderless)
  }

  private func button(
    _ title: String, systemImage: String, action: @escaping () -> Void
  ) -> some View {
    Button(action: action) {
      Label(title, systemImage: systemImage).fillsHitArea()
    }
    .hitArea(drawn: CGSize(width: 32, height: 32))
    .accessibilityShowsLargeContentViewer { Label(title, systemImage: systemImage) }
  }
}

/// A chosen card: Back, its badge and line with its legs and chips under it, and the Google Maps
/// button; then its turn list, the next step highlighted while the fix is near it.
private struct ChosenCard: View {
  let trip: TripModel
  let card: RouteCard
  let index: Int
  let tint: Color
  let lenses: Lenses

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      HStack(spacing: 6) {
        Button {
          trip.back()
        } label: {
          Label("Back to the other routes", systemImage: "chevron.left").fillsHitArea()
        }
        .labelStyle(.iconOnly)
        .font(.system(size: 17, weight: .medium))
        .foregroundStyle(.secondary)
        .hitArea(drawn: CGSize(width: 32, height: 32))
        CardBadge(index: index, color: Color(uiColor(card.color)))
        VStack(alignment: .leading, spacing: 2) {
          CardLine(card: card, legs: false)
          if !card.chips.isEmpty || !card.legs.isEmpty {
            ChipRow(chips: card.chips, lenses: lenses, lead: card.legs)
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        GoogleButton(url: trip.googleURL, rides: card.rides)
      }
      .buttonStyle(.borderless)
      // A re-plan that failed says so over the turns of the route still drawn, as on the web.
      if let error = trip.error {
        Text(error)
          .font(.subheadline)
          .foregroundStyle(themed(light: "#dc2626", dark: "#f87171"))
          .fixedSize(horizontal: false, vertical: true)
      }
      ManeuverList(trip: trip, tint: tint)
    }
  }
}

/// Opens the chosen card's route in Google Maps; disabled until its waypoints are planned.
private struct GoogleButton: View {
  let url: URL?
  let rides: Bool

  var body: some View {
    let label =
      rides ? "Navigate by transit in Google Maps" : "Navigate this route in Google Maps"
    Button {
      if let url { UIApplication.shared.open(url) }
    } label: {
      Image("FcGoogle")
        .resizable()
        .frame(width: 20, height: 20)
        .fillsHitArea()
    }
    .hitArea(drawn: CGSize(width: 32, height: 32))
    .disabled(url == nil)
    .opacity(url == nil ? 0.4 : 1)
    .accessibilityLabel(label)
  }
}

/// The chosen card's turn list; rows aren't tappable.
private struct ManeuverList: View {
  let trip: TripModel
  let tint: Color
  @Environment(\.accessibilityReduceMotion) private var reduceMotion

  var body: some View {
    ScrollViewReader { scroller in
      List {
        ForEach(Array(trip.directions.enumerated()), id: \.offset) { index, row in
          ManeuverRow(row: row, state: state(index), tint: tint)
            .id(index)
            .listRowInsets(EdgeInsets(top: 0, leading: 0, bottom: 4, trailing: 0))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
        }
      }
      .listStyle(.plain)
      .scrollContentBackground(.hidden)
      .contentMargins(.bottom, margin, for: .scrollContent)
      .onChange(of: trip.progress?.next) { _, next in
        guard let next else { return }
        withAnimation(reduceMotion ? nil : .default) { scroller.scrollTo(Int(next)) }
        if trip.directions.indices.contains(Int(next)) {
          AccessibilityNotification.Announcement(trip.directions[Int(next)].text).post()
        }
      }
      .onAppear {
        if let next = trip.progress?.next { scroller.scrollTo(Int(next)) }
      }
    }
  }

  // Down to the last step's glyph, which stands 14 points up its row.
  private var margin: CGFloat {
    let gap = trip.detent == SheetDetent.full ? SheetMetrics.fullGap : SheetMetrics.bottomGap
    return gap - SheetMetrics.listFoot - 14
  }

  // The web's maneuverState: the next row is highlighted, every row up to the current one passed.
  private func state(_ index: Int) -> ManeuverRow.State {
    guard let progress = trip.progress else { return .ahead }
    if index == Int(progress.next) {
      return .next
    } else if index <= Int(progress.current) {
      return .passed
    } else {
      return .ahead
    }
  }
}

/// A step's glyph in its color, in a 28 point bubble tinted with it.
private struct StepBubble: View {
  let glyph: String
  let color: Color
  @Environment(\.colorScheme) private var colorScheme

  var body: some View {
    let dark = colorScheme == .dark
    Image(glyph)
      .resizable()
      .frame(width: 16, height: 16)
      .foregroundStyle(dark ? color.mix(with: .white, by: 0.6) : color)
      .frame(width: 28, height: 28)
      .background(color.opacity(dark ? 0.24 : 0.12), in: .circle)
  }
}

/// A turn: its glyph in a 28 point bubble (a ride shows its line's pill), its text, and the
/// trailing duration or distance.
private struct ManeuverRow: View {
  enum State {
    case passed, next, ahead
  }

  let row: DirectionRow
  let state: State
  let tint: Color
  @ScaledMetric(relativeTo: .body) private var badge: CGFloat = 20

  var body: some View {
    HStack(spacing: 8) {
      Group {
        if let pill = row.pill {
          LinePillView(pill: pill, bubble: true)
        } else {
          StepBubble(glyph: row.glyph, color: accent)
        }
      }
      // Starts the text where the header's does, past its Back button and its badge, which stops
      // growing at 27 points.
      .frame(minWidth: 28 + min(badge, 27), alignment: .leading)
      Text(row.text)
        .webFont(14, weight: state == .next ? .medium : .regular)
        .foregroundStyle(textColor)
        .frame(maxWidth: .infinity, alignment: .leading)
      if !row.figure.isEmpty {
        Text(row.figure)
          .webFont(12, weight: .medium)
          .foregroundStyle(.secondary)
      }
    }
    .padding(.horizontal, 8)
    .padding(.vertical, 6)
    .background(state == .next ? tint.opacity(0.18) : .clear, in: .rect(cornerRadius: Radius.row))
    .opacity(state == .passed ? 0.5 : 1)
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(state == .next ? .isSelected : [])
  }

  private var accent: Color {
    switch row.kind {
    case .landmark: themed(light: "#8e6704", dark: "#d7b16d")
    case .art: themed(light: "#2552aa", dark: "#92b8fd")
    default: tint
    }
  }

  private var textColor: Color {
    switch row.kind {
    case .landmark, .art: accent
    default: .primary
    }
  }
}

/// The minimized chosen card: the next step's glyph, its text and how far it is, or the card's
/// line; tapping it brings the directions back.
private struct PeekRow: View {
  let trip: TripModel
  let card: RouteCard
  let tint: Color
  @Environment(\.dynamicTypeSize) private var textSize

  var body: some View {
    Button {
      trip.detent = SheetDetent.half
    } label: {
      HStack(spacing: 12) {
        if let progress = trip.progress, trip.directions.indices.contains(Int(progress.next)) {
          let row = trip.directions[Int(progress.next)]
          StepBubble(glyph: row.glyph, color: tint)
          VStack(alignment: .leading, spacing: 0) {
            Text(row.text)
              .webFont(14, weight: .semibold)
              .lineLimit(1)
            Text(progress.peek)
              .webFont(12, weight: .medium)
              .foregroundStyle(.secondary)
          }
        } else {
          Text(card.line)
            .webFont(14, weight: .semibold)
            .lineLimit(1)
        }
        Spacer(minLength: 0)
      }
      .frame(minHeight: SheetMetrics.row(at: textSize))
      .contentShape(.rect)
    }
    .buttonStyle(.plain)
    // The minimized sheet's height is fixed, so its two lines stop where they still fit.
    .dynamicTypeSize(...DynamicTypeSize.accessibility1)
    .accessibilityLabel("Expand directions")
  }
}

/// Text at the web's pixel size, growing with Dynamic Type as body text does.
private struct WebFont: ViewModifier {
  @ScaledMetric private var size: CGFloat
  let weight: Font.Weight
  let monospacedDigits: Bool

  init(size: CGFloat, weight: Font.Weight, monospacedDigits: Bool) {
    _size = ScaledMetric(wrappedValue: size, relativeTo: .body)
    self.weight = weight
    self.monospacedDigits = monospacedDigits
  }

  func body(content: Content) -> some View {
    let font = Font.system(size: size, weight: weight)
    content.font(monospacedDigits ? font.monospacedDigit() : font)
  }
}

/// Lays its one view out at that view's own size but gives it at least `minimum` to fill, centered,
/// so a flexible button takes taps and reads to VoiceOver over the larger area while drawing the
/// same and moving nothing around it.
private struct HitArea: Layout {
  let minimum: CGSize
  /// The point of the view that stays put as its area grows: the center, or an edge kept where
  /// a neighbor sits.
  let anchor: UnitPoint

  func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
    subviews.first?.sizeThatFits(.unspecified) ?? .zero
  }

  func placeSubviews(
    in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()
  ) {
    let size = CGSize(
      width: max(bounds.width, minimum.width), height: max(bounds.height, minimum.height))
    let point = CGPoint(
      x: bounds.minX + anchor.x * bounds.width, y: bounds.minY + anchor.y * bounds.height)
    subviews.first?.place(at: point, anchor: anchor, proposal: .init(size))
  }
}

extension View {
  /// Sets text at the web's `size` in points, scaled with Dynamic Type.
  func webFont(_ size: CGFloat, weight: Font.Weight = .regular, monospacedDigits: Bool = false)
    -> some View
  {
    modifier(WebFont(size: size, weight: weight, monospacedDigits: monospacedDigits))
  }

  /// Takes taps over at least `width` by `height` points, the system's 44 by default, drawing
  /// the same and taking no more room; the view must fill what it is given, as a button whose
  /// label ``fillsHitArea()`` does. A `drawn` size is the one the view keeps for layout; the area
  /// grows evenly around the view's `anchor`.
  func hitArea(
    drawn: CGSize? = nil, width: CGFloat = 44, height: CGFloat = 44, anchor: UnitPoint = .center
  ) -> some View {
    HitArea(minimum: CGSize(width: width, height: height), anchor: anchor) {
      frame(
        idealWidth: drawn?.width, maxWidth: drawn == nil ? nil : .infinity,
        idealHeight: drawn?.height, maxHeight: drawn == nil ? nil : .infinity)
    }
  }

  /// A label that fills its hit area and takes taps over all of it, drawn at the `alignment` that
  /// matches the hit area's anchor.
  func fillsHitArea(alignment: Alignment = .center) -> some View {
    frame(maxWidth: .infinity, maxHeight: .infinity, alignment: alignment).contentShape(.rect)
  }
}
