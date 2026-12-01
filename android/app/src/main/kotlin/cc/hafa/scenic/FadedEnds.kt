package cc.hafa.scenic

import androidx.compose.foundation.ScrollState
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Paint
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.withSaveLayer
import androidx.compose.ui.unit.dp

private val FADE_WIDTH = 16.dp
private val FADE_HEIGHT = 24.dp

// Room beside a vertical scroller for its cards' shadows, which a layer the scroller's own width would cut.
private val SHADOW_ROOM = 16.dp

/** Fades a scroller's content into each end it can still scroll toward. */
internal fun Modifier.fadedEnds(scroll: ScrollState, orientation: Orientation = Orientation.Horizontal): Modifier =
    drawWithContent {
        if (!scroll.canScrollBackward && !scroll.canScrollForward) {
            drawContent()
            return@drawWithContent
        }
        val vertical = orientation == Orientation.Vertical
        val room = if (vertical) SHADOW_ROOM.toPx() else 0f
        val layer = Rect(-room, 0f, size.width + room, size.height)
        val fade = if (vertical) FADE_HEIGHT.toPx() else FADE_WIDTH.toPx()
        val length = if (vertical) size.height else size.width
        fun brush(colors: List<Color>, start: Float) =
            if (vertical) {
                Brush.verticalGradient(colors, start, start + fade)
            } else {
                Brush.horizontalGradient(colors, start, start + fade)
            }
        drawIntoCanvas { canvas ->
            canvas.withSaveLayer(layer, Paint()) {
                drawContent()
                if (scroll.canScrollBackward) {
                    val brush = brush(listOf(Color.Transparent, Color.Black), start = 0f)
                    drawRect(brush, layer.topLeft, layer.size, blendMode = BlendMode.DstIn)
                }
                if (scroll.canScrollForward) {
                    val brush = brush(listOf(Color.Black, Color.Transparent), start = length - fade)
                    drawRect(brush, layer.topLeft, layer.size, blendMode = BlendMode.DstIn)
                }
            }
        }
    }
