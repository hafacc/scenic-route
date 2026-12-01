import Foundation
import UIKit

/// A hex color darkened by lightness at fixed saturation (the web's `shaded` in map-icons.ts),
/// the foot of a teardrop's gradient.
public func shadedHex(_ hex: String, scale: Double) -> String {
  guard let (red, green, blue, _) = cssColor(hex) else { return hex }
  let channels = [red, green, blue]
  let lightness = (channels.max()! + channels.min()!) / 2
  let darker = lightness * scale
  // Rescaling to the room the darker midpoint leaves is what holds saturation.
  let full = 1 - abs(2 * lightness - 1)
  // A gray at either end has no saturation to hold.
  let room = full == 0 ? 0 : (1 - abs(2 * darker - 1)) / full
  let digits = channels.map { channel in
    let value = min(1, max(0, darker + (channel - lightness) * room))
    return String(format: "%02x", Int((value * 255).rounded()))
  }
  return "#" + digits.joined()
}

/// The web's destination and search pin teardrop (30 by 40 points) in `hex`: a vertical gradient
/// to its ``shadedHex(_:scale:)`` at 0.8, a white 2 point outline and a white center dot.
public func drawTeardrop(hex: String, scale: CGFloat) -> UIImage {
  let format = UIGraphicsImageRendererFormat()
  format.scale = scale
  let size = CGSize(width: 30, height: 40)
  return UIGraphicsImageRenderer(size: size, format: format).image { context in
    let path = UIBezierPath()
    path.move(to: CGPoint(x: 15, y: 1))
    path.addCurve(
      to: CGPoint(x: 2, y: 14), controlPoint1: CGPoint(x: 7.82, y: 1),
      controlPoint2: CGPoint(x: 2, y: 6.82))
    path.addCurve(
      to: CGPoint(x: 15, y: 38), controlPoint1: CGPoint(x: 2, y: 23.5),
      controlPoint2: CGPoint(x: 15, y: 38))
    path.addCurve(
      to: CGPoint(x: 28, y: 14), controlPoint1: CGPoint(x: 15, y: 38),
      controlPoint2: CGPoint(x: 28, y: 23.5))
    path.addCurve(
      to: CGPoint(x: 15, y: 1), controlPoint1: CGPoint(x: 28, y: 6.82),
      controlPoint2: CGPoint(x: 22.18, y: 1))
    path.close()
    let cg = context.cgContext
    cg.saveGState()
    path.addClip()
    let colors = [uiColor(hex).cgColor, uiColor(shadedHex(hex, scale: 0.8)).cgColor] as CFArray
    if let gradient = CGGradient(
      colorsSpace: CGColorSpaceCreateDeviceRGB(), colors: colors, locations: [0, 1])
    {
      // The SVG's gradient runs over the path's bounding box, stroke excluded.
      cg.drawLinearGradient(
        gradient, start: CGPoint(x: 15, y: 1), end: CGPoint(x: 15, y: 38), options: [])
    }
    cg.restoreGState()
    UIColor.white.setStroke()
    path.lineWidth = 2
    path.stroke()
    UIColor.white.setFill()
    UIBezierPath(ovalIn: CGRect(x: 15 - 4.5, y: 14 - 4.5, width: 9, height: 9)).fill()
  }
}

/// The map center that puts `point` midway down the part of the map above a sheet `bottomInset`
/// points tall, at MapLibre zoom `zoom` (512 point tiles).
public func center(showing point: LatLng, zoom: Double, bottomInset: Double) -> LatLng {
  let worldSize = 512 * pow(2, zoom)
  let sinLat = sin(point.lat * .pi / 180)
  let mercatorY = 0.5 - log((1 + sinLat) / (1 - sinLat)) / (4 * .pi)
  let shifted = mercatorY + bottomInset / 2 / worldSize
  let lat = atan(sinh(.pi * (1 - 2 * shifted))) * 180 / .pi
  return LatLng(lat: lat, lng: point.lng)
}

/// The web's mark for a change between two stations of a complex (16 points): a slate dot in a
/// white 2 point ring, with two opposed white arrows.
public func drawChangeMark(scale: CGFloat) -> UIImage {
  let format = UIGraphicsImageRendererFormat()
  format.scale = scale
  return UIGraphicsImageRenderer(size: CGSize(width: 16, height: 16), format: format).image {
    context in
    UIColor.white.setFill()
    UIBezierPath(ovalIn: CGRect(x: 0, y: 0, width: 16, height: 16)).fill()
    uiColor("#334155").setFill()
    UIBezierPath(ovalIn: CGRect(x: 2, y: 2, width: 12, height: 12)).fill()
    // The web's 16 unit arrows drawn 10 points wide, centered.
    let cg = context.cgContext
    cg.translateBy(x: 3, y: 3)
    cg.scaleBy(x: 10.0 / 16, y: 10.0 / 16)
    let arrows = UIBezierPath()
    for (from, to) in [((2.0, 5.0), (12.0, 5.0)), ((14.0, 11.0), (4.0, 11.0))] {
      arrows.move(to: CGPoint(x: from.0, y: from.1))
      arrows.addLine(to: CGPoint(x: to.0, y: to.1))
    }
    for points in [[(9.0, 2.0), (12.0, 5.0), (9.0, 8.0)], [(7.0, 8.0), (4.0, 11.0), (7.0, 14.0)]] {
      arrows.move(to: CGPoint(x: points[0].0, y: points[0].1))
      for point in points.dropFirst() { arrows.addLine(to: CGPoint(x: point.0, y: point.1)) }
    }
    arrows.lineWidth = 1.8
    arrows.lineCapStyle = .round
    arrows.lineJoinStyle = .round
    UIColor.white.setStroke()
    arrows.stroke()
  }
}
