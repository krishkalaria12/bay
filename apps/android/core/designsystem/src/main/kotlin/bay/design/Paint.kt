package bay.design

import androidx.compose.ui.graphics.Color

/** Colors that are the same in both themes: for what stands on a picture, on a strong color, or on a site's own. */
object Paint {
    /** A sign or a word on a strong color. */
    val onColor = Color.White

    /** Under a sign on a picture. */
    val overPicture = Color.Black.copy(alpha = 0.45f)

    /** What dims a page under another that comes over it. */
    val dim = Color.Black

    /** A button on a dark ground of Bay's own, such as the lock. */
    val onDark = Color.White.copy(alpha = 0.15f)

    /** The thin edge that keeps a light tile apart from a light ground, and a stronger one for a site's own color. */
    val edge = Color.Black.copy(alpha = 0.05f)
    val strongEdge = Color.Black.copy(alpha = 0.1f)

    /** The knob of a color wheel or a slider, and the shade around it. */
    val knob = Color.White
    val knobShade = Color.Black.copy(alpha = 0.18f)

    /** The tile under a site's own icon. */
    fun iconTile(dark: Boolean) = if (dark) Color(0xFF2C2C2E) else Color.White

    /** The ground under what is dark or light all over. */
    fun ground(dark: Boolean) = if (dark) Color.Black else Color.White

    /** What reads on a ground that is dark or light all over. */
    fun ink(dark: Boolean) = ground(!dark)
}

/** The tiles of sites without an icon, picked by the site's name, and the letter on them. */
object LetterTile {
    val tints = listOf(0xFFDCE8F5, 0xFFF3E2D6, 0xFFE3EEDF, 0xFFECE1F2, 0xFFF5E9C9, 0xFFDDEEEE).map { Color(it) }
    val letter = Color(0xFF26313D)
}

/** The colors a space can have: its sign, its dot in the bar and the wash at the top of its page. */
object SpaceTint {
    val gray = Color(0xFF9CA3AF)
    val blue = Color(0xFF3B82F6)
    val green = Color(0xFF22C55E)
    val orange = Color(0xFFF97316)
    val red = Color(0xFFEF4444)
    val violet = Color(0xFF8B5CF6)
}

/** A color written as `#RRGGBB`, or null when it's written any other way. */
fun hexColor(hex: String): Color? =
    hex.takeIf { it.length == 7 && it.startsWith("#") }?.drop(1)?.toLongOrNull(16)?.let { Color(0xFF000000 or it) }
