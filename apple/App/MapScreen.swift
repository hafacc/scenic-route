import AppCore
import CoreLocation
import SwiftUI

/// The map screen's models, made once at launch.
///
/// They are made outside any view's body: reads made while one is built would otherwise be
/// tracked by the body that builds it, so its later changes would rebuild that body, and with it
/// another set of models, without end.
@MainActor struct MapModels {
  /// The device's location.
  let location: LocationFeed
  /// The trip.
  let trip: TripModel
  /// Which trees the genus and pollen layers draw.
  let filters: TreeFilters
  /// The time the overlays draw at and the wind the pollen leans on.
  let live: LiveMap
  /// This device's walks.
  let walks: WalkHistory
  /// What remembers walks with the app closed.
  let recorder: WalkRecorder

  /// The models for `setup` and `launch`.
  init(setup: MapSetup, launch: LaunchOptions) {
    location = LocationFeed(enabled: launch.location, fixed: launch.fix)
    if launch.walked {
      setup.walks?.log(fixes: [
        WalkFix(
          lat: 40.7359, lng: -73.9911, accuracy: 5, speed: 1.4,
          atMs: Int64(Date.now.timeIntervalSince1970 * 1000))
      ])
    }
    walks = WalkHistory(
      walks: setup.walks, store: setup.store, overlays: setup.overlays, regions: setup.regions)
    recorder = WalkRecorder(
      history: walks, regions: setup.regions, enabled: launch.location && launch.fix == nil,
      standInWalking: launch.walking)
    trip = TripModel(
      regions: setup.regions, store: setup.store, overlays: setup.overlays, location: location,
      launch: launch)
    filters = TreeFilters(overlays: setup.overlays, launch: launch)
    live = LiveMap(
      overlays: setup.overlays, regions: setup.regions,
      fixedEpochMs: launch.epochMs(timeZone: trip.region.timeZone), wind: launch.wind)
    location.onFix = { [weak trip] in trip?.fixChanged() }
    location.onLocations = { [weak walks, weak recorder] locations in
      recorder?.feedFixed(locations)
      walks?.log(locations, front: UIApplication.shared.applicationState != .background)
    }
    location.remembering = walks.remembering
    recorder.askWhileUsing = { [weak location] in location?.ask() }
    walks.onRouting = { [weak trip] in trip?.setWalks($0) }
  }
}

/// The full-screen map with its controls, as the web's main page: the trip sheet with the lens row,
/// search and the trip's ends, the region, the lens's layers and the user's location.
struct MapScreen: View {
  let setup: MapSetup
  let offline: OfflineData
  let launch: LaunchOptions

  @Environment(\.colorScheme) private var colorScheme
  @Environment(\.scenePhase) private var scenePhase
  @Environment(\.openURL) private var openURL
  @State private var trip: TripModel
  @State private var choice: LensChoice
  /// Whether the pollen lens is offered; read off the main thread, since the core may fetch its
  /// table and feed, and false until then or when a read fails.
  @State private var inSeason = false
  @State private var filters: TreeFilters
  @State private var genusRows: [GenusRow] = []
  @State private var pollenRows: [PollenRow] = []
  @State private var toggles: LensToggles
  /// The region whose lens season has been read; plans wait for it, since it decides the lens.
  @State private var seasonRegion: String?
  /// A link's lens and switches, used this session without being saved.
  @State private var linkChoice: LensChoice?
  @State private var linkToggles: LensToggles?
  @State private var location: LocationFeed
  @State private var live: LiveMap
  @State private var walks: WalkHistory
  @State private var recorder: WalkRecorder
  @State private var screen: AppScreen?
  @AppStorage(AppTheme.key) private var theme = AppTheme.system

  init(setup: MapSetup, offline: OfflineData, launch: LaunchOptions, models: MapModels) {
    self.setup = setup
    self.offline = offline
    self.launch = launch
    _screen = State(
      initialValue: launch.screen.flatMap {
        AppScreen(rawValue: $0 == "downloads" ? "settings" : $0)
      })
    _location = State(initialValue: models.location)
    _trip = State(initialValue: models.trip)
    _filters = State(initialValue: models.filters)
    _choice = State(
      initialValue: launch.choice(
        over: LensChoice.stored ?? LensChoice(lens: setup.lenses.defaultID)))
    let link = launch.link
    _toggles = State(
      initialValue: (LensToggles.stored ?? LensToggles()).with(
        sun: link?.sun, hills: link?.hills, ferries: link?.ferries))
    _live = State(initialValue: models.live)
    _walks = State(initialValue: models.walks)
    _recorder = State(initialValue: models.recorder)
  }

  private var region: Region { trip.region }

  // A fixed location stands in for the device's even where the launch asks for none.
  private var usesLocation: Bool { launch.location || launch.fix != nil }

  private var lenses: [Lens] { setup.lenses.offered(in: region, inSeason: inSeason) }

  private var lens: Lens { setup.lenses.lens(choice.lens, in: region, inSeason: inSeason) }

  // The web's `familiarHere`: the walked-streets switch and the History layer are offered.
  private var walksHere: Bool { walks.offered(in: region.id) }

  private var shown: Set<String> {
    Set(choice.shown(lens, region: region, lenses: setup.lenses, walksHere: walksHere))
  }

  // Nil until the region's lens season is known, which decides the lens a plan takes.
  private var planInputs: PlanInputs? {
    guard seasonRegion == region.id else { return nil }
    let pricesPollen = lens.needs.contains("pollen")
    // A switch not offered weighs nothing, so it asks for no new plan either.
    var toggles = toggles
    if !walksHere { toggles.familiar = .neutral }
    return PlanInputs(
      lens: lens.id, toggles: toggles, pollenOff: filters.pollenOff, pricesPollen: pricesPollen)
  }

  // The graph's factors once a router is open in this region, else the region's.
  private var switches: SwitchesOffered {
    if let factors = trip.factors {
      SwitchesOffered(factors: factors, walksHere: walksHere)
    } else {
      SwitchesOffered(lenses: setup.lenses, region: region, walksHere: walksHere)
    }
  }

  var body: some View {
    GeometryReader { screenSize in
      map
        .sheet(isPresented: .constant(true)) {
          sheet
            .onGeometryChange(for: [CGFloat].self) {
              [$0.size.height, $0.size.height + $0.safeAreaInsets.top + $0.safeAreaInsets.bottom]
            } action: { heights in
              trip.sheetMeasured(
                height: heights[0], outer: heights[1], screen: screenSize.size.height)
            }
        }
    }
    .task(id: "\(region.id) \(live.timeVersion)") {
      let (overlays, region, epochMs) = (setup.overlays, region.id, live.epochMs)
      (inSeason, genusRows, pollenRows) = await Task.detached {
        (
          (try? overlays.pollenInSeason(region: region, epochMs: epochMs)) ?? false,
          overlays.genusLegend(region: region),
          (try? overlays.pollenLegend(region: region, epochMs: epochMs)) ?? []
        )
      }.value
      if region == self.region.id { seasonRegion = region }
    }
    .onAppear {
      trip.onLink = { open($0) }
      if launch.location, launch.fix == nil { location.ask() }
      if launch.fix != nil { trip.fixChanged() }
      live.start()
      offline.refresh()
      walks.shownRegion = region.id
      walks.cameToFront()
      if let region = launch.download {
        offline.downloads.start(region, wifiOnly: false)
      }
    }
    .onChange(of: scenePhase != .background && screen == nil, initial: true) { _, shown in
      location.shown = shown
    }
    .onChange(of: trip.following, initial: true) { _, following in location.following = following }
    .onChange(of: trip.walking, initial: true) { _, walking in location.walking = walking }
    .onChange(of: region.id) { _, region in walks.shownRegion = region }
    .onChange(of: walks.remembering) { _, remembering in
      location.remembering = remembering
      recorder.rememberingChanged()
    }
    // The feed has the location while the app is in front or directions are open.
    .onChange(of: scenePhase != .background || trip.walking, initial: true) { _, active in
      recorder.feedActive = active
    }
    .onChange(of: scenePhase) { _, phase in
      if phase == .active {
        live.tick()
        offline.refresh()
        recorder.refresh()
        walks.cameToFront()
      }
    }
    .onChange(of: shown.contains("pollen")) { _, pollen in
      if pollen { live.requestWind() }
    }
    .onChange(of: choice) { old, choice in
      if choice != linkChoice {
        choice.store(lens: choice.lens != old.lens, defaultLens: setup.lenses.defaultID)
      }
      trip.lensChanged()
    }
    .onChange(of: live.forecasts) { _, _ in trip.windLanded() }
    .onChange(of: toggles) { _, toggles in
      if toggles != linkToggles { toggles.store() }
      trip.lensChanged()
    }
    .onChange(of: planInputs, initial: true) { _, inputs in
      if let inputs { trip.setInputs(inputs) }
    }
    .onChange(of: colorScheme, initial: true) { _, scheme in
      trip.dark = scheme == .dark
    }
    .onOpenURL { url in
      if let link = readLink(url.absoluteString) { open(link) }
    }
    .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
      if let url = activity.webpageURL, let link = readLink(url.absoluteString) { open(link) }
    }
  }

  private var map: some View {
    MapView(
      setup: setup,
      look: MapLook(
        region: region.id, shown: shown, dark: colorScheme == .dark, epochMs: live.epochMs,
        timeVersion: live.timeVersion,
        pollenVersion: live.pollenVersion + filters.pollenVersion,
        genusVersion: filters.genusVersion, genera: filters.genera,
        genusPlain: filters.genusCollapsed, walksVersion: walks.version),
      markers: TripMarkers(
        start: trip.endpoints.manualStart?.point, dest: trip.endpoints.dest?.point,
        pin: trip.endpoints.pin?.point, color: lens.color),
      drawing: trip.drawing,
      camera: trip.camera,
      showsUser: usesLocation && location.allowed,
      puck: location.puck,
      tapsArmed: trip.tapsArmed,
      attributionLift: trip.sheetHeight + 2,
      onTap: { trip.mapTapped(at: $0) },
      onDrop: { trip.markerDropped($0, at: $1) },
      onUserPan: { trip.userPanned() },
      onChoose: { index, line in line ? trip.lineTapped(index) : trip.choose(index) },
      onDragging: { trip.setDragging($0) }
    ) { center, tileZoom, bounds in
      trip.cameraIdle(center: center, tileZoom: tileZoom, view: bounds)
      live.cameraIdle(lat: center.lat, lng: center.lng, pollen: shown.contains("pollen"))
    }
    .ignoresSafeArea()
    // VoiceOver reads the legends, then the buttons, then the map.
    .overlay(alignment: .topTrailing) {
      controls.padding(.top, 8).accessibilitySortPriority(1)
    }
    .overlay(alignment: .topLeading) { legend.accessibilitySortPriority(2) }
  }

  // One sheet for the whole trip, never dismissed; the map stays usable under it up to half.
  private var sheet: some View {
    TripSheet(
      trip: trip,
      lensBar: LensBar(
        lenses: lenses, active: lens.id, offered: switches, toggles: $toggles
      ) { choice.lens = $0 },
      tint: Color(uiColor(lens.color)),
      lenses: setup.lenses
    )
    .presentationDetents(trip.detents, selection: $trip.detent)
    // The system's takes the taps on the chips under it, so the sheet draws its own.
    .presentationDragIndicator(.hidden)
    // Every detent but the typing one; an upper bound outside the detents offered blocks the map.
    .presentationBackgroundInteraction(trip.focused == nil ? .enabled : .disabled)
    .presentationContentInteraction(.scrolls)
    .interactiveDismissDisabled()
    .preferredColorScheme(launch.colorScheme ?? theme.colorScheme)
    .sheet(item: $screen) { screen in
      switch screen {
      case .settings:
        SettingsView(
          offline: offline, regions: setup.regions, walks: walks, recorder: recorder,
          showDownloads: launch.screen == "downloads")
      case .about:
        AboutView(region: region, credits: setup.credits)
      }
    }
  }

  // The web's phone column beside the controls: the lens's layer key, then the tree legend for
  // its genus or pollen wash.
  private var legend: some View {
    let genusShown = shown.contains("genus") && !genusRows.isEmpty
    let pollenShown = shown.contains("pollen") && !pollenRows.isEmpty
    return VStack(alignment: .leading, spacing: 8) {
      banners
      LayerKey(
        own: keyRows(lens.overlays),
        extras: keyRows(setup.lenses.extras(in: region, walksHere: walksHere)),
        toggleOwn: { choice.toggleLayer($0, in: lens) }, toggleExtra: { choice.toggleExtra($0) })
      if genusShown {
        GenusLegend(rows: genusRows, filters: filters)
      } else if pollenShown {
        PollenLegend(
          rows: pollenRows, wind: setup.overlays.windLine(), filters: filters)
      }
    }
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .sensoryFeedback(.selection, trigger: filters.genusVersion + filters.pollenVersion)
    .accessibilityElement(children: .contain)
    .frame(maxWidth: LegendMetrics.width, alignment: .leading)
    .padding(.leading, 16)
    // Clear of the map buttons: their edge, their width and a gap.
    .padding(.trailing, 72)
    .padding(.top, 8)
  }

  // As the web's key, a layer with no single color (genus, pollen) has no row, so it can't be hidden.
  private func keyRows(_ ids: [String]) -> [LayerKeyRow] {
    ids.compactMap { id in
      guard let entry = setup.layerKeys.entry(id), let swatch = entry.swatch else { return nil }
      return LayerKeyRow(
        id: id, color: swatch.color(dark: colorScheme == .dark), name: entry.label(in: region.id),
        strength: id == "treecover"
          ? setup.overlays.treeCoverOpacity(region: region.id, epochMs: live.epochMs) : 1,
        on: choice.isOn(id, in: lens))
    }
  }

  // Above the layer card, as on the web's phone column, and clear of the buttons beside it.
  @ViewBuilder private var banners: some View {
    switch location.problem {
    case .denied:
      Banner(
        text:
          "Location is off for Scenic Route. Turn it on in Settings › Privacy & Security › Location Services.",
        action: (
          "Open Settings",
          { UIApplication.shared.open(URL(string: UIApplication.openSettingsURLString)!) }
        )
      ) { location.dismiss() }
    case .failed:
      Banner(text: "Couldn't get your location. Make sure location services are on.") {
        location.dismiss()
      }
    case nil: EmptyView()
    }
    if offline.basemapUnavailable {
      Banner(text: "Map background unavailable — check your connection.")
    }
    if offline.showsUpdateBanner {
      Banner(text: "Update the app for newer map data") { offline.showsUpdateBanner = false }
    }
  }

  private var controls: some View {
    GlassEffectContainer {
      VStack(spacing: 10) {
        if usesLocation {
          Button {
            trip.tapFollow()
          } label: {
            if trip.followsFix {
              Label("Following your location", systemImage: "location.fill")
            } else {
              Label("Follow your location", systemImage: "location")
            }
          }
        }
        Button {
          if let url = trip.shareLink() { share(url) }
        } label: {
          Label("Share a link to this view", systemImage: "square.and.arrow.up")
        }
        Menu {
          Picker(selection: regionChoice) {
            ForEach(setup.regions.cities) { Text($0.name).tag($0) }
          } label: {
            Label("Region", systemImage: "map")
            Text(region.name)
          }
          .pickerStyle(.menu)
          Picker(selection: $theme) {
            ForEach(AppTheme.allCases) { Text($0.label).tag($0) }
          } label: {
            Label("Theme", systemImage: "circle.lefthalf.filled")
            Text(theme.label)
          }
          .pickerStyle(.menu)
          // The web's entry, opening a new GitHub issue; a button, since a link drops the subtitle.
          Button {
            openURL(URL(string: "https://github.com/hafacc/scenic-route/issues/new")!)
          } label: {
            Image(systemName: "bubble.left")
            Text("Feedback")
            Text("Tell me about a problem or an idea")
          }
          Button {
            screen = .settings
          } label: {
            Label("Settings", systemImage: "gearshape")
          }
          Button {
            screen = .about
          } label: {
            Label("About", systemImage: "info.circle")
          }
        } label: {
          Label("Menu", systemImage: "ellipsis")
        }
      }
      .labelStyle(MapButtonLabel())
      .font(.system(size: 17, weight: .medium))
      .buttonStyle(.glass)
      .buttonBorderShape(.circle)
      .controlSize(.large)
    }
    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
    .accessibilityElement(children: .contain)
    .padding(.trailing, 12)
  }

  // The system's share sheet, whose Copy is the web's "Link copied".
  private func share(_ url: URL) {
    let scene = UIApplication.shared.connectedScenes.first { $0 is UIWindowScene } as? UIWindowScene
    var top = scene?.keyWindow?.rootViewController
    while let presented = top?.presentedViewController { top = presented }
    let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    sheet.popoverPresentationController?.sourceView = top?.view
    top?.present(sheet, animated: true)
  }

  // A link opened while the app runs: its lens and switches for this session, its trees for the
  // pollen, and its places and camera.
  private func open(_ link: LinkState) {
    if let lens = link.lens {
      var next = choice
      next.lens = lens
      linkChoice = next
      choice = next
    }
    if link.sun != nil || link.hills != nil || link.ferries != nil {
      let next = toggles.with(sun: link.sun, hills: link.hills, ferries: link.ferries)
      linkToggles = next
      toggles = next
    }
    if let off = link.pollenOff { filters.setPollenOff(Set(off)) }
    if let inputs = planInputs { trip.setInputs(inputs) }
    trip.open(link)
  }

  // A pick moves the camera as the web's switcher does: a cut to the region's center.
  private var regionChoice: Binding<Region> {
    Binding {
      region
    } set: {
      trip.pickRegion($0)
    }
  }
}

/// A map button's icon in one box whatever its symbol's shape, so the glass around each is alike.
private struct MapButtonLabel: LabelStyle {
  func makeBody(configuration: Configuration) -> some View {
    // The icon alone would leave VoiceOver without the button's name.
    Label(configuration)
      .labelStyle(.iconOnly)
      // The system's glass adds 31 points, for a 48 point circle.
      .frame(width: 17, height: 17)
      .accessibilityShowsLargeContentViewer {
        configuration.icon
        configuration.title
      }
  }
}

/// A screen presented over the map.
enum AppScreen: String, Identifiable {
  case settings
  case about

  var id: String { rawValue }
}

/// A notice above the layer card, with an optional button, dismissible when given `dismiss`.
struct Banner: View {
  let text: String
  /// A button's title and what it does.
  var action: (title: String, run: () -> Void)?
  var dismiss: (() -> Void)?

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      VStack(alignment: .leading, spacing: 0) {
        Text(text)
          .font(.footnote)
        if let action {
          Button(action: action.run) {
            Text(action.title)
              .frame(minHeight: 44, alignment: .leading)
              .contentShape(.rect)
          }
          .font(.footnote.weight(.semibold))
          .padding(.bottom, -8)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      if let dismiss {
        Button(action: dismiss) {
          Label("Dismiss", systemImage: "xmark")
            .labelStyle(.iconOnly)
            .frame(width: 44, height: 44)
            .contentShape(.rect)
        }
        .font(.footnote.weight(.semibold))
        .foregroundStyle(.secondary)
        // Its reach past the banner's own padding leaves the banner no taller.
        .padding(.trailing, -12)
        .padding(.vertical, -14)
      }
    }
    .padding(.horizontal, 12)
    .padding(.vertical, 8)
    .glassEffect(in: .rect(cornerRadius: Radius.card))
  }
}

/// A camera move the map applies once: a cut, or an ease over `duration` seconds, or a frame
/// around a route.
struct CameraMove: Equatable {
  let id = UUID()
  /// Where the camera looks.
  let center: LatLng
  /// The tile zoom (256 px tiles); nil keeps the current zoom.
  let tileZoom: Double?
  /// The ease's length; 0 cuts.
  var duration: TimeInterval = 0
  /// The sheet's height under which `center` is framed, midway down the map above it; 0 puts
  /// `center` at the view's center, as a link's `at=` does.
  var bottomInset: Double = 0
  /// A route's bounds to fit above the sheet, in place of `center` and `tileZoom`.
  var fit: RegionBounds?

  /// A move to `center` at `tileZoom`.
  init(center: LatLng, tileZoom: Double?, duration: TimeInterval = 0, bottomInset: Double = 0) {
    self.center = center
    self.tileZoom = tileZoom
    self.duration = duration
    self.bottomInset = bottomInset
  }

  /// A frame around `bounds` above a sheet `bottomInset` points tall.
  init(fit bounds: RegionBounds, bottomInset: Double) {
    center = LatLng(
      lat: (bounds.south + bounds.north) / 2, lng: (bounds.west + bounds.east) / 2)
    tileZoom = nil
    self.bottomInset = bottomInset
    fit = bounds
  }

  static func == (lhs: CameraMove, rhs: CameraMove) -> Bool { lhs.id == rhs.id }
}

extension LensToggles {
  private static let key = "lensToggles"

  /// The switches this device last saved, if any.
  static var stored: LensToggles? {
    UserDefaults.standard.data(forKey: key).flatMap {
      try? JSONDecoder().decode(LensToggles.self, from: $0)
    }
  }

  /// Saves the switches on this device.
  func store() {
    UserDefaults.standard.set(try? JSONEncoder().encode(self), forKey: Self.key)
  }
}

extension LensChoice {
  private static let key = "lensChoice"

  /// The choice this device last saved, if any.
  static var stored: LensChoice? {
    UserDefaults.standard.data(forKey: key).flatMap {
      try? JSONDecoder().decode(LensChoice.self, from: $0)
    }
  }

  /// Saves the choice's layers and extras on this device, and its lens too when `lens`, as the
  /// web keeps a link's lens only once the reader picks a lens; until then the lens last saved,
  /// else `defaultLens`, stays.
  func store(lens: Bool, defaultLens: String) {
    var saved = self
    if !lens { saved.lens = Self.stored?.lens ?? defaultLens }
    UserDefaults.standard.set(try? JSONEncoder().encode(saved), forKey: Self.key)
  }
}
