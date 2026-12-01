import AppCore
import MapLibre
import SwiftUI

/// What the map shows over the basemap: the region, the overlays on, the theme and the clock.
struct MapLook: Equatable {
  /// The region whose GeoJSON and bullets show.
  let region: String
  /// The overlays on, all offered by the region.
  let shown: Set<String>
  /// The dark theme rather than the light.
  let dark: Bool
  /// The instant the overlays draw at, in milliseconds since the epoch.
  let epochMs: Int64
  /// Bumped each hour, refetching the time-dependent sources.
  let timeVersion: Int
  /// Bumped when the pollen's wind or switched-off trees change, refetching its tiles.
  let pollenVersion: Int
  /// Bumped when the genera shown change, refetching the genus tiles.
  let genusVersion: Int
  /// The genera the tree dots show.
  let genera: Set<Int>
  /// Whether every tree dot shows, all in the canopy's mint, whatever the genera shown.
  let genusPlain: Bool
  /// Bumped when the remembered streets change, refetching the History tiles.
  var walksVersion = 0
}

/// MapLibre's map view: the bundled style with the overlays of ``MapLook``, the trip's markers,
/// the camera and the location puck.
struct MapView: UIViewRepresentable {
  let setup: MapSetup
  let look: MapLook
  let markers: TripMarkers
  /// The trip's route and its badges and station marks.
  let drawing: RouteDrawing
  let camera: CameraMove
  let showsUser: Bool
  /// Where the puck's fixes come from.
  let puck: PuckLocationManager
  /// Whether a tap on the map is handed to ``onTap``.
  let tapsArmed: Bool
  /// How far above the foot of the screen the attribution button sits, clear of the sheet.
  var attributionLift: CGFloat = 0
  /// Called with the point an armed tap landed on.
  var onTap: (LatLng) -> Void = { _ in }
  /// Called when a dragged marker is let go, with where.
  var onDrop: (PointRole, LatLng) -> Void = { _, _ in }
  /// Called when one finger starts moving the map.
  var onUserPan: () -> Void = {}
  /// Called with a card's index when its badge or faint line is tapped, and whether it was the
  /// line.
  var onChoose: (Int, Bool) -> Void = { _, _ in }
  /// Called when a marker drag starts, and when one ends without a drop.
  var onDragging: (Bool) -> Void = { _ in }
  /// Called with the center, tile zoom and visible bounds when the camera comes to rest.
  let onIdle: (LatLng, Double, Region.Bounds) -> Void

  // Centers the button under the map's round ones: their edge and half their width, less half its own.
  private static let attributionInset: CGFloat = 12 + 24 - 13

  func makeCoordinator() -> MapController { MapController(setup: setup) }

  func makeUIView(context: Context) -> MLNMapView {
    let map = MLNMapView(frame: .zero, styleURL: MapSetup.styleURL(dark: look.dark))
    map.delegate = context.coordinator
    map.logoView.isHidden = true
    map.attributionButton.tintColor = .secondaryLabel
    map.attributionButton.maximumContentSizeCategory = .large
    // The camera's center is the view's, as on the web, not shifted by the safe area.
    map.automaticallyAdjustsContentInset = false
    map.locationManager = puck
    context.coordinator.attach(to: map)
    context.coordinator.styleDark = look.dark
    context.coordinator.move(map, to: camera, animated: false)
    update(map, context.coordinator)
    return map
  }

  func updateUIView(_ map: MLNMapView, context: Context) {
    map.attributionButtonMargins = CGPoint(x: Self.attributionInset, y: 8 + attributionLift)
    context.coordinator.move(map, to: camera, animated: true)
    update(map, context.coordinator)
  }

  private func update(_ map: MLNMapView, _ controller: MapController) {
    map.showsUserLocation = showsUser
    controller.onIdle = onIdle
    controller.onTap = onTap
    controller.onDrop = onDrop
    controller.onUserPan = onUserPan
    controller.onChoose = onChoose
    controller.onDragging = onDragging
    controller.tapsArmed = tapsArmed
    controller.look = look
    controller.markers = markers
    controller.routeDrawing = drawing
    if let style = map.style {
      controller.apply(to: style)
    }
  }
}

/// The trip's markers: the start dot, and the destination and search pin teardrops.
struct TripMarkers: Equatable {
  /// The manual start.
  var start: LatLng?
  /// The destination.
  var dest: LatLng?
  /// The search pin.
  var pin: LatLng?
  /// The lens color both teardrops are drawn in.
  var color: String
}

/// Keeps the loaded style showing ``MapLook``, changing only what differs from what it last set.
@MainActor
final class MapController: NSObject, @preconcurrency MLNMapViewDelegate {
  private static let geojsonSources: Set<String> = [
    "landmarks", "art", "legacy", "subway", "subway-stations", "ferries", "historic", "sheds",
  ]
  // Sources drawn for a time, refetched each hour; pollen also when its wind changes.
  private static let timeSources: Set<String> = ["pollen", "sheds"]
  // The History layer's source, refetched when the streets remembered change.
  private static let walkSource = "walks-heat"
  private static let pyramid = "tree-cover-pyramid"
  private static let lines = "tree-cover"
  // Where the tree cover's lines take over from the pyramid, in MapLibre's zoom.
  private static let handoffStart = 12.5
  private static let handoffEnd = 13.0

  private let setup: MapSetup
  var look: MapLook?
  var markers: TripMarkers?
  var onIdle: ((LatLng, Double, Region.Bounds) -> Void)?
  var onTap: ((LatLng) -> Void)?
  var onDrop: ((PointRole, LatLng) -> Void)?
  var onUserPan: (() -> Void)?
  var onChoose: ((Int, Bool) -> Void)?
  var onDragging: ((Bool) -> Void)?
  var tapsArmed = false
  /// The trip's route and markers to draw.
  var routeDrawing = RouteDrawing.empty
  /// The theme the loaded style is in.
  var styleDark = false

  private var templates: [String: String] = [:]
  private var geojson: [String: URL] = [:]
  private var visible: [String: Bool] = [:]
  private var treeCover: (opacity: Double, linesDrawn: Bool)?
  private var linesDrawn = false
  private var bullets: String?
  private var bulletRequest = 0
  private var dotGenera: Set<Int>?
  /// The one color the tree dots are drawn in, `nil` while they take their genus's.
  private var dotColor: String?
  /// The style's own color per genus, kept while ``dotColor`` stands in for it.
  private var dotGenusColors: NSExpression?
  private weak var style: MLNStyle?
  /// The last camera move applied.
  var cameraID: UUID?
  /// The markers as last drawn, the route drawing they were drawn with, and the images the
  /// style holds.
  var drawnMarkers: TripMarkers?
  var drawnMarkerRoute: Int?
  var markerImages: Set<String> = []
  /// The route drawing the `route` source holds.
  var drawnRoute: Int?
  /// The tap and marker drag gestures.
  let gestures = MapGestures()

  init(setup: MapSetup) {
    self.setup = setup
    super.init()
    NotificationCenter.default.addObserver(
      forName: .treeCoverLinesDrawn, object: nil, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self, !self.linesDrawn else { return }
        self.linesDrawn = true
        if let style = self.style { self.apply(to: style) }
      }
    }
  }

  func mapView(_ mapView: MLNMapView, didFinishLoading style: MLNStyle) {
    self.style = style
    apply(to: style)
  }

  func mapView(_ mapView: MLNMapView, regionDidChangeAnimated animated: Bool) {
    let center = mapView.centerCoordinate
    let bounds = mapView.visibleCoordinateBounds
    onIdle?(
      LatLng(lat: center.latitude, lng: center.longitude), mapView.zoomLevel + 1,
      Region.Bounds(
        south: bounds.sw.latitude, west: bounds.sw.longitude, north: bounds.ne.latitude,
        east: bounds.ne.longitude))
  }

  func mapView(
    _ mapView: MLNMapView, regionWillChangeWith reason: MLNCameraChangeReason, animated: Bool
  ) {
    if reason.contains(.gesturePan) { onUserPan?() }
  }

  /// Brings `style` to ``look``.
  func apply(to style: MLNStyle) {
    guard let look else { return }
    self.style = style
    let loadedDark = styleDark
    if styleDark != look.dark {
      flipTheme(style, dark: look.dark)
    }
    repointTiles(style, look, loadedDark: loadedDark)
    showOverlays(style, look)
    pointGeoJSON(style, look)
    fadeTreeCover(style, look)
    drawBullets(style, look)
    filterTreeDots(style, look)
    colorTreeDots(style, look)
    drawRoute(style, routeDrawing)
    if let markers { drawMarkers(style, markers, routeDrawing) }
  }

  private func flipTheme(_ style: MLNStyle, dark: Bool) {
    for change in changes(dark).paint {
      guard let layer = style.layer(withIdentifier: change.layer) else { continue }
      layer.setValue(change.value.map(Self.expression), forKey: camelCaseProperty(change.property))
    }
    styleDark = dark
    // The theme's colors are in the bullets, so they are drawn again.
    bullets = nil
  }

  // As the web's genusFilter; no filter while every genus is on.
  private func filterTreeDots(_ style: MLNStyle, _ look: MapLook) {
    let genera = look.genusPlain ? TreeFilters.allGenera : look.genera
    guard dotGenera != genera,
      let layer = style.layer(withIdentifier: "tree-dots") as? MLNVectorStyleLayer
    else { return }
    dotGenera = genera
    layer.predicate =
      genera == TreeFilters.allGenera
      ? nil : NSPredicate(format: "genus IN %@", genera.sorted())
  }

  private func colorTreeDots(_ style: MLNStyle, _ look: MapLook) {
    let color = look.genusPlain ? plainTreeColor(dark: look.dark) : nil
    guard dotColor != color,
      let layer = style.layer(withIdentifier: "tree-dots") as? MLNCircleStyleLayer
    else { return }
    if dotColor == nil { dotGenusColors = layer.circleColor }
    dotColor = color
    layer.circleColor =
      color.map { NSExpression(forConstantValue: uiColor($0)) } ?? dotGenusColors
  }

  private func changes(_ dark: Bool) -> ThemeChanges { dark ? setup.toDark : setup.toLight }

  // Each local tiled source at its theme's template, with a version for the time-dependent ones.
  private func repointTiles(_ style: MLNStyle, _ look: MapLook, loadedDark: Bool) {
    for (id, source) in changes(look.dark).sources
    where source.template.contains(LocalTileProtocol.host) {
      var version = Self.timeSources.contains(id) ? look.timeVersion : 0
      if id == "pollen" { version = version * 1000 + look.pollenVersion }
      if id == "genus" { version = look.genusVersion }
      if id == Self.walkSource { version = look.walksVersion }
      let template = version == 0 ? source.template : "\(source.template)?v=\(version)"
      // Until something moves it, the loaded style's own template stands.
      let current = templates[id] ?? changes(loadedDark).sources[id]?.template ?? source.template
      if current != template {
        replace(style, id: id, with: source, template: template)
      }
      templates[id] = template
    }
  }

  // MapLibre can't re-point a tile source, so it goes and comes back under the same id; its
  // layers, taken out first, go back where they were with every property they had.
  private func replace(_ style: MLNStyle, id: String, with source: TiledSource, template: String) {
    guard let old = style.source(withIdentifier: id) else { return }
    let layers = style.layers
    var attached: [(layer: MLNStyleLayer, above: String?)] = []
    for (index, layer) in layers.enumerated()
    where (layer as? MLNForegroundStyleLayer)?.sourceIdentifier == id {
      attached.append((layer, index + 1 < layers.count ? layers[index + 1].identifier : nil))
    }
    for (layer, _) in attached { style.removeLayer(layer) }
    style.removeSource(old)
    let options: [MLNTileSourceOption: Any] = [
      .minimumZoomLevel: source.minZoom, .maximumZoomLevel: source.maxZoom,
      .tileSize: source.tileSize,
    ]
    let new: MLNSource =
      source.raster
      ? MLNRasterTileSource(identifier: id, tileURLTemplates: [template], options: options)
      : MLNVectorTileSource(identifier: id, tileURLTemplates: [template], options: options)
    style.addSource(new)
    // Top first, so each layer's upper neighbor is back in the style when it goes below it.
    for (layer, above) in attached.reversed() {
      if let above, let neighbor = style.layer(withIdentifier: above) {
        style.insertLayer(layer, below: neighbor)
      } else {
        style.addLayer(layer)
      }
    }
  }

  private func showOverlays(_ style: MLNStyle, _ look: MapLook) {
    var shownSources: Set<String> = []
    for overlay in look.shown {
      shownSources.formUnion(overlaySources(overlay: overlay))
    }
    for layer in style.layers {
      guard let source = (layer as? MLNForegroundStyleLayer)?.sourceIdentifier,
        setup.overlays.knows(source: source)
      else { continue }
      let on = shownSources.contains(source)
      if visible[layer.identifier] != on {
        visible[layer.identifier] = on
        layer.isVisible = on
      }
    }
  }

  private func pointGeoJSON(_ style: MLNStyle, _ look: MapLook) {
    for overlay in look.shown {
      for id in overlaySources(overlay: overlay) where Self.geojsonSources.contains(id) {
        let version = Self.timeSources.contains(id) ? "?v=\(look.timeVersion)" : ""
        let url = URL(
          string: "https://\(LocalTileProtocol.host)/geojson/\(look.region)/\(id).json\(version)")!
        if geojson[id] != url, let source = style.source(withIdentifier: id) as? MLNShapeSource {
          geojson[id] = url
          source.url = url
        }
      }
    }
  }

  // The web's tree-cover-layer: the season sets one opacity, on the lines from their zoom up and
  // on the pyramid below it; until a lines tile has drawn, the pyramid stands in at every zoom.
  private func fadeTreeCover(_ style: MLNStyle, _ look: MapLook) {
    guard look.shown.contains("treecover") else { return }
    let opacity = setup.overlays.treeCoverOpacity(region: look.region, epochMs: look.epochMs)
    guard treeCover?.opacity != opacity || treeCover?.linesDrawn != linesDrawn else { return }
    treeCover = (opacity, linesDrawn)
    if let lines = style.layer(withIdentifier: Self.lines) as? MLNLineStyleLayer {
      lines.lineOpacity = Self.ramp(from: 0, to: opacity)
    }
    if let pyramid = style.layer(withIdentifier: Self.pyramid) as? MLNRasterStyleLayer {
      pyramid.maximumZoomLevel = linesDrawn ? Float(Self.handoffEnd) : 30
      pyramid.rasterOpacity =
        linesDrawn
        ? Self.ramp(from: opacity, to: 0) : NSExpression(forConstantValue: opacity)
    }
  }

  // MapLibre's setters take a constant color as a UIColor, never as the style's CSS string.
  private static func expression(_ value: Any) -> NSExpression {
    if let color = value as? String, cssColor(color) != nil {
      NSExpression(forConstantValue: uiColor(color))
    } else {
      NSExpression(mglJSONObject: value)
    }
  }

  private static func ramp(from start: Double, to end: Double) -> NSExpression {
    NSExpression(mglJSONObject: [
      "interpolate", ["linear"], ["zoom"], handoffStart, start, handoffEnd, end,
    ])
  }

  // Every bullet image the region's stations name, drawn off the main thread, once per region
  // and theme.
  private func drawBullets(_ style: MLNStyle, _ look: MapLook) {
    let key = "\(look.region)/\(look.dark)"
    guard look.shown.contains("subway"), bullets != key else { return }
    bullets = key
    bulletRequest += 1
    let request = bulletRequest
    let overlays = setup.overlays
    let ratio = UITraitCollection.current.displayScale
    let (region, dark) = (look.region, look.dark)
    Task.detached(priority: .userInitiated) {
      let images = ((try? overlays.stationBullets(region: region, dark: dark)) ?? nil) ?? []
      let drawn = images.map { ($0.id, AppCore.drawBullets($0, ratio: ratio)) }
      await MainActor.run {
        guard request == self.bulletRequest, let style = self.style else { return }
        for (id, image) in drawn {
          style.setImage(image, forName: id)
        }
      }
    }
  }
}
