package cc.hafa.scenic

import android.content.Context
import androidx.core.content.edit
import cc.hafa.scenic.core.Familiar
import cc.hafa.scenic.core.Hills
import cc.hafa.scenic.core.LensChoice
import cc.hafa.scenic.core.Sun
import cc.hafa.scenic.core.Toggles

private const val LENS = "lens"
private const val EXTRAS = "extras"
private const val HIDDEN = "hidden."
private const val SUN = "toggles.sun"
private const val HILLS = "toggles.hills"
private const val FERRIES = "toggles.ferries"
private const val FAMILIAR = "toggles.familiar"

/**
 * The reader's lens choice and routing switches kept on the device, as the web keeps `lens`,
 * `lensLayers`, `lensExtras` and `toggles` in settings.
 */
class LensStore(context: Context, private val defaultLens: String) {
    private val preferences = context.getSharedPreferences("lenses", Context.MODE_PRIVATE)

    /** The choice last saved, or the default lens with nothing hidden and no extras. */
    fun load(): LensChoice {
        val hidden = preferences.all.keys.filter { it.startsWith(HIDDEN) }.associate { key ->
            key.removePrefix(HIDDEN) to preferences.getStringSet(key, null).orEmpty().toSet()
        }
        return LensChoice(
            lens = preferences.getString(LENS, null) ?: defaultLens,
            hidden = hidden,
            extras = preferences.getStringSet(EXTRAS, null).orEmpty().toSet(),
        )
    }

    /** Keeps [choice]'s layers and extras, and its lens too when [lens]. */
    fun save(choice: LensChoice, lens: Boolean) {
        preferences.edit {
            if (lens) putString(LENS, choice.lens)
            putStringSet(EXTRAS, choice.extras)
            for ((lens, ids) in choice.hidden) putStringSet("$HIDDEN$lens", ids)
        }
    }

    /** The switches last saved, or the web's defaults. */
    fun loadToggles(): Toggles {
        val defaults = Toggles()
        return Toggles(
            sun = Sun.entries.firstOrNull { it.name == preferences.getString(SUN, null) } ?: defaults.sun,
            hills = Hills.entries.firstOrNull { it.name == preferences.getString(HILLS, null) } ?: defaults.hills,
            ferries = preferences.getBoolean(FERRIES, defaults.ferries),
            familiar = Familiar.entries.firstOrNull { it.name == preferences.getString(FAMILIAR, null) }
                ?: defaults.familiar,
        )
    }

    /** Keeps `toggles`. */
    fun saveToggles(toggles: Toggles) {
        preferences.edit {
            putString(SUN, toggles.sun.name)
            putString(HILLS, toggles.hills.name)
            putBoolean(FERRIES, toggles.ferries)
            putString(FAMILIAR, toggles.familiar.name)
        }
    }
}
