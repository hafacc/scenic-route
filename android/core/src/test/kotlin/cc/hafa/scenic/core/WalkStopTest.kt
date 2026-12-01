package cc.hafa.scenic.core

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.double
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

private val fixture = Json.parseToJsonElement(
    File(System.getProperty("scenic.repository"), "shared/fixtures/walk-stop.json").readText(),
).jsonObject

private val MOTIONS = mapOf(
    "walking" to Movement.WALKING,
    "running" to Movement.RUNNING,
    "still" to Movement.STILL,
    "vehicle" to Movement.VEHICLE,
    "cycling" to Movement.BICYCLE,
)

/** When a background walk starts and ends, by the cases the iPhone app runs too. */
class WalkStopTest {
    @Test
    fun theConstantsAreTheSharedOnes() {
        val constants = fixture.getValue("constants").jsonObject
        fun number(name: String) = constants.getValue(name).jsonPrimitive.double
        assertEquals(STILL_ENDS_MS.toDouble(), number("stillMs"))
        assertEquals(RIDE_ENDS_MS.toDouble(), number("rideMs"))
        assertEquals(QUIET_ENDS_MS.toDouble(), number("quietMs"))
        assertEquals(LONGEST_WALK_MS.toDouble(), number("longestMs"))
        assertEquals(MOVE_METERS, number("moveMeters"))
        assertEquals(SURE_METERS, number("sureAccuracyMeters"))
    }

    @Test
    fun everySharedCaseHolds() {
        for (case in fixture.getValue("cases").jsonArray.map { it.jsonObject }) {
            val name = case.getValue("name").jsonPrimitive.content
            var walk = WalkRecording()
            for ((index, event) in case.getValue("events").jsonArray.map { it.jsonObject }.withIndex()) {
                val atMs = event.getValue("atMs").jsonPrimitive.long
                walk = apply(walk, event, atMs).at(atMs)
                assertEquals(event.getValue("recording").jsonPrimitive.boolean, walk.recording, "$name, event $index")
            }
        }
    }

    // Android senses no "unknown" movement, so that reading is no event at all.
    private fun apply(walk: WalkRecording, event: JsonObject, atMs: Long): WalkRecording =
        when (val kind = event.getValue("kind").jsonPrimitive.content) {
            "start" -> walk.moved(Movement.WALKING, atMs, allowed = true, inRegion = event.flag("inRegion"))
            "motion" -> MOTIONS[event.getValue("motion").jsonPrimitive.content]
                ?.let { walk.moved(it, atMs, allowed = true, inRegion = false) }
                ?: walk
            "fix" -> walk.fixed(
                GeoPoint(event.getValue("lat").jsonPrimitive.double, event.getValue("lng").jsonPrimitive.double),
                event.getValue("accuracy").jsonPrimitive.doubleOrNull ?: Double.POSITIVE_INFINITY,
                event.flag("inRegion"),
                atMs,
            )
            "tick" -> walk
            "stop" -> WalkRecording()
            else -> error("unknown event $kind")
        }

    private fun JsonObject.flag(name: String) = getValue(name).jsonPrimitive.boolean
}
