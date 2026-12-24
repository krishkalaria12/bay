package bay.app.settings

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.setProgress
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import bay.app.AppModel
import bay.app.browser.Wallpaper
import bay.core.Action
import bay.core.BrowserAction
import bay.core.WallpaperColor
import bay.core.WallpaperId
import bay.design.BayText
import bay.design.Haptics
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin

/** The grain each wallpaper comes with, which the slider holds on to when it passes. */
private const val OWN_GRAIN = 50

/** A wallpaper of the user's own: the start page as it will look, beside the wheel its colour comes from, over its grain. */
@Composable
internal fun WallpaperTuning(settings: SettingsModel) {
    val app = settings.app
    val strings = settings.strings
    val preferences = app.preferences
    // Under the finger only the preview changes. The store hears where it ended.
    var picking by remember { mutableStateOf<WallpaperColor?>(null) }
    var graining by remember { mutableStateOf<Int?>(null) }
    val shown = if (picking != null) WallpaperId.COLOR else preferences.wallpaper
    val color = picking ?: preferences.wallpaperColor
    val grain = graining ?: preferences.wallpaperGrain.toInt()
    val shape = RoundedCornerShape(Radius.tile)
    Column(
        Modifier.fillMaxWidth().background(Theme.colors.surface, RoundedCornerShape(Radius.card)).padding(Space.lg),
        verticalArrangement = Arrangement.spacedBy(Space.md),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(Space.lg), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier.width(112.dp).aspectRatio(0.62f).clip(shape).testTag("settings-wallpaper-preview")
                    .border(1.dp, Theme.colors.foreground.copy(alpha = 0.1f), shape),
            ) { Wallpaper(app, shown, color = color, grain = grain.toLong()) }
            ColorWheel(
                color,
                strings.t("settings.wallpaper.wheel"),
                Modifier.weight(1f),
                onPick = { picking = it },
                onDone = { picked ->
                    picking = null
                    if (picked != null) {
                        app.dispatch(Action.WallpaperColor(picked.hue, picked.saturation))
                        app.telemetry.browserAction(BrowserAction.WALLPAPER_COLOR, AppModel.now())
                    }
                },
            )
        }
        // Plain and the user's photo are drawn without grain.
        val grained = shown != WallpaperId.PLAIN && shown != WallpaperId.PHOTO
        Column(Modifier.alpha(if (grained) 1f else 0.4f)) {
            Row(Modifier.clearAndSetSemantics {}) {
                BayText(strings.t("settings.wallpaper.grain"), Modifier.weight(1f), variant = TextVariant.CALLOUT)
                BayText(strings.percent(grain), Modifier.testTag("settings-wallpaper-grain-value"), variant = TextVariant.CALLOUT, tone = TextTone.MUTED)
            }
            LevelSlider(
                grain,
                strings.t("settings.wallpaper.grain"),
                strings.percent(grain),
                Modifier.testTag("settings-wallpaper-grain"),
                enabled = grained,
                onChange = { graining = it },
                onDone = { level ->
                    graining = null
                    if (level != null && level.toLong() != preferences.wallpaperGrain) {
                        app.dispatch(Action.WallpaperGrain(level.toLong()))
                        app.telemetry.browserAction(BrowserAction.WALLPAPER_GRAIN, AppModel.now())
                    }
                },
            )
        }
    }
}

/** Every hue around the rim, paling to white in the middle. `onDone` gets null when the touch was taken away. */
@Composable
private fun ColorWheel(
    color: WallpaperColor, label: String, modifier: Modifier = Modifier,
    onPick: (WallpaperColor) -> Unit, onDone: (WallpaperColor?) -> Unit,
) {
    val pick by rememberUpdatedState(onPick)
    val done by rememberUpdatedState(onDone)
    val rim = Theme.colors.foreground.copy(alpha = 0.1f)
    Canvas(
        modifier.aspectRatio(1f).testTag("settings-wallpaper-wheel")
            .clearAndSetSemantics {
                contentDescription = label
                progressBarRangeInfo = ProgressBarRangeInfo(color.hue.toFloat(), 0f..360f, steps = 23)
                setProgress { hue ->
                    done(WallpaperColor(hue.toDouble(), color.saturation))
                    true
                }
            }
            .pointerInput(Unit) {
                val reach = size.width / 2f - KNOB.toPx()
                fun at(position: Offset): WallpaperColor {
                    val dx = position.x - size.width / 2f
                    val dy = position.y - size.height / 2f
                    val hue = (atan2(dy, dx) * 180 / PI + 360) % 360
                    return WallpaperColor(hue, (hypot(dx, dy) / reach).coerceIn(0f, 1f).toDouble())
                }
                awaitEachGesture {
                    val down = awaitFirstDown()
                    // The corners are the page's to scroll by.
                    if (hypot(down.position.x - size.width / 2f, down.position.y - size.height / 2f) > size.width / 2f) return@awaitEachGesture
                    down.consume()
                    var picked = at(down.position)
                    pick(picked)
                    val lifted = drag(down.id) { change ->
                        change.consume()
                        picked = at(change.position)
                        pick(picked)
                    }
                    done(if (lifted) picked else null)
                }
            },
    ) {
        val radius = size.minDimension / 2
        drawCircle(Brush.sweepGradient(HUES), radius)
        drawCircle(Brush.radialGradient(0f to Color.White, 1f to Color.White.copy(alpha = 0f)), radius)
        drawCircle(rim, radius - 0.5.dp.toPx(), style = Stroke(1.dp.toPx()))
        val turn = color.hue * PI / 180
        val out = color.saturation.toFloat() * (radius - KNOB.toPx())
        val at = center + Offset(cos(turn).toFloat() * out, sin(turn).toFloat() * out)
        drawCircle(Color.Black.copy(alpha = 0.18f), KNOB.toPx() + 1.dp.toPx(), at)
        drawCircle(Color.White, KNOB.toPx(), at)
        drawCircle(Color.hsv(color.hue.toFloat().coerceIn(0f, 360f), color.saturation.toFloat(), 1f), KNOB.toPx() - 3.dp.toPx(), at)
    }
}

/** The wheel's knob, and the slider's: its radius. */
private val KNOB = 13.dp

/** The hues around the wheel, clockwise from the right, back to where they began. */
private val HUES = (0..360 step 30).map { Color.hsv((it % 360).toFloat(), 1f, 1f) }

/** 0 to 100 percent along a line. A sideways drag moves it; up and down stays the page's. */
@Composable
private fun LevelSlider(
    level: Int, label: String, value: String, modifier: Modifier = Modifier, enabled: Boolean = true,
    onChange: (Int) -> Unit, onDone: (Int?) -> Unit,
) {
    val view = LocalView.current
    val change by rememberUpdatedState(onChange)
    val done by rememberUpdatedState(onDone)
    val colors = Theme.colors
    Canvas(
        modifier.fillMaxWidth().height(44.dp)
            .clearAndSetSemantics {
                contentDescription = label
                stateDescription = value
                progressBarRangeInfo = ProgressBarRangeInfo(level.toFloat(), 0f..100f, steps = 19)
                if (enabled) setProgress { done(it.roundToInt().coerceIn(0, 100)); true } else disabled()
            }
            .pointerInput(enabled) {
                if (!enabled) return@pointerInput
                val inset = KNOB.toPx()
                fun at(x: Float): Int {
                    val percent = ((x - inset) / (size.width - inset * 2) * 100).roundToInt().coerceIn(0, 100)
                    return if (abs(percent - OWN_GRAIN) <= 2) OWN_GRAIN else percent
                }
                awaitEachGesture {
                    val down = awaitFirstDown()
                    val start = awaitHorizontalTouchSlopOrCancellation(down.id) { move, _ -> move.consume() }
                    if (start == null) {
                        // No drag: a tap sets the level there, and a scroll of the page nothing.
                        val up = currentEvent.changes.firstOrNull { it.id == down.id }
                        if (up != null && up.changedToUp()) {
                            up.consume()
                            done(at(up.position.x))
                        }
                        return@awaitEachGesture
                    }
                    var last = at(start.position.x)
                    change(last)
                    val lifted = horizontalDrag(start.id) { move ->
                        move.consume()
                        val next = at(move.position.x)
                        if (next == last) return@horizontalDrag
                        if (next == OWN_GRAIN) Haptics.tick(view)
                        last = next
                        change(next)
                    }
                    done(if (lifted) last else null)
                }
            },
    ) {
        val knob = KNOB.toPx()
        val line = 4.dp.toPx()
        val at = knob + (size.width - knob * 2) * level / 100f
        val corner = CornerRadius(line / 2)
        drawRoundRect(colors.surfaceSecondary, Offset(0f, center.y - line / 2), Size(size.width, line), corner)
        drawRoundRect(colors.accentFill, Offset(0f, center.y - line / 2), Size(at, line), corner)
        drawCircle(Color.Black.copy(alpha = 0.18f), knob + 1.dp.toPx(), Offset(at, center.y))
        drawCircle(Color.White, knob, Offset(at, center.y))
    }
}
