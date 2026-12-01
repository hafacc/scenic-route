package cc.hafa.scenic

import android.content.Context
import androidx.core.content.edit

/**
 * The theme choice, with the web's labels.
 * @property label The menu's label.
 */
enum class Theme(val label: String) {
    /** Follows the system's light or dark setting. */
    SYSTEM("System theme"),

    /** Always light. */
    LIGHT("Light theme"),

    /** Always dark. */
    DARK("Dark theme"),
    ;

    /** Whether the map and the app are dark, given the system's setting. */
    fun dark(systemDark: Boolean): Boolean =
        when (this) {
            SYSTEM -> systemDark
            LIGHT -> false
            DARK -> true
        }
}

/** The theme choice kept on the device, as the web keeps `theme`. */
class ThemeStore(context: Context) {
    private val preferences = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    /** The choice last saved, or the system's. */
    fun load(): Theme = Theme.entries.firstOrNull { it.name == preferences.getString(THEME, null) } ?: Theme.SYSTEM

    /** Keeps `theme`. */
    fun save(theme: Theme) {
        preferences.edit { putString(THEME, theme.name) }
    }

    private companion object {
        const val THEME = "theme"
    }
}
