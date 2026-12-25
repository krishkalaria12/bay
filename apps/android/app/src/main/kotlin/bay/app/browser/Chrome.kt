package bay.app.browser

import androidx.compose.ui.draw.shadow
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.layout.statusBarsPadding
import android.net.Uri
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.delay
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.sizeIn
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicText
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.invisibleToUser
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import bay.app.AppModel
import bay.app.Strings
import bay.core.BrowserTab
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
import bay.design.BayTheme
import bay.design.Haptics
import bay.design.IconSize
import bay.design.PillButton
import bay.design.Radius
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.design.WallpaperPalette
import bay.design.baySurface
import bay.design.pressFeedback
import bay.design.style
import bay.design.wallpaperPalette
import bay.engine.NavigationState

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

@OptIn(ExperimentalFoundationApi::class)
/**
 * One of the bar's round buttons: flat and translucent with a hairline edge, as Arc Search draws them. `bare`, it's a
 * segment of the bar's capsule instead, which draws the surface itself.
 */
@Composable
private fun BarButton(
    id: String, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, width: Dp = 52.dp, bare: Boolean = false,
    onLongClick: (() -> Unit)? = null, content: @Composable () -> Unit,
) {
    val colors = Theme.colors
    val button = modifier
        .testTag(id)
        .let { if (onLongClick == null) it.pressFeedback(onClick = onClick) else it.combinedClickable(onLongClick = onLongClick, onClick = onClick) }
        // The label says what the button does; the icon or text inside it isn't read again.
        .clearAndSetSemantics { contentDescription = label; role = Role.Button }
        .size(width, BAR_HEIGHT)
    Box(
        if (bare) button else button.clip(CircleShape).background(colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape),
        contentAlignment = Alignment.Center,
    ) { content() }
}

/** The floating bar: archive, search and settings over the start page; tabs, the site and more over a page. */
@Composable
fun BrowserBar(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, modifier: Modifier = Modifier, onChecks: (() -> Unit)? = null) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    // Dragging the bar sideways slides the page to the tab before (right) or after (left) under the finger, as Arc
    // Search's bar does (TabSwipe); dragging it up opens the tab switcher.
    val slide = remember { SpaceSlide() }
    val swipeable = browser.hasPage && browser.overlay == Overlay.NONE
    val swipe = browser.tabSwipe
    val dragged = if (!swipeable) Modifier else Modifier.pointerInput(app.activeTabId, app.tabs.size) {
        val tracker = androidx.compose.ui.input.pointer.util.VelocityTracker()
        var up = 0f
        var sideways = 0f
        // Which way the drag went once it moved far enough to tell: sideways slides tabs, up opens the switcher.
        var axis = 0
        val slop = viewConfiguration.touchSlop
        detectDragGestures(
            onDragStart = {
                up = 0f
                sideways = 0f
                axis = 0
                tracker.resetTracking()
            },
            onDragEnd = {
                if (axis == 2 && up > 110.dp.toPx()) {
                    Haptics.press(view)
                    app.dispatch(bay.core.Action.TipSeen(bay.core.TipId.BAR))
                    browser.showTabs()
                } else if (axis == 1) {
                    swipe.release(tracker.calculateVelocity().x)
                }
            },
            onDragCancel = { if (axis == 1) swipe.cancel() },
            onDrag = { change, amount ->
                if (slide.sliding) return@detectDragGestures
                tracker.addPosition(change.uptimeMillis, change.position)
                up -= amount.y
                sideways += amount.x
                if (axis == 0 && (kotlin.math.abs(sideways) > slop || up > slop)) axis = if (up > kotlin.math.abs(sideways)) 2 else 1
                if (axis == 1) swipe.drag(amount.x)
            },
        )
    }
    // Only the capsule takes touches: the strips beside it are the page's.
    Box(modifier, contentAlignment = Alignment.Center) { BarRow(browser, strings, onSettings, dragged, onChecks, slide) }
}

/** Holding Tabs: whether the row of spaces is up, what's under the finger, and where things are. */
private class SpaceSlide {
    var sliding by mutableStateOf(false)
    var target by mutableStateOf<SlideTarget?>(null)
    /** The row's place in the window, and the Tabs button's, to turn the finger's drag into a place in the row. */
    var row = androidx.compose.ui.geometry.Rect.Zero
    var button = Offset.Zero
    var moved = 0f
    var origin = ""
    var previews = emptyList<BrowserTab>()
    val targets = mutableMapOf<SlideTarget, Rect>()

    fun dismiss() {
        sliding = false
        target = null
        previews = emptyList()
        targets.clear()
    }
}

/** What a held Tabs button's finger is over in the row of spaces. */
private sealed interface SlideTarget {
    data class Space(val index: Int) : SlideTarget
    data object Add : SlideTarget
    data class Recent(val id: String) : SlideTarget
    data class Trail(val forward: Boolean) : SlideTarget
}

private val SLIDE_CELL = 52.dp

/** An opaque surface with the bar buttons' edge, so the page never shows through the spaces. */
@Composable
private fun Modifier.slideSurface(shape: androidx.compose.ui.graphics.Shape): Modifier {
    val colors = Theme.colors
    return shadow(12.dp, shape, clip = false).clip(shape).background(colors.background, shape).border(1.dp, colors.hairline, shape)
}

/**
 * The column of spaces above a held Tabs button: each space's glyph in a cell of its own, the nearest space at the
 * bottom, the one under the finger larger with its name over the column, the space showing on a soft circle, and a
 * new space on top.
 */
@Composable
private fun SpaceSlideColumn(browser: BrowserModel, strings: Strings, slide: SpaceSlide, modifier: Modifier) {
    val spaces = browser.app.spaces
    val targetName = when (val target = slide.target) {
        is SlideTarget.Space -> spaces.getOrNull(target.index)?.let { spaceName(it, strings) }
        SlideTarget.Add -> strings.t("tabsMenu.newSpace")
        is SlideTarget.Recent, is SlideTarget.Trail, null -> null
    }
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.xs)) {
    // What's under the finger, named over the column: outside its rounded surface, which would cut it off.
    if (targetName != null) {
        BayText(
            targetName, Modifier.slideSurface(CircleShape).padding(horizontal = Space.sm, vertical = 2.dp),
            variant = TextVariant.FOOTNOTE, weight = androidx.compose.ui.text.font.FontWeight.SemiBold, maxLines = 1,
        )
    }
    Column(
        Modifier.width(SLIDE_CELL).slideSurface(RoundedCornerShape(SLIDE_CELL / 2)).padding(vertical = Space.sm)
            .onGloballyPositioned { slide.row = it.boundsInWindow() }
            .clearAndSetSemantics {}.testTag("space-slide-row"),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(SLIDE_CELL), contentAlignment = Alignment.Center) {
            val adding = slide.target == SlideTarget.Add
            if (adding) Box(Modifier.size(44.dp).background(Theme.colors.fill, CircleShape))
            BayIconView(BayIcon.ADD, size = if (adding) IconSize.control else IconSize.row, color = if (adding) Theme.colors.foreground else Theme.colors.muted)
        }
        spaces.withIndex().reversed().forEach { (index, space) ->
            val hovered = slide.target == SlideTarget.Space(index)
            val name = spaceName(space, strings)
            Box(Modifier.size(SLIDE_CELL), contentAlignment = Alignment.Center) {
                // The space showing sits on a soft circle; the one under the finger on a wash of its own colour.
                if (hovered) Box(Modifier.size(44.dp).background(spaceColor(space.color).copy(alpha = 0.22f), CircleShape))
                else if (space.id == browser.app.activeSpaceId) Box(Modifier.size(40.dp).background(Theme.colors.fill, CircleShape))
                SpaceGlyph(space, name, if (hovered) 30.dp else 24.dp)
            }
        }
    }
    }
}

/** The cell under a point in the window, counting up from the column's bottom; nothing far to either side of it. */
private fun SpaceSlide.targetAt(point: Offset, count: Int, cell: Float, inset: Float): SlideTarget? {
    targets.entries.firstOrNull { it.value.contains(point) }?.let { return it.key }
    if (row.height <= 0f || point.x < row.left - inset || point.x > row.right + inset) return null
    val index = kotlin.math.floor((row.bottom - inset - point.y) / cell).toInt()
    return when {
        index == count -> SlideTarget.Add
        index in 0 until count -> SlideTarget.Space(index)
        else -> null
    }
}

@Composable
private fun BarRow(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, modifier: Modifier, onChecks: (() -> Unit)?, slide: SpaceSlide) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    Row(modifier, horizontalArrangement = Arrangement.spacedBy(Space.md, Alignment.CenterHorizontally), verticalAlignment = Alignment.CenterVertically) {
        if (browser.overlay == Overlay.TABS && browser.organizer.selecting) {
            val organizer = browser.organizer
            val ids = organizer.selection
            BarButton("tab-select-cancel", strings.t("tabs.cancel"), organizer::cancel) { BayIconView(BayIcon.CLOSE, size = IconSize.control) }
            Row(
                Modifier.weight(1f).height(BAR_HEIGHT).testTag("tab-select-actions")
                    .background(Theme.colors.flatSurface, CircleShape)
                    .pressFeedback(enabled = ids.isNotEmpty()) { organizer.commands(ids) }
                    .clearAndSetSemantics {
                        role = Role.Button
                        contentDescription = strings.t("tabGroup.menu") + ", " + strings.t("tabGroup.selected", mapOf("count" to "${ids.size}"))
                        if (ids.isEmpty()) disabled()
                    },
                horizontalArrangement = Arrangement.spacedBy(Space.sm, Alignment.CenterHorizontally),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BayText(strings.t("tabGroup.selected", mapOf("count" to "${ids.size}")), variant = TextVariant.CALLOUT, maxLines = 1)
                BayIconView(BayIcon.MORE, size = IconSize.small, color = Theme.colors.muted)
            }
        } else if (browser.overlay == Overlay.TABS) {
            BarButton("bar-archive", strings.t("bar.archive"), { browser.openDrawer(archive = true) }) { BayIconView(BayIcon.ARCHIVE, size = IconSize.control) }
            SpacesCapsule(browser, strings, Modifier.weight(1f, fill = false))
            BarButton("bar-search", strings.t("bar.newTab"), { browser.search(inNewTab = true, privately = browser.activeTab?.private == true) }) { BayIconView(BayIcon.ADD, size = IconSize.control) }
        } else {
            // A private tab's bar is dark in both themes, so where you are shows without reading.
            BayTheme(dark = isSystemInDarkTheme() || browser.activeTab?.private == true) {
                BarCapsule(browser, strings, onSettings, onChecks, slide)
            }
        }
    }
}

/**
 * Tabs, with the open tabs' count. Holding it brings the column of spaces, the one showing on a soft grey circle: slide
 * to one and lift to switch, or to + for a new one. Lifting without sliding puts it away. TalkBack, which can't hold and
 * slide, gets each other space and a new one as actions.
 */
@Composable
private fun TabsButton(browser: BrowserModel, strings: Strings, slide: SpaceSlide) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    val density = LocalDensity.current
    // As the tab view counts them: a pinned site's open tab shows in Pinned, not among the tabs.
    val count = browser.switcherTabs.size
    val spaced = app.spaces.size > 1
    val space = browser.activeSpace
    val tabsLabel = if (count > 1) strings.t("bar.tabsOpen", mapOf("count" to "$count")) else strings.t("bar.tabs")
    val label = if (spaced && space != null) strings.t("bar.inSpace", mapOf("label" to tabsLabel, "space" to spaceName(space, strings))) else tabsLabel
    // When a hold last let go, so the click its lift also makes doesn't open the tab view.
    var holdEnded by remember { mutableStateOf(0L) }
    val cell = with(density) { SLIDE_CELL.toPx() }
    val inset = with(density) { Space.sm.toPx() }
    val hold = Modifier.pointerInput(app.spaces.size, app.activeTabId, browser.locked) {
        detectDragGesturesAfterLongPress(
            onDragStart = {
                slide.moved = 0f
                slide.origin = app.activeTabId
                slide.previews = browser.recentChoices.take(3)
                slide.sliding = true
                Haptics.tick(view)
            },
            onDrag = { change, amount ->
                slide.moved += amount.getDistance()
                val next = if (slide.moved > 12.dp.toPx()) slide.targetAt(slide.button + change.position, app.spaces.size, cell, inset) else null
                if (next != slide.target) {
                    slide.target = next
                    if (next != null) Haptics.tick(view)
                }
            },
            onDragEnd = {
                // The row goes first: switching space can take this button away before the gesture ends.
                val target = slide.target.takeIf { slide.sliding && !browser.tabChoicesLocked && slide.origin == app.activeTabId }
                slide.dismiss()
                holdEnded = android.os.SystemClock.uptimeMillis()
                when (target) {
                    is SlideTarget.Space -> app.spaces.getOrNull(target.index)?.let { browser.switchSpace(it.id) }
                    SlideTarget.Add -> browser.newSpace()
                    is SlideTarget.Recent -> browser.pickRecent(target.id)
                    is SlideTarget.Trail -> browser.jumpTab(target.forward)
                    null -> Unit
                }
            },
            onDragCancel = {
                slide.dismiss()
                holdEnded = android.os.SystemClock.uptimeMillis()
            },
        )
    }
    // A gesture cut short by the button leaving (the bar changing under it) never ends; the row goes with the button.
    androidx.compose.runtime.DisposableEffect(app.spaces.size, app.activeTabId, browser.locked) {
        onDispose { slide.dismiss() }
    }
    Box(
        Modifier.onGloballyPositioned { slide.button = it.positionInWindow() }.then(hold)
            .semantics {
                customActions = app.spaces.filter { it.id != app.activeSpaceId }.map { other ->
                    androidx.compose.ui.semantics.CustomAccessibilityAction(strings.t("tabs.switchSpace", mapOf("name" to spaceName(other, strings)))) {
                        browser.switchSpace(other.id)
                        true
                    }
                } + androidx.compose.ui.semantics.CustomAccessibilityAction(strings.t("tabsMenu.newSpace")) {
                    browser.newSpace()
                    true
                }
            },
    ) {
        BarButton(
            "bar-tabs", label,
            {
                // A hold's lift comes as a click too.
                if (!slide.sliding && android.os.SystemClock.uptimeMillis() - holdEnded > 400) browser.showTabs()
            },
            width = SEGMENT_WIDTH, bare = true,
        ) { TabStack(browser, count) }
        // The spaces stand in a column above the button while it's held, the nearest first. It's placed without taking
        // room in the bar.
        if (slide.sliding && !browser.tabChoicesLocked) {
            if (slide.previews.isNotEmpty() || app.store.canJumpTab(false) || app.store.canJumpTab(true)) {
                RecentSlide(browser, strings, slide, Modifier.align(Alignment.BottomCenter).layout { measurable, _ ->
                    val panel = measurable.measure(androidx.compose.ui.unit.Constraints())
                    layout(0, 0) {
                        panel.placeRelative((SLIDE_CELL / 2 + Space.sm).roundToPx(), -panel.height - (BAR_HEIGHT + Space.md).roundToPx())
                    }
                })
            }
            SpaceSlideColumn(
                browser, strings, slide,
                Modifier.align(Alignment.BottomCenter).layout { measurable, _ ->
                    val column = measurable.measure(androidx.compose.ui.unit.Constraints())
                    layout(0, 0) { column.place(-column.width / 2, -column.height - (52.dp + Space.md).roundToPx()) }
                },
            )
        }
    }
}

/** Draw the frozen slots beside the Space selector. Only the original Tabs gesture can commit. */
@Composable
private fun RecentSlide(browser: BrowserModel, strings: Strings, slide: SpaceSlide, modifier: Modifier) {
    val colors = Theme.colors
    val slots = slide.previews
    val tabs = browser.app.tabs
    val selected = slots.firstOrNull { tab -> slide.target == SlideTarget.Recent(tab.id) && tabs.any { it.id == tab.id } }
    val shape = RoundedCornerShape(Radius.control)
    Column(
        modifier.width(222.dp).slideSurface(RoundedCornerShape(Radius.card)).padding(Space.sm)
            .clearAndSetSemantics {}.testTag("recent-slide"),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Space.sm),
    ) {
        if (slots.isNotEmpty()) {
            BayText(
                selected?.let { it.title.ifEmpty { hostOf(it.url) } } ?: strings.t("tabs.recent"),
                variant = TextVariant.FOOTNOTE, weight = FontWeight.SemiBold, maxLines = 1,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
                slots.forEach { tab ->
                    val live = tabs.any { it.id == tab.id && it.private == tab.private }
                    val key = SlideTarget.Recent(tab.id)
                    // Reserve the closed card's slot so its neighbour cannot move under the finger.
                    val surface = if (live) Modifier.clip(shape).background(colors.fill)
                        .border(if (slide.target == key) 3.dp else 0.dp, if (slide.target == key) colors.accent else Color.Transparent, shape)
                        .onGloballyPositioned { slide.targets[key] = it.boundsInWindow() } else Modifier
                    Box(Modifier.weight(1f).height(84.dp).then(surface), contentAlignment = Alignment.Center) {
                        if (live) {
                            val bitmap = rememberFileImage(tab.snapshot, with(LocalDensity.current) { 128.dp.roundToPx() })
                            if (bitmap != null) Image(bitmap, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = ContentScale.Crop)
                            else SiteIcon(browser.app, tab.url, 24.dp)
                        }
                    }
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(Space.xs)) {
            listOf(false, true).forEach { forward ->
                val key = SlideTarget.Trail(forward)
                val enabled = browser.app.store.canJumpTab(forward)
                Row(
                    Modifier.weight(1f).sizeIn(minHeight = 44.dp).alpha(if (enabled) 1f else 0.4f)
                        .background(if (slide.target == key) colors.accent.copy(alpha = 0.32f) else colors.fill, shape)
                        .onGloballyPositioned { if (enabled) slide.targets[key] = it.boundsInWindow() else slide.targets.remove(key) }
                        .padding(horizontal = Space.xs),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Space.xs),
                ) {
                    BayIconView(if (forward) BayIcon.FORWARD else BayIcon.BACK, size = IconSize.small, color = colors.foreground)
                    BayText(strings.t(if (forward) "tabs.trailForward" else "tabs.trailBack"), variant = TextVariant.CAPTION, maxLines = 2)
                }
            }
        }
    }
}

internal val BAR_HEIGHT = 52.dp
private val SEGMENT_WIDTH = 64.dp
private val SEARCH_WIDTH = 136.dp
private val CAPSULE_WIDTH = SEGMENT_WIDTH * 2 + SEARCH_WIDTH + 2.dp

/** Tabs, search and more (settings on the start page) share a single capsule. */
@Composable
private fun BarCapsule(browser: BrowserModel, strings: Strings, onSettings: () -> Unit, onChecks: (() -> Unit)?, slide: SpaceSlide) {
    val app = browser.app
    val colors = Theme.colors
    val accent = colors.accent
    Box(
        Modifier.size(CAPSULE_WIDTH, BAR_HEIGHT)
            // The ring round the bar the bar tip means, a little outside it.
            .then(if (browser.tip == bay.core.TipId.BAR) Modifier.drawWithContent { drawContent(); ring(accent) } else Modifier)
            // A shadow only: it would clip to the capsule by default, cutting off the spaces a held Tabs raises above it.
            .shadow(14.dp, CircleShape, clip = false, ambientColor = Color.Black.copy(alpha = 0.3f), spotColor = Color.Black.copy(alpha = 0.4f))
            .background(colors.surface, CircleShape)
            .border(0.5.dp, colors.foreground.copy(alpha = 0.08f), CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            TabsButton(browser, strings, slide)
            SegmentLine()
            SearchSegment(browser, strings)
            SegmentLine()
            if (browser.hasPage) {
                val blockingRing = browser.tip == bay.core.TipId.BLOCKING
                BarButton(
                    "bar-more", strings.t("bar.more"),
                    {
                        app.dispatch(bay.core.Action.TipSeen(bay.core.TipId.BLOCKING))
                        browser.panel = Panel.PAGE
                    },
                    // The ring round the button the blocking tip means.
                    if (blockingRing) Modifier.drawWithContent { drawContent(); ring(accent, inset = 6.dp.toPx()) } else Modifier,
                    width = SEGMENT_WIDTH, bare = true,
                ) { BayIconView(BayIcon.MORE, size = IconSize.control) }
            } else {
                BarButton("bar-settings", strings.t("bar.settings"), onSettings, width = SEGMENT_WIDTH, bare = true, onLongClick = onChecks) {
                    BayIconView(BayIcon.SETTINGS, size = IconSize.control)
                }
            }
        }
        LoadProgress(if (browser.hasPage) browser.activeNavigation else NavigationState.EMPTY, app.activeTabId, Modifier.matchParentSize())
    }
}

/** The thin line between the capsule's segments. */
@Composable
private fun SegmentLine() {
    Box(Modifier.size(1.dp, 22.dp).background(Theme.colors.foreground.copy(alpha = 0.12f)))
}

/** The accent ring a tip draws round what it means, `inset` inside the bounds (a little outside them by default). */
private fun androidx.compose.ui.graphics.drawscope.ContentDrawScope.ring(color: Color, inset: Float = -4.dp.toPx()) {
    val stroke = 2.5.dp.toPx()
    drawRoundRect(
        color,
        topLeft = Offset(inset, inset),
        size = androidx.compose.ui.geometry.Size(size.width - inset * 2, size.height - inset * 2),
        cornerRadius = androidx.compose.ui.geometry.CornerRadius((size.height - inset * 2) / 2),
        style = androidx.compose.ui.graphics.drawscope.Stroke(stroke),
    )
}

/**
 * The capsule's search: just the magnifying glass, with a mark beside it on a page that isn't sent encrypted, and the
 * glasses in a private tab.
 */
@Composable
private fun SearchSegment(browser: BrowserModel, strings: Strings) {
    val url = browser.activeTab?.url.orEmpty()
    val site = if (browser.hasPage) hostOf(url).removePrefix("www.") else ""
    val insecure = url.startsWith("http:")
    val privately = browser.activeTab?.private == true
    val search = if (site.isEmpty()) strings.t("bar.search") else strings.t(if (insecure) "bar.searchOrEnterInsecure" else "bar.searchOrEnter", mapOf("site" to site))
    val label = if (privately) search + ", " + strings.t("tabs.private") else search
    BarButton("bar-search", label, browser::searchFromBar, width = SEARCH_WIDTH, bare = true) {
        Row(horizontalArrangement = Arrangement.spacedBy(Space.xs), verticalAlignment = Alignment.CenterVertically) {
            if (insecure && site.isNotEmpty()) BayIconView(BayIcon.ERROR, size = 16.dp, color = Theme.colors.danger)
            if (privately) BayIconView(BayIcon.PRIVATE, size = IconSize.control)
            BayIconView(BayIcon.SEARCH, size = IconSize.control)
        }
    }
}

/** The tab view's spaces between archive and new tab: each space's emoji or a dot in its colour, the one showing larger. */
@Composable
private fun SpacesCapsule(browser: BrowserModel, strings: Strings, modifier: Modifier) {
    val app = browser.app
    val view = androidx.compose.ui.platform.LocalView.current
    val colors = Theme.colors
    // Hold the spaces, then slide: the space under the finger shows, with a tick as each one comes and its name above.
    var scrubLabel by remember { mutableStateOf<String?>(null) }
    var scrubbed by remember { mutableStateOf(-1) }
    val scroll = rememberScrollState()
    val cell = with(LocalDensity.current) { SPACE_TARGET.roundToPx() }
    val rtl = androidx.compose.ui.platform.LocalLayoutDirection.current == androidx.compose.ui.unit.LayoutDirection.Rtl
    val activeIndex = app.spaces.indexOfFirst { it.id == app.activeSpaceId }
    // Only the Space strip scrolls. Keep both add buttons reachable on narrow phones
    // and reveal a Space selected by moving a tab, Undo, or the overview.
    LaunchedEffect(activeIndex, scroll.viewportSize, cell, scrubbed) {
        if (activeIndex < 0 || scroll.viewportSize == 0 || scrubbed >= 0) return@LaunchedEffect
        val start = activeIndex * cell
        val end = start + cell
        if (start < scroll.value || end > scroll.value + scroll.viewportSize) {
            scroll.animateScrollTo((start - (scroll.viewportSize - cell) / 2).coerceIn(0, scroll.maxValue))
        }
    }
    Box(modifier) {
    scrubLabel?.let { label ->
        BayText(
            label,
            Modifier.align(Alignment.TopCenter).offset(y = (-44).dp).baySurface(RoundedCornerShape(Radius.control))
                .padding(horizontal = Space.md, vertical = Space.xs).testTag("bar-space-scrub-label"),
            variant = TextVariant.FOOTNOTE,
            weight = FontWeight.SemiBold,
            maxLines = 1,
        )
    }
    Row(
        Modifier.height(52.dp).clip(CircleShape).background(colors.flatSurface, CircleShape).border(1.dp, colors.hairline, CircleShape)
            .padding(horizontal = Space.sm).testTag("bar-spaces"),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.weight(1f, fill = false).widthIn(max = SPACE_TARGET * 5).horizontalScroll(scroll).pointerInput(app.spaces.size, rtl) {
                fun reach(x: Float) {
                    val logicalX = if (rtl) size.width - x else x
                    val index = (logicalX / size.width * app.spaces.size).toInt().coerceIn(0, app.spaces.size - 1)
                    if (index == scrubbed) return
                    scrubbed = index
                    Haptics.press(view)
                    scrubLabel = spaceName(app.spaces[index], strings)
                    browser.selectSpace(app.spaces[index].id)
                }
                detectDragGesturesAfterLongPress(
                    onDragStart = { if (app.spaces.size > 1) reach(it.x) },
                    onDrag = { change, _ -> if (app.spaces.size > 1) reach(change.position.x) },
                    onDragEnd = { scrubbed = -1; scrubLabel = null },
                    onDragCancel = { scrubbed = -1; scrubLabel = null },
                )
            },
        ) {
            app.spaces.forEach { space ->
                val active = space.id == app.activeSpaceId
                // A tab card dragged over it lights it in its colour: let go, and the tab moves here.
                androidx.compose.runtime.DisposableEffect(space.id) {
                    onDispose { browser.spaceDropFrames.remove(space.id) }
                }
                val dropping = browser.cardDropSpace == space.id
                val grow by androidx.compose.animation.core.animateFloatAsState(if (dropping) 1.25f else 1f, label = "drop")
                Box(
                    Modifier.size(SPACE_TARGET).testTag("bar-space-${space.id}")
                        .onGloballyPositioned { browser.spaceDropFrames[space.id] = it.boundsInWindow() }
                        .graphicsLayer { scaleX = grow; scaleY = grow }
                        .background(if (dropping) spaceColor(space.color).copy(alpha = 0.35f) else Color.Transparent, CircleShape)
                        .pressFeedback {
                            Haptics.press(view)
                            browser.selectSpace(space.id)
                        }
                        .clearAndSetSemantics { contentDescription = strings.t("tabs.switchSpace", mapOf("name" to spaceName(space, strings))); role = Role.Button; selected = active },
                    contentAlignment = Alignment.Center,
                ) {
                    val icon = space.icon
                    if (icon != null) {
                        BayText(icon, Modifier.alpha(if (active) 1f else 0.55f), variant = if (active) TextVariant.TITLE else TextVariant.CALLOUT)
                    } else {
                        Box(Modifier.size(if (active) 16.dp else 9.dp).background(spaceColor(space.color), if (active) RoundedCornerShape(4.dp) else CircleShape))
                    }
                }
            }
        }
        Box(
            Modifier.size(SPACE_TARGET).testTag("bar-new-space")
                .pressFeedback { browser.newSpace() }
                .clearAndSetSemantics { contentDescription = strings.t("tabsMenu.newSpace"); role = Role.Button },
            contentAlignment = Alignment.Center,
        ) { BayIconView(BayIcon.ADD, size = IconSize.small, color = colors.muted) }
    }
    }
}

/** Each space's button in the capsule, and the new-space button: Android's smallest touch target. */
private val SPACE_TARGET = 48.dp

/**
 * The Tabs button's face, as Arc Search draws it: the tabs used last before the one showing, as two small fanned cards
 * of their pictures, with the open tabs' count on a badge at their corner from two tabs on. The button's label says the
 * count, so TalkBack skips it.
 */
@Composable
private fun TabStack(browser: BrowserModel, count: Int) {
    val colors = Theme.colors
    val cards = browser.recentTabs
    Box(Modifier.size(26.dp, 30.dp).testTag("tab-count").clearAndSetSemantics {}) {
        cards.reversed().forEachIndexed { index, tab ->
            val front = index == cards.size - 1
            TabStackCard(
                browser.app, tab, 19.dp, 26.dp,
                Modifier.offset(x = if (front && cards.size > 1) 7.dp else 3.5.dp, y = if (front) 1.dp else 3.dp)
                    .graphicsLayer { rotationZ = if (cards.size == 1) 0f else if (front) 6f else -9f },
            )
        }
        if (count > 1) {
            Box(
                // On one line however many there are: the badge grows past the cards rather than wrapping inside them.
                Modifier.align(Alignment.TopEnd).offset(x = 12.dp, y = (-8).dp)
                    .wrapContentSize(Alignment.TopEnd, unbounded = true)
                    .sizeIn(minWidth = 16.dp, minHeight = 16.dp)
                    .border(1.5.dp, colors.surface, CircleShape)
                    .background(colors.foreground, CircleShape).padding(horizontal = 4.dp),
                contentAlignment = Alignment.Center,
            ) {
                BayText(if (count > 99) "99+" else "$count", variant = TextVariant.MICRO, weight = FontWeight.Bold, color = colors.background, maxLines = 1)
            }
        }
    }
}

/** One of the Tabs button's small cards: the tab's picture from its top, else its site's icon on the card. */
@Composable
private fun TabStackCard(app: bay.app.AppModel, tab: bay.core.BrowserTab, width: Dp, height: Dp, modifier: Modifier) {
    val colors = Theme.colors
    val shape = RoundedCornerShape(4.dp)
    val picture = rememberFileImage(tab.snapshot, with(LocalDensity.current) { (width * 3).roundToPx() })
    Box(
        modifier.size(width, height).shadow(2.dp, shape).background(colors.surface, shape)
            .border(1.dp, colors.foreground.copy(alpha = 0.18f), shape).clip(shape),
        contentAlignment = Alignment.Center,
    ) {
        when {
            picture != null -> Image(picture, null, Modifier.fillMaxSize(), alignment = Alignment.TopCenter, contentScale = androidx.compose.ui.layout.ContentScale.Crop)
            tab.url.isNotEmpty() -> SiteIcon(app, tab.url, width * 0.55f)
        }
    }
}

/**
 * The thin line along the capsule's edge: it fills as the page loads, runs to the end and fades once the page is there.
 * Chromium's progress starts over on each redirect and frame, and a load can stop and start again within a moment, so
 * within one load the line only moves forward, and a stop only finishes it once it has lasted. A tab switch starts a
 * line of its own.
 */
@Composable
fun LoadProgress(state: NavigationState, tabId: String, modifier: Modifier = Modifier) {
    val fill = remember(tabId) { Animatable(if (state.isLoading) maxOf(state.progress.toFloat(), LOAD_START) else 0f) }
    val shown = remember(tabId) { Animatable(if (state.isLoading) 1f else 0f) }
    val loading = state.isLoading
    LaunchedEffect(tabId, loading) {
        if (loading) {
            // A new load after the last one finished starts the line again; one that resumes keeps its place.
            if (shown.value == 0f || fill.value >= 1f) fill.snapTo(0f)
            shown.animateTo(1f, tween(120))
        } else if (shown.value > 0f) {
            delay(LOAD_SETTLE_MS)
            fill.animateTo(1f, tween(200, easing = FastOutSlowInEasing))
            shown.animateTo(0f, tween(220))
            fill.snapTo(0f)
        }
    }
    val progress = state.progress.toFloat()
    LaunchedEffect(tabId, loading, progress) {
        if (!loading) return@LaunchedEffect
        val target = maxOf(progress, LOAD_START, fill.value)
        // Eases towards what's loaded, then creeps on while the page is still busy, never quite reaching the end.
        fill.animateTo(target, tween(320, easing = LinearOutSlowInEasing))
        while (true) {
            delay(400)
            fill.animateTo(fill.value + (LOAD_CREEP_LIMIT - fill.value).coerceAtLeast(0f) * 0.08f, tween(380, easing = LinearEasing))
        }
    }
    if (shown.value == 0f) return
    Box(modifier.graphicsLayer { alpha = shown.value }.testTag("page-progress").clearAndSetSemantics {}) {
        Box(Modifier.align(Alignment.BottomStart).padding(start = 24.dp, end = 24.dp, bottom = 2.dp).fillMaxWidth().height(2.dp)) {
            Box(Modifier.fillMaxHeight().fillMaxWidth().graphicsLayer {
                scaleX = fill.value.coerceIn(0f, 1f)
                transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0f, 0.5f)
            }.background(Theme.colors.accent, RoundedCornerShape(1.dp)))
        }
    }
}

/** Where the line starts, so a load shows at once. */
private const val LOAD_START = 0.08f

/** How far the line creeps on its own while the page says nothing new. */
private const val LOAD_CREEP_LIMIT = 0.92f

/** How long a stopped load waits before finishing the line, for the load that often follows at once (a redirect). */
private const val LOAD_SETTLE_MS = 160L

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
