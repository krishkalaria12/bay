package bay.app

/** A removed selection must not silently switch this widget to a different device or Space. */
internal fun pinnedIndex(keys: List<String>, selected: String?): Int =
    if (selected == null) keys.indices.firstOrNull() ?: -1 else keys.indexOf(selected)

/** Only the home screen can be trusted to hide titles behind the keyguard. */
internal fun canShowWidgetTabs(locked: Boolean, homeScreen: Boolean): Boolean = !locked && homeScreen

/** One header and up to three tappable titles, with 6 dp of padding on both edges. */
internal fun widgetRowLimit(heightDp: Int, fontScale: Float): Int {
    val rowHeight = maxOf(48, (30 * fontScale).toInt())
    val height = heightDp.takeIf { it > 0 } ?: 204
    return ((height - 12) / rowHeight - 1).coerceIn(1, 3)
}
