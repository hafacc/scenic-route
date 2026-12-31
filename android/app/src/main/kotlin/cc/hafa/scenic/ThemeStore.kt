package cc.hafa.scenic

import android.app.UiModeManager
import android.content.Context
import androidx.core.content.edit

/**
 * The theme choice.
 * @property label Its label under Theme in Settings.
 * @property nightMode Android's name for it, which picks the logo's colors and the launch screen's.
 */
enum class Theme(val label: String, val nightMode: Int) {
    /** Follows the system's light or dark setting. */
    SYSTEM("System default", UiModeManager.MODE_NIGHT_AUTO),

    /** Always light. */
    LIGHT("Light", UiModeManager.MODE_NIGHT_NO),

    /** Always dark. */
    DARK("Dark", UiModeManager.MODE_NIGHT_YES),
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
