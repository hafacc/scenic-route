package cc.hafa.scenic.core

import cc.hafa.scenic.core.ffi.ScenicException

/** An end too far from any street to snap to. */
const val TOO_FAR_MESSAGE = "That point is more than 300 m from a walkable street."

/** Ends in different parts of the street network, or a plan that found nothing. */
const val NO_CONNECTION_MESSAGE = "No walkable connection in the street data — likely separated by water."

/** The region's graph could not be fetched or read. */
const val ROUTING_FAILED_MESSAGE = "Couldn't load the routing data. Check your connection."

/**
 * The red line under the fields for a failed plan in [region] (`shell-helpers.ts`); null for a
 * plan a newer one overtook, which says nothing.
 */
fun tripErrorMessage(error: ScenicException, region: Region): String? =
    when (error) {
        is ScenicException.Cancelled -> null
        is ScenicException.OutsideRegion -> outsideMessage(region)
        is ScenicException.StartTooFar, is ScenicException.DestTooFar -> TOO_FAR_MESSAGE
        is ScenicException.Disconnected -> NO_CONNECTION_MESSAGE
        else -> ROUTING_FAILED_MESSAGE
    }
