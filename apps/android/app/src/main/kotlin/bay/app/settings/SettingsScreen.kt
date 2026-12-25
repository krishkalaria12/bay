package bay.app.settings

import androidx.activity.compose.BackHandler
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.PredictiveBackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.ContentTransform
import androidx.compose.animation.core.SeekableTransitionState
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.rememberTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import bay.app.askPhoneLock
import bay.app.browser.IconButton
import bay.app.browser.PanelScroll
import bay.app.browser.Toast
import bay.app.browser.rememberPanelScroll
import bay.app.welcome.DefaultBrowserStatus
import bay.core.ChoicePreview
import bay.core.DefaultBrowser
import bay.core.IndexRow
import bay.core.RowKind
import bay.core.SettingsPage
import bay.core.SettingsPageView
import bay.core.SettingsSection
import bay.core.settingsIndex
import bay.core.settingsPage
import bay.core.settingsSearch
import bay.design.ActionRow
import bay.design.BarSize
import bay.design.BayIcon
import bay.design.BayText
import bay.design.Motion
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import bay.app.browser.dismissToast

/** From this width the index and the page stand side by side. */
private val SIDE_BY_SIDE = 720.dp
private val INDEX_WIDTH = 340.dp

/** The widest a page's rows get. */
private val PAGE_WIDTH = 640.dp

/** How far a page comes from and goes to. */
private val SHIFT = 25.dp
private val HEADER = 56.dp

/** How long the row a search went to stays lit. */
private const val LIT_MS = 1_400L

/** How small the large title gets on its way into the header. */
private const val SHRUNK = 0.65f

/**
 * Settings, over the whole screen: the index and the pages it opens, each written by the core. On a wide screen the
 * index stays beside the page. Back goes back a page, then closes it.
 */
@Composable
fun SettingsScreen(settings: SettingsModel) {
    val shift = with(LocalDensity.current) { SHIFT.roundToPx() }
    AnimatedVisibility(
        settings.visible,
        enter = fadeIn(Motion.tint()) + slideInHorizontally(Motion.snap.spec()) { shift },
        exit = fadeOut(Motion.tint()) + slideOutHorizontally(Motion.snap.spec()) { shift },
    ) { Settings(settings) }
}

@Composable
private fun Settings(settings: SettingsModel) {
    PhoneParts(settings)
    // Brought back by a gesture from the index, Settings goes along a little before it closes.
    var leaving by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(settings.visible) { if (settings.visible) leaving = 0f }
    BoxWithConstraints(
        Modifier.fillMaxSize().graphicsLayer {
            translationX = SHIFT.toPx() * leaving
            alpha = 1f - leaving / 2
        }.background(Theme.colors.background).testTag("settings-screen"),
    ) {
        // Set before anything reads it, so a wide screen never draws the narrow one's first frame.
        val wide = maxWidth >= SIDE_BY_SIDE
        if (settings.stack.wide != wide) settings.stack.wide = wide
        val index = settingsIndex(settings.context)
        PredictiveBackHandler(enabled = settings.visible && !settings.stack.goesBack) { events ->
            try {
                events.collect { leaving = it.progress }
                settings.back()
            } catch (cancelled: CancellationException) {
                leaving = 0f
                throw cancelled
            }
        }
        BackHandler(settings.query.isNotEmpty() && (wide || settings.stack.pages.isEmpty())) { settings.query = "" }
        Row(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.navigationBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal))) {
            if (wide) {
                Box(Modifier.width(INDEX_WIDTH).fillMaxHeight()) { Index(settings, index, chosen = settings.stack.shown.firstOrNull()) }
                Box(Modifier.width(1.dp).fillMaxHeight().background(Theme.colors.hairline))
            }
            Box(Modifier.weight(1f).fillMaxHeight()) { Pages(settings, index) }
        }
        // The browser's notices (an import finishing, a reading tool's notice) while Settings covers the bar they'd sit
        // on. Their actions act on the browser, so one closes Settings first.
        settings.browser.toast?.let { toast ->
            Box(Modifier.align(Alignment.BottomCenter).navigationBarsPadding().padding(horizontal = Space.edge).padding(bottom = BarSize.height + BarSize.bottom + Space.sm)) {
                Toast(toast) {
                    settings.browser.dismissToast()
                    settings.close()
                }
            }
        }
        RowSheet(settings)
        PreferenceTransfer(settings)
        ConfirmSheet(settings.asking?.confirm, settings.strings, onConfirm = { settings.answer(true) }, onCancel = { settings.answer(false) })
    }
}

/** What Settings needs an activity for: the system's question about the default browser and its lock. */
@Composable
private fun PhoneParts(settings: SettingsModel) {
    val activity = LocalActivity.current ?: return
    // Refused twice, Android answers at once without asking, so Default apps settings open instead.
    val askDefault = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == android.app.Activity.RESULT_CANCELED && DefaultBrowserStatus.current(activity) != DefaultBrowser.DEFAULT) {
            runCatching { activity.startActivity(DefaultBrowserStatus.settings()) }
        }
        settings.refresh()
    }
    DisposableEffect(settings, activity) {
        settings.makeDefault = {
            DefaultBrowserStatus.request(activity)?.let { askDefault.launch(it) } ?: activity.startActivity(DefaultBrowserStatus.settings())
        }
        settings.askLock = { title, subtitle, then -> askPhoneLock(activity, title, subtitle, open = true, then) }
        onDispose {
            settings.makeDefault = null
            settings.askLock = null
        }
    }
    val focused = LocalWindowInfo.current.isWindowFocused
    LaunchedEffect(focused) { if (focused) settings.refresh() }
}

/**
 * The page in front. The next one shifts in over a short way as this one fades, and a back gesture takes them along with
 * the finger.
 */
@Composable
private fun Pages(settings: SettingsModel, index: List<List<IndexRow>>) {
    val stack = settings.stack
    val target = stack.shown
    val shown = remember { SeekableTransitionState(target) }
    val transition = rememberTransition(shown, label = "settings-pages")
    // Counts the gestures let go of without going back.
    var stayed by remember { mutableIntStateOf(0) }
    LaunchedEffect(target, stayed) {
        if (shown.currentState != target) {
            shown.animateTo(target)
        } else if (shown.targetState != target) {
            // The page behind goes away the way it came, from where the finger left it.
            val left = transition.totalDurationNanos / 1_000_000 * shown.fraction
            animate(shown.fraction, 0f, animationSpec = tween(left.toInt())) { value, _ ->
                launch { if (value > 0f) shown.seekTo(value) else shown.snapTo(target) }
            }
        }
    }
    PredictiveBackHandler(enabled = settings.visible && stack.goesBack) { events ->
        val behind = stack.shown.dropLast(1)
        try {
            events.collect { shown.seekTo(it.progress, behind) }
            settings.back()
        } catch (cancelled: CancellationException) {
            stayed++
            throw cancelled
        }
    }
    val shift = with(LocalDensity.current) { SHIFT.roundToPx() }
    transition.AnimatedContent(Modifier.fillMaxSize(), transitionSpec = { turn(shift, deeper = targetState.size >= initialState.size) }) { pages ->
        val page = pages.lastOrNull()
        when {
            page != null -> Page(settings, settingsPage(page, settings.context))
            !stack.wide -> Index(settings, index, chosen = null)
        }
    }
}

private fun turn(shift: Int, deeper: Boolean): ContentTransform {
    val way = if (deeper) shift else -shift
    return ContentTransform(
        targetContentEnter = fadeIn(Motion.tint()) + slideInHorizontally(Motion.snap.spec()) { way },
        initialContentExit = fadeOut(Motion.tint()) + slideOutHorizontally(Motion.snap.spec()) { -way },
        sizeTransform = null,
    )
}

/** The cards of pages, or what the search at the foot finds in them. [chosen] is the page open beside it. */
@Composable
private fun Index(settings: SettingsModel, index: List<List<IndexRow>>, chosen: SettingsPage?) {
    val strings = settings.strings
    val title = strings.t("settings.title")
    val position = rememberPanelScroll(settings.browser, "settings-index", settings.query)
    Frame(
        title, "settings-index", position, foot = BarSize.height + BarSize.bottom,
        button = { IconButton("settings-screen-close", strings.t("sheet.close", mapOf("title" to title)), BayIcon.CLOSE, settings::close) },
        over = {
            SettingsSearchField(
                settings,
                Modifier.align(Alignment.BottomCenter).imePadding().navigationBarsPadding().padding(horizontal = BarSize.margin).padding(bottom = BarSize.bottom),
            )
        },
    ) {
        if (settings.query.isBlank()) {
            index.forEach { card ->
                SettingsGroup(tiles = card.map { row ->
                    { at, count ->
                        val id = "settings-page-${row.id}"
                        TileBox(at, count, position.row(id), chosen = row.page == chosen) {
                            ActionRow(row.title, id, leading = { PageTile(row.tile) }, value = row.value, chevron = true) { settings.stack.show(listOf(row.page)) }
                        }
                    }
                })
            }
        } else {
            SettingsResults(settings, settingsSearch(settings.query, settings.context), index.flatten())
        }
    }
}

/** A page: its name and one line, its sections of rows, or the body it draws itself. */
@Composable
private fun Page(settings: SettingsModel, view: SettingsPageView) {
    // The row a search went to: scrolled to once, lit for a moment.
    var sought by remember { mutableStateOf(settings.focus) }
    LaunchedEffect(settings.focus) {
        sought = settings.focus ?: return@LaunchedEffect
        delay(LIT_MS)
        settings.focus = null
    }
    val position = rememberPanelScroll(settings.browser, "settings-${view.page.id}", focus = sought)
    val back: (@Composable () -> Unit)? = if (settings.stack.goesBack) {
        { IconButton("settings-screen-back", settings.strings.t("sheet.back"), BayIcon.BACK, settings::back) }
    } else {
        null
    }
    Frame(view.title, "settings-screen-${view.page.id}", position, blurb = view.blurb, button = back) {
        view.sections.forEach { Section(it, settings, position) }
        if (view.drawn) DrawnBody(settings, view.page)
    }
}

@Composable
private fun Section(section: SettingsSection, settings: SettingsModel, position: PanelScroll) {
    SettingsGroup(section.title, section.footer, section.footerTestId, tiles = section.rows.map { row ->
        { at, count ->
            TileBox(at, count, position.row(row.id), lit = settings.focus == row.id) {
                val choices = (row.kind as? RowKind.Choices)?.takeIf { it.preview == ChoicePreview.THEME }
                if (choices != null) ThemeChoices(choices.options) { settings.perform(it, row.id) } else SettingsRowView(row) { settings.tap(row) }
            }
        }
    })
}

/**
 * A scrolling page under its header. The large title at its top shrinks away as it scrolls under the header, which then
 * has the name. [foot]: how much of the page's end [over] covers.
 */
@Composable
private fun Frame(
    title: String, testID: String, position: PanelScroll, blurb: String? = null, foot: Dp = 0.dp, button: (@Composable () -> Unit)?,
    over: @Composable BoxScope.() -> Unit = {}, content: @Composable ColumnScope.() -> Unit,
) {
    val colors = Theme.colors
    var height by remember { mutableIntStateOf(1) }
    fun passed() = (position.offset.toFloat() / height).coerceIn(0f, 1f)
    // The header takes the name over once most of the large one is gone.
    fun taken() = ((passed() - 0.6f) / 0.4f).coerceIn(0f, 1f)
    Box(Modifier.fillMaxSize().background(colors.background)) {
        Column(Modifier.fillMaxSize().imePadding().then(position.modifier).testTag(testID), horizontalAlignment = Alignment.CenterHorizontally) {
            Column(
                Modifier.widthIn(max = PAGE_WIDTH).fillMaxWidth().statusBarsPadding().navigationBarsPadding()
                    .padding(horizontal = Space.gutter).padding(top = HEADER, bottom = foot + Space.xl),
                verticalArrangement = Arrangement.spacedBy(Space.section),
            ) {
                Column(Modifier.padding(horizontal = Space.xs), verticalArrangement = Arrangement.spacedBy(Space.xs)) {
                    BayText(
                        title,
                        Modifier.onSizeChanged { height = it.height.coerceAtLeast(1) }
                            .graphicsLayer {
                                val size = 1f - (1f - SHRUNK) * passed()
                                scaleX = size
                                scaleY = size
                                transformOrigin = TransformOrigin(0f, 1f)
                                alpha = 1f - passed()
                            }
                            .testTag("settings-page-title").semantics { heading() },
                        variant = TextVariant.DISPLAY,
                    )
                    blurb?.let { BayText(it, variant = TextVariant.SUBHEAD, tone = TextTone.MUTED) }
                }
                content()
            }
        }
        Row(
            Modifier.fillMaxWidth().background(colors.background)
                .drawBehind { drawRect(colors.hairline, Offset(0f, size.height - 1.dp.toPx()), Size(size.width, 1.dp.toPx()), alpha = taken()) }
                .statusBarsPadding().heightIn(min = HEADER).padding(horizontal = Space.xs),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            button?.invoke()
            BayText(
                title, Modifier.weight(1f).padding(horizontal = Space.sm).graphicsLayer { alpha = taken() }.clearAndSetSemantics {},
                variant = TextVariant.HEADLINE, maxLines = 1,
            )
        }
        over()
    }
}
