package cc.hafa.scenic

import android.view.animation.PathInterpolator
import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

// How much smaller a page is at the end of the back gesture.
private const val BACK_SHRINK = 0.1f

// Quick at first and slower the further the finger goes.
private val DECELERATE = PathInterpolator(0f, 0f, 0f, 1f)

// How long a page takes to come and go, and the share of the width it slides.
private const val FADE_IN_MS = 200
private const val FADE_OUT_MS = 150
private const val SLIDE_MS = 300
private const val SLIDE_SHARE = 6

/** A page over the one below, or [nothing]; each slides in from the end and back out. */
@Composable
internal fun <T> Over(page: T, nothing: T, content: @Composable (T) -> Unit) {
    AnimatedContent(
        page,
        Modifier.fillMaxSize(),
        transitionSpec = {
            val change = if (targetState == nothing) {
                EnterTransition.None togetherWith
                    fadeOut(tween(FADE_OUT_MS)) + slideOutHorizontally(tween(SLIDE_MS)) { it / SLIDE_SHARE }
            } else {
                fadeIn(tween(FADE_IN_MS)) + slideInHorizontally(tween(SLIDE_MS)) { it / SLIDE_SHARE } togetherWith
                    fadeOut(tween(FADE_OUT_MS))
            }
            change using null
        },
        label = "page",
    ) { content(it) }
}

/** A full-screen page that shrinks under the back gesture, springs back when it is let go, and closes past it. */
@Composable
internal fun BackPage(onBack: () -> Unit, content: @Composable () -> Unit) {
    val pulled = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    PredictiveBackHandler { gesture ->
        try {
            gesture.collect { pulled.snapTo(DECELERATE.getInterpolation(it.progress)) }
            onBack()
        } catch (cancelled: CancellationException) {
            scope.launch { pulled.animateTo(0f) }
            throw cancelled
        }
    }
    Box(
        Modifier.fillMaxSize().graphicsLayer {
            scaleX = 1f - BACK_SHRINK * pulled.value
            scaleY = scaleX
        },
    ) { content() }
}
