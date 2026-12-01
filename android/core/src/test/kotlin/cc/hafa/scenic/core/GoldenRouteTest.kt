package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.CityFiles
import cc.hafa.scenic.core.ffi.CityRouter
import cc.hafa.scenic.core.ffi.LatLng
import cc.hafa.scenic.core.ffi.LocalClock
import cc.hafa.scenic.core.ffi.RouteRequest
import cc.hafa.scenic.core.ffi.Weights
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.double
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.jupiter.api.Assumptions.assumeTrue
import java.io.File
import java.security.MessageDigest
import kotlin.math.abs
import kotlin.math.max
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNotNull
import kotlin.test.assertTrue

private const val CITY = "stl"
private const val LENS = "historic"

// relative, as the core's own golden tests allow
private const val COST_TOLERANCE = 1e-9

/**
 * Plans one golden route through the Rust core's bindings and checks it against the web's.
 *
 * The St. Louis graph is not committed (`web/public/routing/` is built locally), so the test
 * skips where it is missing or has changed since `shared/fixtures/routes/stl.json` was written.
 */
class GoldenRouteTest {
    private val repository = File(checkNotNull(System.getProperty("scenic.repository")))
    private val public = repository.resolve("web/public")

    private fun readJson(file: File): JsonObject = Json.parseToJsonElement(file.readText()).jsonObject

    private fun sha256(file: File): String =
        MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }

    private fun JsonElement.number(): Double = jsonPrimitive.double

    private fun openCity(graph: File, transit: File): CityRouter {
        val city = readJson(repository.resolve("shared/fixtures/cities.json"))
            .getValue("cities").jsonArray.map { it.jsonObject }
            .single { it.getValue("id").jsonPrimitive.content == CITY }
        val version = readJson(public.resolve("routing/$CITY.version.json"))
        return CityRouter(
            CityFiles(
                graph = graph.path,
                graphHash = version.getValue("hash").jsonPrimitive.content,
                keyHash = version.getValue("keyHash").jsonPrimitive.content,
                center = LatLng(
                    city.getValue("center").jsonObject.getValue("lat").number(),
                    city.getValue("center").jsonObject.getValue("lng").number(),
                ),
                evergreen = city["evergreen"]?.jsonPrimitive?.booleanOrNull ?: false,
                maxFerryWaitSeconds = city["maxFerryWaitSeconds"]?.jsonPrimitive?.doubleOrNull,
                maxTransitWaitSeconds = city["maxTransitWaitSeconds"]?.jsonPrimitive?.doubleOrNull,
                transitSchedule = transit.path,
                ferrySchedule = null,
                sheds = null,
                shade = null,
                pollen = null,
            ),
        )
    }

    @Test
    fun plansTheGoldenRoute() {
        val golden = readJson(repository.resolve("shared/fixtures/routes/$CITY.json"))
        val graph = public.resolve("routing/$CITY.bin")
        val transit = public.resolve("transit-schedule/$CITY.bin")
        assumeTrue(graph.exists(), "web/public/routing/$CITY.bin is not on this machine")
        val inputs = golden.getValue("inputs").jsonObject
        for (file in listOf(graph, transit)) {
            val recorded = inputs[file.relativeTo(public).path]?.jsonObject?.get("sha256")?.jsonPrimitive?.content
            assumeTrue(recorded == sha256(file), "${file.relativeTo(public)} changed since the golden routes")
        }

        openCity(graph, transit).use { router -> checkTrip(golden, router) }
    }

    private fun checkTrip(golden: JsonObject, router: CityRouter) {
        val trip = golden.getValue("trips").jsonArray.first().jsonObject
        val from = trip.getValue("from").jsonObject
        val to = trip.getValue("to").jsonObject
        val ends = router.snap(
            LatLng(from.getValue("lat").number(), from.getValue("lng").number()),
            LatLng(to.getValue("lat").number(), to.getValue("lng").number()),
        )
        assertEquals(trip.getValue("start").jsonObject.getValue("edge").jsonPrimitive.long, ends.start.edge.toLong())
        assertEquals(trip.getValue("dest").jsonObject.getValue("edge").jsonPrimitive.long, ends.dest.edge.toLong())

        val local = trip.getValue("departure").jsonPrimitive.content
        val departure = golden.getValue("departures").jsonArray.map { it.jsonObject }
            .single { it.getValue("local").jsonPrimitive.content == local }
        val (year, month, day) = golden.getValue("departureDay").jsonPrimitive.content.split("-").map(String::toInt)
        val (hour, minute) = local.split(":").map(String::toInt)
        val clock = LocalClock(
            year = year,
            month = month.toUInt(),
            day = day.toUInt(),
            secondsOfDay = (hour * 3600 + minute * 60).toUInt(),
            epochMs = departure.getValue("dateMs").jsonPrimitive.long,
        )

        val lens = golden.getValue("lenses").jsonObject.getValue(LENS).jsonObject
        fun weight(name: String) = lens.getValue(name).number()
        fun switch(name: String) = lens.getValue(name).jsonPrimitive.boolean
        val weights = Weights(
            tree = weight("tree"),
            ferry = weight("ferry"),
            landmark = weight("landmark"),
            art = weight("art"),
            highway = weight("highway"),
            hill = weight("hill"),
            commercial = weight("commercial"),
            industrial = weight("industrial"),
            historic = weight("historic"),
            bridge = weight("bridge"),
            shade = weight("shade"),
            shelter = weight("shelter"),
            familiar = weight("familiar"),
            pollen = weight("pollen"),
            transit = weight("transit"),
            allowFerries = switch("allowFerries"),
            allowTransit = switch("allowTransit"),
            allowSheds = switch("allowSheds"),
            allowCrossings = switch("allowCrossings"),
        )

        val reply = router.route(RouteRequest(clock, weights, ends.start, ends.dest))
        val route = assertNotNull(reply.result)
        val expected = trip.getValue("routes").jsonObject.getValue(LENS).jsonObject
        // the fixtures' step codes: the edge, or -(edge + 1) when walked b to a
        val steps = route.steps.map { step -> if (step.forward) step.edge.toLong() else -(step.edge.toLong() + 1) }
        assertEquals(expected.getValue("steps").jsonArray.map { it.jsonPrimitive.long }, steps)
        val cost = expected.getValue("cost").number()
        assertTrue(
            abs(route.cost - cost) <= COST_TOLERANCE * max(abs(cost), abs(route.cost)),
            "cost ${route.cost} vs $cost",
        )
    }
}
