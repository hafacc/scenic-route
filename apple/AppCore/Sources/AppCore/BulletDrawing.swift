import UIKit

/// Draws a block of subway route bullets as ``BulletImage`` describes, at a screen's pixel ratio.
public func drawBullets(_ image: BulletImage, ratio: CGFloat) -> UIImage {
  let format = UIGraphicsImageRendererFormat()
  format.scale = ratio
  format.opaque = false
  // Whole pixels, as the web's canvas: ceil(size * ratio) / ratio points.
  let size = CGSize(
    width: (image.width * ratio).rounded(.up) / ratio,
    height: (image.height * ratio).rounded(.up) / ratio)
  let center = CGPoint(x: size.width / 2, y: size.height / 2)
  let radius = bulletDiameterPx() / 2
  return UIGraphicsImageRenderer(size: size, format: format).image { rendered in
    let context = rendered.cgContext
    for bullet in image.bullets {
      let middle = CGPoint(x: center.x + bullet.x, y: center.y + bullet.y)
      let outline = UIBezierPath()
      if bullet.diamond {
        outline.move(to: CGPoint(x: middle.x, y: middle.y - radius))
        outline.addLine(to: CGPoint(x: middle.x + radius, y: middle.y))
        outline.addLine(to: CGPoint(x: middle.x, y: middle.y + radius))
        outline.addLine(to: CGPoint(x: middle.x - radius, y: middle.y))
        outline.close()
      } else {
        outline.addArc(
          withCenter: middle, radius: radius, startAngle: 0, endAngle: 2 * .pi, clockwise: true)
      }
      uiColor(bullet.fill).setFill()
      outline.fill()
      UIColor.white.setStroke()
      outline.lineWidth = bulletOutlinePx()
      outline.stroke()
      guard let label = bullet.label else { continue }
      let font = UIFont.systemFont(ofSize: label.size, weight: fontWeight(bulletFontWeight()))
      let text = NSAttributedString(
        string: label.text, attributes: [.font: font, .foregroundColor: uiColor(label.color)])
      let measured = text.size()
      let squeeze = measured.width > label.room ? label.room / measured.width : 1
      context.saveGState()
      context.translateBy(x: middle.x, y: middle.y)
      context.scaleBy(x: squeeze, y: 1)
      // The canvas's "middle" baseline: the baseline sits half the ascent and descent below 0.
      let baseline = (font.ascender + font.descender) / 2
      text.draw(at: CGPoint(x: -measured.width / 2, y: baseline - font.ascender))
      context.restoreGState()
    }
  }
}

private func fontWeight(_ weight: UInt16) -> UIFont.Weight {
  switch weight {
  case ..<350: .regular
  case ..<550: .medium
  case ..<650: .semibold
  case ..<750: .bold
  default: .heavy
  }
}

/// A CSS color (see ``cssColor(_:)``) as a UIColor, black where unreadable.
public func uiColor(_ css: String) -> UIColor {
  guard let (red, green, blue, alpha) = cssColor(css) else { return .black }
  return UIColor(red: red, green: green, blue: blue, alpha: alpha)
}
