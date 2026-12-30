package cc.hafa.scenic.core

import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

private val repository = File(System.getProperty("scenic.repository"))

/** The web's lenses read from the shared fixtures: which a region offers and what each shows. */
class LensesTest {
    private val lenses = Lenses.parse(
        repository.resolve("shared/fixtures/lenses.json").readText(),
        repository.resolve("shared/fixtures/factors.json").readText(),
    )
    private val regions = Regions.parse(repository.resolve("shared/fixtures/cities.json").readText())

    private fun offered(region: String, inSeason: Boolean): List<String> =
        lenses.forRegion(regions.region(region)!!) { inSeason }.map { it.id }

    @Test
    fun aRegionOffersTheLensesItCanAnswerAndPollenOnlyInSeason() {
        assertEquals(listOf("naturalist", "rain", "historic", "streetlife", "pollen"), offered("nyc", true))
        assertEquals(listOf("naturalist", "rain", "historic", "streetlife"), offered("nyc", false))
        // No commercial layer, so no street life.
        assertEquals(listOf("naturalist", "rain", "historic", "pollen"), offered("sf", true))
        assertEquals(listOf("naturalist", "rain", "historic"), offered("stl", false))
        assertEquals("naturalist", lenses.defaultId)
    }

    @Test
    fun aLensIsCutToTheRegionsOverlays() {
        val stl = regions.region("stl")!!
        val rain = lenses.forRegion(stl) { false }.first { it.id == "rain" }
        assertEquals(listOf("treecover"), rain.overlays)
        val historic = lenses.forRegion(stl) { false }.first { it.id == "historic" }
        assertEquals(listOf("historic", "landmarks", "art"), historic.overlays)
    }

    @Test
    fun theShownLayersAreTheLensLessTheHiddenThenTheExtrasOn() {
        val nyc = regions.region("nyc")!!
        val offered = lenses.forRegion(nyc) { false }
        val historic = lenses.resolve(offered, "historic")!!
        val choice = LensChoice("historic")
            .toggleLayer("historic", "legacy")
            .toggleExtra("subway")
            .toggleExtra("walks")
        assertEquals(listOf("historic", "landmarks", "art", "subway"), lenses.shown(nyc, historic, choice))
        // Hidden layers belong to their lens; the extras follow every lens.
        val rain = lenses.resolve(offered, "rain")!!
        assertEquals(listOf("treecover", "scaffolding", "subway"), lenses.shown(nyc, rain, choice))
        assertEquals(
            listOf("historic", "legacy", "landmarks", "art"),
            lenses.shown(nyc, historic, choice.toggleLayer("historic", "legacy").toggleExtra("subway")),
        )
        assertEquals(listOf("ferries", "subway"), lenses.extrasFor(nyc))
        assertEquals(listOf("subway"), lenses.extrasFor(regions.region("stl")!!))
    }

    @Test
    fun aLensOutOfReachFallsBackToTheFirstOffered() {
        val stl = regions.region("stl")!!
        assertEquals("naturalist", lenses.resolve(lenses.forRegion(stl) { false }, "streetlife")?.id)
        assertEquals("pollen", lenses.resolve(lenses.forRegion(stl) { true }, "pollen")?.id)
    }

    @Test
    fun theSwitchesCycleInTheWebsOrderAndShowWhereARegionAnswersThem() {
        assertEquals(Toggles(Sun.NEUTRAL, Hills.ANY, ferries = true, Familiar.NEUTRAL), Toggles())
        assertEquals(Sun.SUN, Toggles().cycleSun().sun)
        val moved = Toggles().cycleSun().cycleSun().cycleHills().cycleFamiliar().flipFerries()
        assertEquals(Toggles(Sun.SHADE, Hills.SOME, ferries = false, Familiar.FAMILIAR), moved)
        val nyc = regions.region("nyc")!!
        val stl = regions.region("stl")!!
        assertEquals(true, lenses.answers(nyc, "shade"))
        assertEquals(listOf(false, true), listOf(nyc, stl).map { lenses.answers(it, "hill") })
        assertEquals(listOf(true, false), listOf(nyc, stl).map { lenses.answers(it, "ferry") })
        assertEquals(false, lenses.answers(nyc, "familiar"))
        assertEquals(true, lenses.answers(stl, "familiar", walksHere = true))
        assertEquals(Toggles(familiar = Familiar.NEW), Toggles(familiar = Familiar.NEW).priced(walksHere = true))
        assertEquals(Toggles(), Toggles(familiar = Familiar.NEW).priced(walksHere = false))
    }

    // As the web's heat.test.ts: History is offered only where this device remembers walks.
    @Test
    fun historyIsAnExtraOnlyWhereWalksAreRememberedHere() {
        val nyc = regions.region("nyc")!!
        assertEquals(listOf("ferries", "subway", "walks"), lenses.extrasFor(nyc, walksHere = true))
        assertEquals(listOf("ferries", "subway"), lenses.extrasFor(nyc, walksHere = false))
        val rain = lenses.resolve(lenses.forRegion(nyc) { false }, "rain")!!
        val choice = LensChoice("rain").toggleExtra("walks")
        assertEquals(listOf("treecover", "scaffolding", "walks"), lenses.shown(nyc, rain, choice, walksHere = true))
        assertEquals(listOf("treecover", "scaffolding"), lenses.shown(nyc, rain, choice))
    }
}
