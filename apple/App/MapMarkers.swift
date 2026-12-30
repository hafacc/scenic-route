import AppCore
import MapLibre
import UIKit

extension MapController {
  /// The app-made source every trip marker is a feature of, above the route's layers.
  static let markerSource = "trip-markers"
  /// The source the shared style draws the route from.
  static let routeSource = "route"
  private static let startLayer = "trip-start"
  private static let teardropLayer = "trip-teardrops"
  private static let faintBadges = "trip-badges-faint"
  private static let badges = "trip-badges"
  private static let changeImage = "change"
  /// The layers a press may grab a marker on.
  static let draggableLayers: Set<String> = [startLayer, teardropLayer]
  /// The layers a tap chooses a card on: its badge, or its faint line.
  static let choosingLayers: Set<String> = [
    faintBadges, faintBadges + "-label", badges, badges + "-label", "route-hit",
  ]

  /// Wires the tap and drag gestures into `map`.
  func attach(to map: MLNMapView) {
    gestures.attach(to: map, controller: self)
  }

  /// Moves the camera, once per ``CameraMove``: a cut, an ease over its duration, or a frame
  /// around a route.
  func move(_ map: MLNMapView, to camera: CameraMove, animated: Bool) {
    guard cameraID != camera.id else { return }
    cameraID = camera.id
    if let bounds = camera.fit {
      frame(map, bounds, bottomInset: camera.bottomInset, animated: animated)
      return
    }
    let zoom = camera.tileZoom.map { mapZoom(tileZoom: $0) } ?? map.zoomLevel
    let point =
      camera.bottomInset > 0
      ? AppCore.center(showing: camera.center, zoom: zoom, bottomInset: camera.bottomInset)
      : camera.center
    let center = CLLocationCoordinate2D(latitude: point.lat, longitude: point.lng)
    if animated, camera.duration > 0 {
      let altitude = MLNAltitudeForZoomLevel(zoom, 0, point.lat, map.bounds.size)
      let target = MLNMapCamera(
        lookingAtCenter: center, altitude: altitude, pitch: 0, heading: map.direction)
      map.setCamera(
        target, withDuration: camera.duration,
        animationTimingFunction: CAMediaTimingFunction(name: .easeInEaseOut))
    } else {
      map.setCenter(center, zoomLevel: zoom, animated: false)
    }
  }

  // The web's frame: 64 points at the sides, 96 above (below the status bar) and 96 above the
  // sheet; a cut when the camera would cross more than 120 km, which draws the route over water.
  private func frame(
    _ map: MLNMapView, _ bounds: RegionBounds, bottomInset: Double, animated: Bool
  ) {
    let box = MLNCoordinateBounds(
      sw: CLLocationCoordinate2D(latitude: bounds.south, longitude: bounds.west),
      ne: CLLocationCoordinate2D(latitude: bounds.north, longitude: bounds.east))
    let padding = UIEdgeInsets(
      top: 96 + map.safeAreaInsets.top, left: 64, bottom: 96 + bottomInset, right: 64)
    let target = map.cameraThatFitsCoordinateBounds(box, edgePadding: padding)
    let middle = LatLng(
      lat: (bounds.south + bounds.north) / 2, lng: (bounds.west + bounds.east) / 2)
    let here = LatLng(lat: map.centerCoordinate.latitude, lng: map.centerCoordinate.longitude)
    let far = metersBetween(middle, here) > 120_000
    map.setCamera(
      target, withDuration: animated && !far ? 0.5 : 0,
      animationTimingFunction: CAMediaTimingFunction(name: .easeInEaseOut))
  }

  /// Fills the shared style's `route` source.
  func drawRoute(_ style: MLNStyle, _ drawing: RouteDrawing) {
    guard drawnRoute != drawing.id,
      let source = style.source(withIdentifier: Self.routeSource) as? MLNShapeSource
    else { return }
    drawnRoute = drawing.id
    source.shape = try? MLNShape(data: drawing.route, encoding: String.Encoding.utf8.rawValue)
  }

  /// Draws `markers` and the trip's badges and station marks, with a marker being dragged at
  /// the finger.
  func drawMarkers(_ style: MLNStyle, _ markers: TripMarkers, _ drawing: RouteDrawing) {
    var shown = markers
    if let (end, point) = gestures.dragged {
      switch end {
      case .start: shown.start = point
      case .dest: shown.dest = point
      case .pin: shown.pin = point
      }
    }
    guard drawnMarkers != shown || drawnMarkerRoute != drawing.id else { return }
    drawnMarkers = shown
    drawnMarkerRoute = drawing.id
    let image = "dest-\(shown.color.dropFirst())"
    let scale = UITraitCollection.current.displayScale
    if !markerImages.contains(image) {
      markerImages.insert(image)
      style.setImage(drawTeardrop(hex: shown.color, scale: scale), forName: image)
    }
    if !markerImages.contains(Self.changeImage) {
      markerImages.insert(Self.changeImage)
      style.setImage(drawChangeMark(scale: scale), forName: Self.changeImage)
    }
    var features: [MLNShape & MLNFeature] = []
    if let trip = try? MLNShape(data: drawing.markers, encoding: String.Encoding.utf8.rawValue)
      as? MLNShapeCollectionFeature
    {
      features = trip.shapes
    }
    for (end, point) in [(PointRole.start, shown.start), (.pin, shown.pin), (.dest, shown.dest)] {
      guard let point else { continue }
      let feature = MLNPointFeature()
      feature.coordinate = CLLocationCoordinate2D(latitude: point.lat, longitude: point.lng)
      feature.attributes = ["kind": end.rawValue, "image": image]
      features.append(feature)
    }
    // A feature collection, not a plain shape collection, which would drop the properties.
    let shape = MLNShapeCollectionFeature(shapes: features)
    if let source = style.source(withIdentifier: Self.markerSource) as? MLNShapeSource {
      source.shape = shape
    } else {
      addMarkerLayers(style, shape)
    }
  }

  // Bottom to top as the web stacks its markers: the faint badges, station dots, change marks,
  // the highlighted badge, the start dot, the teardrops; the puck, a view, stays above all.
  private func addMarkerLayers(_ style: MLNStyle, _ shape: MLNShape) {
    let source = MLNShapeSource(identifier: Self.markerSource, shape: shape)
    style.addSource(source)
    addBadges(style, source, id: Self.faintBadges, predicate: "opacity < 1")
    let stations = MLNCircleStyleLayer(identifier: "trip-stations", source: source)
    stations.predicate = NSPredicate(format: "kind == 'station'")
    stations.circleRadius = NSExpression(forConstantValue: 4)
    stations.circleColor = NSExpression(forConstantValue: UIColor.white)
    stations.circleStrokeWidth = NSExpression(forConstantValue: 2)
    stations.circleStrokeColor = NSExpression(mglJSONObject: ["to-color", ["get", "color"]])
    style.addLayer(stations)
    let changes = MLNSymbolStyleLayer(identifier: "trip-changes", source: source)
    changes.predicate = NSPredicate(format: "kind == 'change'")
    changes.iconImageName = NSExpression(forConstantValue: Self.changeImage)
    changes.iconAllowsOverlap = NSExpression(forConstantValue: true)
    changes.iconIgnoresPlacement = NSExpression(forConstantValue: true)
    style.addLayer(changes)
    addBadges(style, source, id: Self.badges, predicate: "opacity >= 1")
    let start = MLNCircleStyleLayer(identifier: Self.startLayer, source: source)
    start.predicate = NSPredicate(format: "kind == 'start'")
    start.circleRadius = NSExpression(forConstantValue: 6)
    start.circleColor = NSExpression(forConstantValue: uiColor("#10b981"))
    start.circleStrokeWidth = NSExpression(forConstantValue: 2)
    start.circleStrokeColor = NSExpression(forConstantValue: UIColor.white)
    style.addLayer(start)
    let teardrops = MLNSymbolStyleLayer(identifier: Self.teardropLayer, source: source)
    teardrops.predicate = NSPredicate(format: "kind == 'dest' OR kind == 'pin'")
    teardrops.iconImageName = NSExpression(forKeyPath: "image")
    teardrops.iconAnchor = NSExpression(forConstantValue: "bottom")
    // The web anchors the 40 point image 39 points down, at its tip.
    teardrops.iconOffset = NSExpression(forConstantValue: NSValue(cgVector: CGVector(dx: 0, dy: 1)))
    teardrops.iconAllowsOverlap = NSExpression(forConstantValue: true)
    teardrops.iconIgnoresPlacement = NSExpression(forConstantValue: true)
    style.addLayer(teardrops)
  }

  // A card's number badge: 22 points across with its 2 point white ring, as the web's, and its
  // digit in white.
  private func addBadges(_ style: MLNStyle, _ source: MLNSource, id: String, predicate: String) {
    let filter = NSPredicate(format: "kind == 'badge' AND \(predicate)")
    let circles = MLNCircleStyleLayer(identifier: id, source: source)
    circles.predicate = filter
    circles.circleRadius = NSExpression(forConstantValue: 9)
    circles.circleColor = NSExpression(mglJSONObject: ["to-color", ["get", "color"]])
    circles.circleStrokeWidth = NSExpression(forConstantValue: 2)
    circles.circleStrokeColor = NSExpression(forConstantValue: UIColor.white)
    circles.circleOpacity = NSExpression(forKeyPath: "opacity")
    circles.circleStrokeOpacity = NSExpression(forKeyPath: "opacity")
    style.addLayer(circles)
    let digits = MLNSymbolStyleLayer(identifier: id + "-label", source: source)
    digits.predicate = filter
    digits.text = NSExpression(forKeyPath: "label")
    digits.textFontNames = NSExpression(forConstantValue: ["Noto Sans Medium"])
    digits.textFontSize = NSExpression(forConstantValue: 12)
    digits.textColor = NSExpression(forConstantValue: UIColor.white)
    digits.textOpacity = NSExpression(forKeyPath: "opacity")
    digits.textAllowsOverlap = NSExpression(forConstantValue: true)
    digits.textIgnoresPlacement = NSExpression(forConstantValue: true)
    style.addLayer(digits)
  }

  /// Redraws the markers after a drag moved one.
  func redrawMarkers(on map: MLNMapView) {
    if let style = map.style, let markers { drawMarkers(style, markers, routeDrawing) }
  }
}

/// The map's own gestures: an armed tap, and dragging the start, destination or search pin.
///
/// A press that begins on one of those markers starts a drag, and the map's pan waits for it to
/// fail, so the map stays still under the finger. Within 80 points of a screen edge the map pans
/// 10 points a frame (`C/map/marker.svelte`). Nothing is routed until the drop.
@MainActor
final class MapGestures: NSObject, UIGestureRecognizerDelegate {
  private static let grabRadius: CGFloat = 22
  private static let edge: CGFloat = 80
  private static let edgeStep: CGFloat = 10

  /// The marker being dragged and where it is now.
  private(set) var dragged: (PointRole, LatLng)?

  private weak var map: MLNMapView?
  private weak var controller: MapController?
  private var grabbed: PointRole?
  // From the finger to the marker's anchor, so the marker doesn't jump to the finger.
  private var grabOffset = CGPoint.zero
  private var finger = CGPoint.zero
  private var edgeTimer: CADisplayLink?

  /// Adds the tap and the drag to `map`.
  func attach(to map: MLNMapView, controller: MapController) {
    self.map = map
    self.controller = controller
    let drag = UIPanGestureRecognizer(target: self, action: #selector(dragged(_:)))
    drag.maximumNumberOfTouches = 1
    drag.delegate = self
    let tap = UITapGestureRecognizer(target: self, action: #selector(tapped(_:)))
    for recognizer in map.gestureRecognizers ?? [] {
      if recognizer is UIPanGestureRecognizer {
        recognizer.require(toFail: drag)
      }
      if let other = recognizer as? UITapGestureRecognizer, other.numberOfTapsRequired == 2 {
        tap.require(toFail: other)
      }
    }
    map.addGestureRecognizer(drag)
    map.addGestureRecognizer(tap)
  }

  @objc private func tapped(_ recognizer: UITapGestureRecognizer) {
    guard let map, let controller else { return }
    let point = recognizer.location(in: map)
    if controller.tapsArmed {
      let coordinate = map.convert(point, toCoordinateFrom: map)
      controller.onTap?(LatLng(lat: coordinate.latitude, lng: coordinate.longitude))
    } else if let (index, line) = card(at: point, on: map) {
      controller.onChoose?(index, line)
    }
  }

  // The card whose badge or faint line is under a tap, a badge first; whether it was the line.
  private func card(at point: CGPoint, on map: MLNMapView) -> (Int, Bool)? {
    let area = CGRect(x: point.x - 4, y: point.y - 4, width: 8, height: 8)
    let features = map.visibleFeatures(
      in: area, styleLayerIdentifiers: MapController.choosingLayers)
    let badge = features.first { $0.attribute(forKey: "kind") as? String == "badge" }
    let hit = features.first { $0.attribute(forKey: "kind") as? String == "hit" }
    if let label = badge?.attribute(forKey: "label") as? String, let number = Int(label) {
      return (number - 1, false)
    } else if let index = (hit?.attribute(forKey: "index") as? NSNumber)?.intValue, index >= 0 {
      return (index, true)
    } else {
      return nil
    }
  }

  func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
    guard let map else { return false }
    let point = recognizer.location(in: map)
    let radius = Self.grabRadius
    let area = CGRect(
      x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2)
    let features = map.visibleFeatures(
      in: area, styleLayerIdentifiers: MapController.draggableLayers)
    // The nearest marker's anchor wins when two are within reach.
    let hits = features.compactMap { feature -> (PointRole, CGPoint)? in
      guard let kind = feature.attribute(forKey: "kind") as? String,
        let end = PointRole(rawValue: kind)
      else { return nil }
      return (end, map.convert(feature.coordinate, toPointTo: map))
    }
    guard
      let (end, anchor) = hits.min(by: {
        hypot($0.1.x - point.x, $0.1.y - point.y) < hypot($1.1.x - point.x, $1.1.y - point.y)
      })
    else { return false }
    grabbed = end
    grabOffset = CGPoint(x: anchor.x - point.x, y: anchor.y - point.y)
    return true
  }

  @objc private func dragged(_ recognizer: UIPanGestureRecognizer) {
    guard let map, let end = grabbed else { return }
    finger = recognizer.location(in: map)
    switch recognizer.state {
    case .began:
      controller?.onUserPan?()
      controller?.onDragging?(true)
      follow(end, on: map)
      let link = CADisplayLink(target: self, selector: #selector(edgePan))
      link.add(to: .main, forMode: .common)
      edgeTimer = link
    case .changed:
      follow(end, on: map)
    case .ended:
      stop()
      let point = coordinate(on: map)
      dragged = nil
      grabbed = nil
      controller?.onDrop?(end, point)
    default:
      stop()
      dragged = nil
      grabbed = nil
      controller?.onDragging?(false)
      controller?.redrawMarkers(on: map)
    }
  }

  private func stop() {
    edgeTimer?.invalidate()
    edgeTimer = nil
  }

  private func coordinate(on map: MLNMapView) -> LatLng {
    let anchor = CGPoint(x: finger.x + grabOffset.x, y: finger.y + grabOffset.y)
    let coordinate = map.convert(anchor, toCoordinateFrom: map)
    return LatLng(lat: coordinate.latitude, lng: coordinate.longitude)
  }

  private func follow(_ end: PointRole, on map: MLNMapView) {
    dragged = (end, coordinate(on: map))
    controller?.redrawMarkers(on: map)
  }

  @objc private func edgePan() {
    guard let map, let end = grabbed else { return }
    let size = map.bounds.size
    var step = CGVector.zero
    if finger.x < Self.edge { step.dx = -Self.edgeStep }
    if finger.x > size.width - Self.edge { step.dx = Self.edgeStep }
    if finger.y < Self.edge { step.dy = -Self.edgeStep }
    if finger.y > size.height - Self.edge { step.dy = Self.edgeStep }
    guard step != .zero else { return }
    let middle = CGPoint(x: size.width / 2 + step.dx, y: size.height / 2 + step.dy)
    map.setCenter(map.convert(middle, toCoordinateFrom: map), animated: false)
    follow(end, on: map)
  }
}
