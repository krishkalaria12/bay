package bay.app.browser

import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.design.BarSize
import bay.design.Space
import bay.design.TextVariant

/** The search sheet's sizes, and what fits in it. Its field rests on the keyboard; everything else stacks upward. */
internal object SearchSheet {
    /** Between the field and the rows over it, and between it and the keyboard. */
    val gap = Space.sm
    val topInset = Space.md
    val cornerRadius = 38.dp

    /** The least of the page left to see over the sheet, which a tap closes search on. */
    val peek = BarSize.target

    /** All the sheet holds beside its rows and pins. */
    val chrome = topInset + gap + BarSize.button + gap

    /** Over and under a row's two lines. */
    val rowInset = 6.dp

    /** The room a row's icon has. */
    val rowIcon = 28.dp

    val pinIcon = 48.dp
    val pinStep = 76.dp

    /** How long the card stays after search is left: the time it takes to go back into the bar. */
    const val LEAVING_MS = 450L

    private const val MAX_ROWS = 8
    private val row = 56.dp

    /** A row's height: 56, and more at large text sizes for its two lines. */
    fun rowHeight(fontScale: Float): Dp =
        maxOf(row, TextVariant.BODY.line(fontScale) + TextVariant.FOOTNOTE.line(fontScale) + rowInset * 2)

    /** How tall the pinned tabs are with their heading. */
    fun pinsHeight(fontScale: Float): Dp =
        TextVariant.FOOTNOTE.line(fontScale) + Space.sm + pinIcon + Space.xs + TextVariant.CAPTION.line(fontScale) + Space.sm

    /** How many rows fit in `room`: eight, or fewer where the keyboard leaves less. The one nearest the field always shows. */
    fun rows(room: Dp, rowHeight: Dp): Int = (room / rowHeight).toInt().coerceIn(1, MAX_ROWS)

    /** How wide each pinned tile is, so that with more than fit the next one shows by half at the edge. */
    fun pinWidth(room: Dp, count: Int): Dp {
        if (pinStep * count <= room) return pinStep
        val whole = (room / pinStep - 0.5f).toInt().coerceAtLeast(1)
        return room / (whole + 0.5f)
    }
}

/** One line's height at the phone's text size, as [bay.design.style] draws it. */
internal fun TextVariant.line(fontScale: Float): Dp = (lineHeight * minOf(fontScale, maxScale)).dp
