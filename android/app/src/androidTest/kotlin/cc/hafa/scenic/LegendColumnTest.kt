package cc.hafa.scenic

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.widthIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.toPixelMap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.captureToImage
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import cc.hafa.scenic.core.cssColor
import cc.hafa.scenic.core.ffi.GenusRow
import cc.hafa.scenic.core.ffi.plainTreeColor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** The layer key and the genus key one above the other, sharing their width and columns. */
@RunWith(AndroidJUnit4::class)
class LegendColumnTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    private var trees by mutableStateOf(TreeChoice())

    private fun show(width: Dp, fontScale: Float = 1f) {
        val names = listOf("London planetree", "Maple", "Oak", "Other / unmapped")
        val genera = names.mapIndexed { id, name -> GenusRow(id.toUByte(), name, "#d92847") }
        val layers = listOf("Trees", "Subway").map { LayerKeyRow(it, "#d92847", it, strength = 1f, on = true) }
        show(width, fontScale) {
            LayerKey(layers, emptyList(), onOwn = {}, onExtra = {})
            GenusLegend(genera, dark = false, trees) { trees = it }
        }
    }

    private fun show(width: Dp, fontScale: Float, legends: @Composable () -> Unit) {
        compose.setContent {
            val density = Density(LocalDensity.current.density, fontScale)
            CompositionLocalProvider(LocalDensity provides density) {
                ScenicTheme(dark = false) {
                    Box(Modifier.widthIn(max = width)) {
                        LegendColumn(legends)
                    }
                }
            }
        }
    }

    private fun row(name: String) = compose.onNodeWithText(name).getUnclippedBoundsInRoot()

    /** How many lines `name` takes, none of them cut. */
    private fun lines(name: String): Int {
        val results = mutableListOf<TextLayoutResult>()
        val node = compose.onNodeWithText(name, useUnmergedTree = true).fetchSemanticsNode()
        assertEquals(true, node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(results))
        val layout = results.single()
        repeat(layout.lineCount) { assertFalse("$name is cut", layout.isLineEllipsized(it)) }
        return layout.lineCount
    }

    @Test
    fun bothKeysShareTheirWidthAndColumns() {
        show(319.dp)
        for ((layer, genus) in listOf("Trees" to "London planetree", "Subway" to "Maple")) {
            assertEquals(row(genus).left, row(layer).left)
            assertEquals(row(genus).right, row(layer).right)
        }
        assertEquals(1, lines("London planetree"))
        assertEquals(1, lines("Other / unmapped"))
    }

    @Test
    fun foldingTheGenusKeyMovesNoEdge() {
        show(319.dp)
        val open = row("Subway")
        val left = row("Trees").left
        compose.onNodeWithContentDescription("Genus colors").performClick()
        assertEquals(open, row("Subway"))
        val folded = compose.onNodeWithContentDescription("Genus colors").getUnclippedBoundsInRoot()
        assertEquals((open.right + LEGEND_PADDING).value, folded.right.value, 1f)
        assertEquals((left - LEGEND_PADDING).value, folded.left.value, 1f)
    }

    @Test
    fun theFoldedKeysSquareAndWordStandInTheFirstColumn() {
        show(319.dp)
        val name = compose.onNodeWithText("Trees", useUnmergedTree = true).getUnclippedBoundsInRoot().left
        compose.onNodeWithContentDescription("Genus colors").performClick()
        val word = compose.onNodeWithText("TREES", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(name.value, word.left.value, 0.5f)
        val arrow = compose.onNodeWithText("BY GENUS", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertTrue(word.right < arrow.left)
        // The square, the only thing in the row of its color.
        val key = compose.onNodeWithContentDescription("Genus colors")
        val picture = key.captureToImage().toPixelMap()
        val mint = cssColor(plainTreeColor(false))
        val square = (0 until picture.width).first { picture[it, picture.height / 2].toArgb() == mint }
        val left = key.getUnclippedBoundsInRoot().left + with(compose.density) { square.toDp() }
        assertEquals((row("Trees").left + 4.dp).value, left.value, 1f)
    }

    @Test
    fun everyLensListsItsLayersInTwoColumns() {
        val app = ApplicationProvider.getApplicationContext<ScenicApplication>()
        val lists = app.regions.cities.flatMap { region ->
            app.lenses.forRegion(region) { true }.flatMap { lens ->
                listOf(true, false).map { walks -> region to lens.overlays + app.lenses.extrasFor(region, walks) }
            }
        }
        var shown by mutableStateOf(emptyList<LayerKeyRow>())
        show(319.dp, fontScale = 1f) { LayerKey(shown, emptyList(), onOwn = {}, onExtra = {}) }
        for ((region, ids) in lists) {
            shown = ids.mapNotNull { id ->
                val entry = app.layerKeys.entry(id)
                entry?.swatch?.let { LayerKeyRow(id, it.light, entry.label(region.id), strength = 1f, on = true) }
            }
            val rows = shown.map { row(it.name) }
            for ((index, row) in rows.withIndex()) {
                val what = "${region.id}: ${shown[index].name} of ${shown.map { it.name }}"
                assertEquals(what, if (index % 2 == 0) 12f else 158f, row.left.value, 0.5f)
                assertEquals(what, 134f, (row.right - row.left).value, 0.5f)
                assertEquals(what, rows[index - index % 2].top, row.top)
            }
        }
    }

    @Test
    fun aLongNameTakesTwoLinesOnANarrowScreen() {
        show(240.dp)
        assertEquals(row("London planetree").left, row("Trees").left)
        assertEquals(row("Maple").left, row("Subway").left)
        assertEquals(2, lines("London planetree"))
    }

    @Test
    fun veryLargeTextTakesOneColumn() {
        show(319.dp, fontScale = 2f)
        assertEquals(row("London planetree").left, row("Maple").left)
        assertEquals(row("Trees").left, row("Subway").left)
        assertTrue(row("Maple").top >= row("London planetree").bottom)
        assertEquals(1, lines("London planetree"))
    }
}
