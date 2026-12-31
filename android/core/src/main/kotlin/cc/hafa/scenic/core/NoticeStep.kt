package cc.hafa.scenic.core

/** What it takes for the notice of a walk being remembered to show. */
enum class NoticeStep {
    /** The notification permission. */
    ASK,

    /** The app's notifications turned on, on the system's page for them. */
    OPEN_APP,

    /** The notice's channel turned on, on the system's page for it. */
    OPEN_CHANNEL,
}

/**
 * The step before the notice shows, or null when it does, from whether notifications are
 * [permitted], whether the app's are [enabled] and whether the notice's channel is [blocked].
 */
fun noticeStep(permitted: Boolean, enabled: Boolean, blocked: Boolean): NoticeStep? =
    when {
        !permitted -> NoticeStep.ASK
        !enabled -> NoticeStep.OPEN_APP
        blocked -> NoticeStep.OPEN_CHANNEL
        else -> null
    }

/**
 * Whether a refusal opens the app's notification page, from whether an ask was ever [answered] or
 * closed before this one and whether Android offered its explanation [before] and [after] it.
 * Android offers none before the first refusal nor after the last, once it refuses without asking:
 * the first time that may be a prompt closed unanswered, the next it goes to the page.
 */
fun refusalOpensPage(answered: Boolean, before: Boolean, after: Boolean): Boolean = answered && !before && !after
