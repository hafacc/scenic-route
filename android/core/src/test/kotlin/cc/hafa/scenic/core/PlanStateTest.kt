package cc.hafa.scenic.core

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNotEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertSame
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

private typealias State = PlanState<String, String>

// The cases of web/src/lenses/plan-state.test.ts, and the re-plan triggers of design 2.6.
class PlanStateTest {
    private val noon = 1_776_787_200_000L

    private fun State.started(id: Long) = reduce(PlanAction.Started(id))

    private fun State.landed(id: Long) = reduce(PlanAction.Landed(id, "plan $id"))

    @Test
    fun aSweepInFlightHoldsThePlanAlreadyOnScreen() {
        val next = State().started(1).landed(1).started(2)
        assertEquals(1L, next.landed?.id)
        assertEquals(2L, next.pending?.id)
        assertTrue(next.replanning)
    }

    @Test
    fun landingClearsTheFlagItSet() {
        val next = State().started(1).landed(1)
        assertNull(next.pending)
        assertEquals(1L, next.landed?.id)
        assertFalse(next.replanning)
    }

    @Test
    fun aSweepThatAnswersWithNothingClearsTheFlag() {
        assertNull(State().started(1).reduce(PlanAction.Failed(1)).pending)
    }

    // The web's reducer on a failed re-plan: the plan on screen stays, to be drawn under the error.
    @Test
    fun aFailedReplanKeepsThePlanThatLanded() {
        val failed = State().started(1).landed(1).started(2).reduce(PlanAction.Failed(2))
        assertNull(failed.pending)
        assertEquals(1L, failed.landed?.id)
        assertFalse(failed.replanning)
    }

    @Test
    fun aStaleSweepLeavesTheNewerOnesFlagAlone() {
        val newer = State().started(1).started(2)
        assertEquals(2L, newer.reduce(PlanAction.Failed(1)).pending?.id)
        val stale = newer.landed(1)
        assertEquals(2L, stale.pending?.id)
        assertNull(stale.landed)
    }

    @Test
    fun aSweepThatLandsAfterTheCardClosedDrawsNothing() {
        val closed = State().started(1).reduce(PlanAction.Cleared)
        assertSame(closed, closed.landed(1))
    }

    @Test
    fun onlyTheRunningSweepsOwnPreviewIsDrawn() {
        val running = State().started(2)
        assertNull(running.reduce(PlanAction.Previewed(1, "old")).pending?.preview)
        assertEquals("new", running.reduce(PlanAction.Previewed(2, "new")).preview)
        // Once cards are up the preview stands in for nothing.
        assertNull(State().started(1).landed(1).started(2).reduce(PlanAction.Previewed(2, "new")).preview)
    }

    @Test
    fun aLandingPlanLeavesTheHeldDepartureAlone() {
        val running = State().reduce(PlanAction.Captured(noon)).started(1)
        val done = running.landed(1)
        assertEquals(noon, running.capturedAt)
        assertEquals(noon, done.capturedAt)
    }

    @Test
    fun askingAgainKeepsTheCardsUpWhileTheNewTimeIsPlanned() {
        val landed = State().reduce(PlanAction.Captured(noon)).started(1).landed(1)
        val again = landed.reduce(PlanAction.Captured(noon + 90 * 60_000)).started(2)
        assertEquals(noon + 90 * 60_000, again.capturedAt)
        assertEquals(1L, again.landed?.id)
    }

    @Test
    fun twoAsksInTheSameMinuteDepartAlike() {
        assertEquals(planMinute(noon), planMinute(noon + 5_000))
        assertNotEquals(planMinute(noon), planMinute(noon + 60_000))
        assertEquals(noon, planMinute(noon + 59_999))
    }

    @Test
    fun closingDirectionsDropsBothAndTheDepartureTime() {
        val both = State().reduce(PlanAction.Captured(noon)).started(1).landed(1).started(2)
        assertEquals(State(), both.reduce(PlanAction.Cleared))
    }

    @Test
    fun anOutOfRangeCardIsDropped() {
        assertEquals(2, clampSelection(2, 3))
        assertNull(clampSelection(3, 3))
        assertNull(clampSelection(-1, 3))
        assertNull(clampSelection(null, 3))
    }

    private val start = GeoPoint(40.7359, -73.9911)
    private val dest = GeoPoint(40.742, -73.98)

    @Suppress("LongParameterList") // one per thing an ask holds
    private fun ask(
        lens: String = "naturalist",
        toggles: Toggles = Toggles(),
        pricesPollen: Boolean = false,
        pollenOff: Set<String> = emptySet(),
        wind: Int = 0,
        serial: Int = 0,
        to: GeoPoint = dest,
    ) = PlanAsk.of(start to to, lens, toggles, pricesPollen, pollenOff, wind, serial)

    @Test
    fun noAskWithoutBothEnds() {
        assertNull(PlanAsk.of(null, "naturalist", Toggles(), false, emptySet(), 0, 0))
    }

    @Test
    fun theTreesAndTheWindAskAgainOnlyForALensPricingPollen() {
        assertEquals(ask(), ask(pollenOff = setOf("oak"), wind = 3))
        assertNotEquals(ask(lens = "pollen", pricesPollen = true), ask(lens = "pollen", pricesPollen = true, wind = 1))
        assertNotEquals(
            ask(lens = "pollen", pricesPollen = true),
            ask(lens = "pollen", pricesPollen = true, pollenOff = setOf("oak")),
        )
    }

    @Test
    fun backAndADropAskAgainWithNothingElseChanged() {
        assertNotEquals(ask(), ask(serial = 1))
    }

    @Test
    fun aLensASwitchOrAMovedEndClearsTheChosenCard() {
        assertTrue(clearsChoice(ask(), ask(lens = "rain")))
        assertTrue(clearsChoice(ask(), ask(toggles = Toggles(sun = Sun.SHADE))))
        assertTrue(clearsChoice(ask(), ask(to = GeoPoint(40.75, -73.98))))
        assertTrue(clearsChoice(ask(), null))
    }

    @Test
    fun theFirstAskAndAskingAgainKeepTheChosenCard() {
        // A link's card survives its ends arriving.
        assertFalse(clearsChoice(null, ask()))
        assertFalse(clearsChoice(ask(), ask(serial = 1)))
        val pollen = checkNotNull(ask(lens = "pollen", pricesPollen = true))
        assertFalse(clearsChoice(pollen, pollen.copy(wind = 2)))
    }

    @Test
    fun onlyAGoneDestinationClearsThePlan() {
        val landed = ask()
        assertEquals(PlanStep.CLEAR, planStep(landed, null, hasDest = false))
        // The start vanished (no fix) or an end left the region: the cards stay.
        assertEquals(PlanStep.KEEP, planStep(landed, null, hasDest = true))
        assertEquals(PlanStep.KEEP, planStep(landed, landed, hasDest = true))
        assertEquals(PlanStep.ASK, planStep(landed, ask(serial = 1), hasDest = true))
        assertEquals(PlanStep.ASK, planStep(null, landed, hasDest = true))
    }

    @Test
    fun theTreesAndTheWindReplanAtTheSameDeparture() {
        val pollen = checkNotNull(ask(lens = "pollen", pricesPollen = true))
        assertFalse(recaptures(pollen, pollen.copy(wind = 1)))
        assertFalse(recaptures(pollen, pollen.copy(pollenOff = setOf("oak"))))
        assertTrue(recaptures(pollen, pollen.copy(serial = 1)))
        assertTrue(recaptures(pollen, pollen.copy(lens = "rain")))
        assertTrue(recaptures(null, pollen))
    }

    @Test
    fun aForecastReplansOnlyWhenTheRoutesWindsChange() {
        var forecast = listOf<Double?>(null, null, null)
        val winds = RoutedWinds<List<Double?>>()
        assertFalse(winds.planned(forecast) { forecast })
        // Another point's forecast landed.
        assertFalse(winds.landed())
        forecast = listOf(4.0, 5.0, null)
        assertTrue(winds.landed())
        assertFalse(winds.landed())
        // A forecast landed while the plan ran, after it read its winds.
        assertTrue(winds.planned(listOf(1.0, 1.0, 1.0)) { forecast })
        // A plan that prices no pollen reads no winds.
        assertFalse(winds.planned(emptyList(), null))
        forecast = listOf(1.0, 1.0, 1.0)
        assertFalse(winds.landed())
        winds.forget()
        assertFalse(winds.landed())
    }

    @Test
    fun aDestinationIsFramedOnceUntilItIsCleared() {
        val framing = DestFraming(null)
        assertTrue(framing.frames(dest))
        assertFalse(framing.frames(dest))
        framing.clear()
        assertTrue(framing.frames(dest))
        framing.hold(start)
        assertFalse(framing.frames(start))
    }

    @Test
    fun aLinksOwnCameraFramesItsDestinationUntilItIsCleared() {
        val framing = DestFraming(dest)
        assertFalse(framing.frames(dest))
        framing.clear()
        assertTrue(framing.frames(dest))
    }
}
