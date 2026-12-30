package cc.hafa.scenic

import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Typeface
import android.util.DisplayMetrics
import androidx.core.graphics.createBitmap
import androidx.core.graphics.toColorInt
import androidx.core.graphics.withSave
import cc.hafa.scenic.core.ffi.Bullet
import cc.hafa.scenic.core.ffi.BulletImage
import cc.hafa.scenic.core.ffi.bulletDiameterPx
import cc.hafa.scenic.core.ffi.bulletFontWeight
import cc.hafa.scenic.core.ffi.bulletOutlinePx
import kotlin.math.ceil

private const val WHITE = "#ffffff"

/**
 * Draws a station's block of route bullets as `web/src/map/stations.ts` does, by the rules in
 * [BulletImage]'s doc comment, at `ratio` screen pixels per px.
 */
fun drawBullets(image: BulletImage, ratio: Float): Bitmap {
    val bitmap = createBitmap(
        ceil(image.width * ratio).toInt().coerceAtLeast(1),
        ceil(image.height * ratio).toInt().coerceAtLeast(1),
    )
    // MapLibre reads the pixel ratio off the bitmap's density.
    bitmap.density = (ratio * DisplayMetrics.DENSITY_DEFAULT).toInt()
    val canvas = Canvas(bitmap)
    canvas.scale(ratio, ratio)
    val centerX = bitmap.width / 2f / ratio
    val centerY = bitmap.height / 2f / ratio
    val radius = (bulletDiameterPx() / 2).toFloat()
    val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }
    val outline = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = bulletOutlinePx().toFloat()
        color = WHITE.toColorInt()
    }
    val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = Typeface.create(Typeface.SANS_SERIF, bulletFontWeight().toInt(), false)
        textAlign = Paint.Align.CENTER
    }
    for (bullet in image.bullets) {
        val pixelX = centerX + bullet.x.toFloat()
        val pixelY = centerY + bullet.y.toFloat()
        val outlinePath = outline(bullet, pixelX, pixelY, radius)
        fill.color = bullet.fill.toColorInt()
        canvas.drawPath(outlinePath, fill)
        canvas.drawPath(outlinePath, outline)
        val label = bullet.label ?: continue
        text.color = label.color.toColorInt()
        text.textSize = label.size.toFloat()
        val width = text.measureText(label.text)
        val metrics = text.fontMetrics
        // The canvas's "middle" baseline: the em box centered on the bullet.
        val baseline = pixelY - (metrics.ascent + metrics.descent) / 2
        canvas.withSave {
            if (width > label.room) scale((label.room / width).toFloat(), 1f, pixelX, pixelY)
            drawText(label.text, pixelX, baseline, text)
        }
    }
    return bitmap
}

private fun outline(bullet: Bullet, pixelX: Float, pixelY: Float, radius: Float): Path =
    Path().apply {
        if (bullet.diamond) {
            moveTo(pixelX, pixelY - radius)
            lineTo(pixelX + radius, pixelY)
            lineTo(pixelX, pixelY + radius)
            lineTo(pixelX - radius, pixelY)
            close()
        } else {
            addCircle(pixelX, pixelY, radius, Path.Direction.CW)
        }
    }
