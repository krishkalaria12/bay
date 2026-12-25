package bay.app.browser

import androidx.compose.ui.layout.ContentScale
import androidx.compose.foundation.layout.statusBarsPadding
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageShader
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.TileMode
import android.graphics.Bitmap
import kotlin.math.abs
import kotlin.math.floor
import kotlin.math.roundToInt
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.invisibleToUser
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import bay.app.AppModel
import bay.app.Strings
import bay.core.PageErrorId
import bay.core.PageErrorKind
import bay.core.WallpaperColor
import bay.core.WallpaperId
import bay.core.describePageError
import bay.core.pageErrorId
import bay.core.wallpaperGrainScale
import bay.core.wallpaperWash
import bay.design.BayIcon
import bay.design.BayIconView
import bay.design.BayText
import bay.design.PillButton
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.WallpaperPalette
import bay.design.style
import bay.design.wallpaperPalette

/**
 * The browser's pages: the loaded tabs' views in one container, the one showing on top. The views are kept across
 * recompositions, so a page isn't reloaded when the screen around it changes. A page view is made only once the
 * container is in a window, as on iOS. Under the tab switcher the host is transparent and no page is active.
 */
@Composable
fun PagesHost(
    browser: BrowserModel,
    reachable: Boolean,
    modifier: Modifier = Modifier,
    visible: Boolean = reachable,
    topInset: Int,
    header: Color,
) {
    // `visible`: the page shows (not under the switcher or Settings); `reachable`: TalkBack can reach it (no sheet over it).
    val shown = visible
    val mounted = browser.mounted
    AndroidView(
        factory = { context -> FrameLayout(context) },
        modifier = modifier,
        update = { container ->
            container.importantForAccessibility =
                if (reachable) View.IMPORTANT_FOR_ACCESSIBILITY_AUTO else View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            fun sync() {
                // Read live IDs here. The initial sync can be posted until after a close or retirement.
                if (browser.mounted != mounted) return
                val tabs = browser.app.allTabs
                for (id in mounted) {
                    val tab = tabs.firstOrNull { it.id == id } ?: continue
                    val view = browser.view(tab)
                    if (view.parent !== container) {
                        (view.parent as? ViewGroup)?.removeView(view)
                        container.addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
                    }
                    view.setPadding(0, topInset, 0, 0)
                    view.refreshBackground = header.toArgb()
                    // Hidden pages stay visible to Android, only transparent: the tab on screen takes the window's one
                    // compositor (isActive), and a page made INVISIBLE stops drawing for good.
                    val showing = shown && id == browser.app.activeTabId
                    view.alpha = if (showing) 1f else 0f
                    view.isActive = showing
                    if (showing) view.bringToFront()
                }
            }
            if (container.isAttachedToWindow) sync() else container.post { sync() }
        },
    )
}

private val tints = listOf(0xFFDCE8F5, 0xFFF3E2D6, 0xFFE3EEDF, 0xFFECE1F2, 0xFFF5E9C9, 0xFFDDEEEE).map { Color(it) }

/**
 * The site's saved icon on a tile, else a monogram on a tint picked from its name. Icons are local files, so this
 * never loads anything from the network. It always sits beside the site's name, so TalkBack skips it.
 */
@Composable
fun SiteIcon(app: AppModel, url: String, size: Dp = 28.dp, bare: Boolean = false, color: Color? = null) {
    val host = hostOf(url)
    val file = app.favicons[host]
    val pixels = with(LocalDensity.current) { size.roundToPx() }
    // Decoded off the main thread: reading the file in the frame that drew the switcher's cards held it up. The tile
    // shows empty for the frame that takes, not the monogram, which would flash.
    val icon = rememberFileImageResult(file, pixels)
    val bitmap = icon.image
    val corner = RoundedCornerShape(size * 0.28f)
    val modifier = Modifier.clearAndSetSemantics {}
    val tile = if (isSystemInDarkTheme()) Color(0xFF2C2C2E) else Color.White
    if (bitmap == null && !icon.failed) {
        Box(if (bare) modifier.size(size) else modifier.size(size).background(tile, corner))
        return
    }
    if (bitmap != null) {
        if (bare) {
            Image(bitmap, null, modifier.size(size).clip(RoundedCornerShape(size * 0.14f)))
        } else {
            Box(
                modifier.size(size).background(tile, corner)
                    .border(1.dp, Color.Black.copy(alpha = 0.05f), corner),
                contentAlignment = Alignment.Center,
            ) {
                Image(bitmap, null, Modifier.size(size * 0.72f).clip(RoundedCornerShape(size * 0.14f)))
            }
        }
        return
    }
    val letter = host.firstOrNull { it.isLetterOrDigit() }?.uppercase() ?: "•"
    // The monogram follows the tile's size, not the phone's font size, which would push it out of a small tile.
    val density = LocalDensity.current
    if (bare) {
        Box(modifier.size(size), contentAlignment = Alignment.Center) {
            Monogram(letter, with(density) { (size * 0.6f).toSp() }, color ?: Theme.colors.foreground)
        }
    } else {
        var hash = 0
        host.forEach { hash = hash * 31 + it.code }
        Box(
            modifier.size(size).background(tints[Math.floorMod(hash, tints.size)], corner).border(1.dp, Color.Black.copy(alpha = 0.05f), corner),
            contentAlignment = Alignment.Center,
        ) {
            Monogram(letter, with(density) { (size * 0.46f).toSp() }, Color(0xFF26313D))
        }
    }
}

@Composable
private fun Monogram(letter: String, fontSize: TextUnit, color: Color) {
    BasicText(letter, style = TextVariant.FOOTNOTE.style(FontWeight.SemiBold, color).copy(fontSize = fontSize, lineHeight = fontSize), maxLines = 1, softWrap = false)
}

/** Bay's start-page wallpaper: a wash under fine grain, the theme's background for Plain. */
@Composable
fun Wallpaper(
    app: AppModel, id: WallpaperId = app.preferences.wallpaper, modifier: Modifier = Modifier,
    color: WallpaperColor = app.preferences.wallpaperColor, grain: Long = app.preferences.wallpaperGrain,
) {
    val photo = if (id == WallpaperId.PHOTO) app.wallpaperPhoto else null
    if (photo != null) {
        val paper = if (photo.contrast.darkSurface) Color.Black else Color.White
        Image(
            photo.image, contentDescription = null, contentScale = ContentScale.Crop,
            alpha = 1f - photo.contrast.wash, modifier = modifier.fillMaxSize().background(paper),
        )
        return
    }
    val dark = isSystemInDarkTheme()
    val palette = if (id == WallpaperId.COLOR) remember(color, dark) { washPalette(color, dark) } else wallpaperPalette(id.name.lowercase(), dark)
    if (palette == null) {
        Box(modifier.fillMaxSize().background(Theme.colors.background).semantics { invisibleToUser() })
        return
    }
    val density = LocalDensity.current.density
    val tile = remember(density) { ShaderBrush(ImageShader(Grain.tile(density), TileMode.Repeated, TileMode.Repeated)) }
    Canvas(modifier.fillMaxSize().semantics { invisibleToUser() }) {
        drawRect(Brush.verticalGradient(0f to palette.top, 0.55f to palette.middle, 1f to palette.bottom))
        drawRect(tile, alpha = palette.grain * wallpaperGrainScale(grain))
    }
}

/** A colour from the wheel as a wallpaper, under as much grain as Bay's own have. */
private fun washPalette(color: WallpaperColor, dark: Boolean): WallpaperPalette {
    val wash = wallpaperWash(color, dark)
    return WallpaperPalette(Color(wash.top.toInt()), Color(wash.middle.toInt()), Color(wash.bottom.toInt()), if (dark) 0.05f else 0.07f)
}

/**
 * Film grain over a wallpaper, as desktop Bay draws it (bay-widgets backdrop.rs): a fixed seed, one dp a
 * cell, never moving. Each cell is white above the middle and black below, more opaque the further from it, so it shows
 * on light and dark.
 */
private object Grain {
    private const val SIZE = 128

    /** Dave Hoskins' hash12, desktop's grainHash. */
    private fun hash(x: Double, y: Double): Double {
        fun fract(v: Double) = v - floor(v)
        var p0 = fract(x * 0.1031)
        var p1 = fract(y * 0.1031)
        var p2 = fract(x * 0.1031)
        val d = p0 * (p1 + 33.33) + p1 * (p2 + 33.33) + p2 * (p0 + 33.33)
        p0 += d
        p1 += d
        p2 += d
        return fract((p0 + p1) * p2)
    }

    private val cells: Bitmap by lazy {
        val pixels = IntArray(SIZE * SIZE) { i ->
            val g = hash((i % SIZE).toDouble(), (i / SIZE).toDouble())
            val alpha = (abs(g - 0.5) * 2 * 255).roundToInt()
            val value = if (g < 0.5) 0 else 255
            android.graphics.Color.argb(alpha, value, value, value)
        }
        Bitmap.createBitmap(pixels, SIZE, SIZE, Bitmap.Config.ARGB_8888)
    }

    /** The tile at a dp a cell, its cells kept sharp. */
    fun tile(density: Float): ImageBitmap {
        val side = (SIZE * density).roundToInt().coerceAtLeast(SIZE)
        return Bitmap.createScaledBitmap(cells, side, side, false).asImageBitmap()
    }
}

/** A stopped page stays covered until Chromium reports an actual paint from the replacement. */
@Composable
internal fun RendererCover(browser: BrowserModel, strings: Strings, renderer: bay.engine.RendererState) {
    val tab = browser.activeTab ?: return
    val stopped = renderer == bay.engine.RendererState.STOPPED
    val image = rememberFileImage(tab.snapshot.takeUnless { tab.private }, BrowserModel.TAB_PICTURE_WIDTH)
    Box(
        Modifier.fillMaxSize().background(Theme.colors.background).statusBarsPadding()
            .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } },
        contentAlignment = Alignment.Center,
    ) {
        if (image != null) Image(
            image, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop, alpha = 0.45f,
        )
        Column(
            Modifier.padding(Space.xl).background(Theme.colors.surface, RoundedCornerShape(Radius.control))
                .padding(Space.lg).testTag(if (stopped) "tab-life-stopped" else "tab-life-recovering"),
            horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.md),
        ) {
            BayText(strings.t(if (stopped) "tabLife.stopped" else "tabLife.recovering"), textAlign = TextAlign.Center)
            if (stopped) PillButton(strings.t("tabLife.reload"), Modifier.testTag("tab-life-reload"), onClick = browser::reload)
        }
    }
}

/** A page that failed to load, in plain words, and a way to try again. */
@Composable
fun PageError(failure: PageFailure, strings: Strings, retry: () -> Unit, modifier: Modifier, signIn: () -> Unit) {
    val message = failure.message
    val portal = needsNetworkSignIn(failure)
    val id = pageErrorId(message)
    val key = if (portal) "portal" else when (id) {
        PageErrorId.OFFLINE -> "offline"
        PageErrorId.NOT_FOUND -> "notFound"
        PageErrorId.TIMEOUT -> "timeout"
        PageErrorId.REFUSED -> "refused"
        PageErrorId.CERTIFICATE -> "certificate"
        PageErrorId.UNKNOWN -> "unknown"
    }
    Column(
        modifier.fillMaxSize().background(Theme.colors.background).testTag("page-error")
            .verticalScroll(rememberScrollState()).padding(Space.xl),
        verticalArrangement = Arrangement.spacedBy(Space.md, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BayIconView(if (describePageError(message).kind == PageErrorKind.OFFLINE) BayIcon.OFFLINE else BayIcon.ERROR, size = 40.dp, color = Theme.colors.muted)
        BayText(strings.t("pageError.$key.title"), variant = TextVariant.HEADLINE, textAlign = TextAlign.Center)
        BayText(if (!portal && id == PageErrorId.UNKNOWN) message else strings.t("pageError.$key.detail"), variant = TextVariant.CALLOUT, tone = TextTone.MUTED, textAlign = TextAlign.Center)
        if (portal) PillButton(strings.t("pageError.portal.settings"), Modifier.testTag("page-error-sign-in"), onClick = signIn)
        PillButton(strings.t("pageError.tryAgain"), Modifier.testTag("page-error-retry"), onClick = retry)
    }
}
