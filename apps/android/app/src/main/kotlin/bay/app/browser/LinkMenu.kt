package bay.app.browser

import android.content.Context
import android.graphics.Bitmap
import android.widget.FrameLayout
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import bay.app.Strings
import bay.core.BrowserStore
import bay.core.BrowserTab
import bay.core.hostOf
import bay.core.isWebUrl
import bay.core.resolveLink
import bay.design.ActionRow
import bay.design.BayIcon
import bay.design.BaySheet
import bay.design.BayText
import bay.design.Radius
import bay.design.RowDivider
import bay.design.RowGroup
import bay.design.SheetIconButton
import bay.design.SheetPage
import bay.design.Space
import bay.design.TextTone
import bay.design.TextVariant
import bay.design.Theme
import bay.engine.BayEngineView
import bay.engine.EngineEvent
import bay.engine.NavigationState
import kotlinx.coroutines.launch

/** Where "Where does it go?" got to: still asking, or the answer (a destination, or none when unreachable). */
private sealed interface Destination {
    data object Checking : Destination
    data class Found(val url: String?) : Destination
}

/**
 * A long-pressed link's (or bare image's) menu: what to do with it, and for a link, "Where does it go?" follows its
 * redirects and says where it ends.
 */
@Composable
fun LinkMenu(browser: BrowserModel, strings: Strings, visible: Boolean) {
    val link = browser.link
    val title = strings.t("linkMenu.title")
    val close = { browser.panel = null }
    val page = browser.preview
    val domain = if (link != null && !link.image && browser.activeTab?.private == false) bay.core.linkDomain(link.url) else null
    var choosing by remember(link) { mutableStateOf(false) }
    val menu = SheetPage(
        title, "link-menu", strings.sheetWords(title),
        header = if (page == null) null else ({
            Column(Modifier.weight(1f).testTag("link-preview-handle")) {
                BayText(hostOf(page.address), variant = TextVariant.HEADLINE, weight = FontWeight.SemiBold, maxLines = 1)
                BayText(strings.t("linkMenu.gesture"), variant = TextVariant.FOOTNOTE, tone = TextTone.MUTED)
            }
        }),
        accessory = {
            if (page != null) {
                SheetIconButton(BayIcon.TABS, strings.t("linkMenu.showTabs"), Modifier.testTag("link-show-tabs"), onClick = browser::showTabsFromPreview)
            }
            SheetIconButton(BayIcon.CLOSE, strings.t("tabSheet.close"), Modifier.testTag("link-close"), onClick = close)
        },
    ) {
        if (page != null) key(page) {
            val height = with(LocalDensity.current) { LocalWindowInfo.current.containerSize.height.toDp() }
            Box(Modifier.fillMaxWidth().padding(bottom = Space.md).height(minOf(390.dp, height * 0.41f))) {
                // Kept as a tab, the page leaves the sheet at once, before the sheet has slid away.
                if (browser.preview === page) AndroidView(
                    factory = { context ->
                        (page.view.parent as? android.view.ViewGroup)?.removeView(page.view)
                        FrameLayout(context).apply { addView(page.view) }
                    },
                    modifier = Modifier.fillMaxSize().testTag("link-preview"),
                )
                page.state?.takeIf { it.isLoading }?.let { state ->
                    Box(Modifier.fillMaxWidth(state.progress.toFloat()).height(2.dp).background(Theme.colors.accent))
                }
            }
        }
        if (link != null) key(link.url) { LinkActions(browser, strings, link, close, domain) { choosing = true } }
    }
    val routing = choosing && domain != null && link != null
    BaySheet(
        visible,
        if (routing) spaceRoutesPage(browser.app, strings, domain, { choosing = false }) { id -> openLink(browser, link, false, id) } else menu,
        close, tall = page != null,
        // Pulled up, the preview becomes a tab of its own.
        onLift = if (page == null || routing) null else ({ browser.keepPreview(background = false) }),
    )
}

private fun openLink(browser: BrowserModel, link: EngineEvent.LinkPress, background: Boolean, target: String?) {
    val opener = browser.activeTab ?: return
    if (browser.panel != Panel.LINK) return
    if (!opener.private && target != null && target != opener.spaceId) {
        browser.panel = null
        browser.openPageLink(link.url, opener, destination = target, background = background)
    } else if (browser.preview != null) {
        browser.keepPreview(background)
    } else {
        browser.panel = null
        browser.openTab(link.url, opener.private, background)
    }
}

@Composable
private fun LinkActions(
    browser: BrowserModel, strings: Strings, link: EngineEvent.LinkPress, close: () -> Unit,
    domain: String?, choose: () -> Unit,
) {
    val app = browser.app
    // A link on a private page opens privately, in front or behind.
    val privately = browser.inPrivate
    val scope = rememberCoroutineScope()
    var destination by remember { mutableStateOf<Destination?>(null) }
    val act = { action: () -> Unit ->
        {
            close()
            action()
        }
    }
    val routed = domain?.let { app.store.spaceRoute(link.url, false)?.spaceId }
        ?.takeUnless { it == app.activeSpaceId }
        ?.let { id -> app.spaces.firstOrNull { it.id == id } }
    val name = routed?.let { spaceName(it, strings) }
    if (link.title.isNotEmpty() && link.title != link.url) {
        BayText(link.title, Modifier.padding(horizontal = Space.xs), variant = TextVariant.CALLOUT, weight = FontWeight.Medium, maxLines = 2)
    }
    BayText(
        link.url,
        Modifier.padding(horizontal = Space.xs).padding(bottom = Space.lg).testTag("link-menu-url"),
        variant = TextVariant.FOOTNOTE,
        tone = TextTone.MUTED,
        maxLines = 3,
    )
    destination?.let { DestinationAnswer(strings, it) }
    // The likeliest is last, nearest the thumb.
    RowGroup {
        if (link.image) {
            ActionRow(strings.t("linkMenu.saveImage"), "link-image-save", icon = BayIcon.DOWNLOAD, onClick = act { browser.saveImage(link.url) })
            RowDivider()
            ActionRow(strings.t("linkMenu.shareImage"), "link-image-share", icon = BayIcon.SHARE, onClick = act { browser.share(link.url) })
            RowDivider()
            ActionRow(strings.t("linkMenu.copyImage"), "link-image-copy", icon = BayIcon.COPY, onClick = act { browser.copyAddress(link.url) })
            RowDivider()
            ActionRow(strings.t("linkMenu.openImage"), "link-open-tab", icon = BayIcon.ADD, onClick = act { browser.openTab(link.url, privately) })
        } else {
            val checking = destination == Destination.Checking
            ActionRow(
                if (checking) strings.t("linkMenu.checking") else strings.t("linkMenu.where"), "link-destination",
                icon = BayIcon.FORWARD, enabled = !checking,
            ) {
                destination = Destination.Checking
                // Resolving belongs to the menu: closing it (or opening it on another link) drops the answer.
                scope.launch { destination = Destination.Found(resolveLink(app.linkProbe, link.url)) }
            }
            RowDivider()
            ActionRow(strings.t("linkMenu.share"), "link-share", icon = BayIcon.SHARE, onClick = act { browser.share(link.url) })
            RowDivider()
            ActionRow(strings.t("linkMenu.copyLink"), "link-copy", icon = BayIcon.LINK, onClick = act { browser.copyAddress(link.url) })
            if (domain != null && app.spaces.size > 1) {
                RowDivider()
                ActionRow(strings.t("routes.choose"), "link-choose-space", icon = BayIcon.GLOBE, chevron = true, onClick = choose)
            }
            RowDivider()
            ActionRow(
                name?.let { strings.t("routes.background", mapOf("name" to it)) } ?: strings.t("linkMenu.openBackground"),
                "link-open-background", icon = BayIcon.TABS, onClick = { openLink(browser, link, true, routed?.id) },
            )
            RowDivider()
            ActionRow(
                name?.let { strings.t("routes.open", mapOf("name" to it)) } ?: strings.t("linkMenu.openTab"),
                "link-open-tab", icon = BayIcon.ADD, detail = if (routed == null) null else strings.t("routes.reload"),
                onClick = { openLink(browser, link, false, routed?.id) },
            )
        }
    }
}

/** Where the link ends, over the rows so that they stay under the finger that asked. */
@Composable
private fun DestinationAnswer(strings: Strings, answer: Destination) {
    if (answer !is Destination.Found) return
    if (answer.url == null) {
        BayText(
            strings.t("linkMenu.unreachable"),
            Modifier.padding(horizontal = Space.xs).padding(bottom = Space.md).testTag("link-destination-error").semantics { liveRegion = LiveRegionMode.Assertive },
            variant = TextVariant.SUBHEAD,
            tone = TextTone.DANGER,
        )
        return
    }
    Column(
        Modifier.padding(bottom = Space.md).fillMaxWidth().background(Theme.colors.fill, RoundedCornerShape(Radius.card)).padding(Space.lg)
            .semantics { liveRegion = LiveRegionMode.Polite },
        verticalArrangement = Arrangement.spacedBy(Space.xs),
    ) {
        BayText(strings.t("linkMenu.destination"), variant = TextVariant.SUBHEAD, tone = TextTone.MUTED)
        SelectionContainer { BayText(answer.url, Modifier.testTag("link-destination-result")) }
    }
}

/** A live page with no storage key until adopted. The parent keeps its own WebContents and scroll position. */
class LinkPreview(context: Context, val parent: BrowserTab, val link: EngineEvent.LinkPress, frame: Bitmap) {
    private val original = link.url
    var adoption: Any? = null
    val backdrop = frame.asImageBitmap()
    val view = BayEngineView(context).apply {
        isPrivate = this@LinkPreview.parent.private
        profile = this@LinkPreview.parent.spaceId
        isLinkPreview = true
        previewAddress = original
    }
    var state by mutableStateOf<NavigationState?>(null)
        private set
    val address: String get() = state?.url?.takeIf { isWebUrl(it) } ?: original

    fun belongsTo(tab: BrowserTab?) = tab?.id == parent.id && tab.spaceId == parent.spaceId && tab.private == parent.private

    fun start(store: BrowserStore) {
        view.pullToRefreshEnabled = false
        view.appLinks = "browser"
        view.barHeight = 0
        view.barMinHeight = 0
        view.onEvent = { event ->
            when (event) {
                is EngineEvent.Navigation -> {
                    val previous = address
                    state = event.state
                    view.previewAddress = address
                    // A desktop-mode change reloads the page. Resolve it before a user can edit the destination.
                    if (address != previous) view.desktopMode = store.siteSetting(address).desktopMode
                }
                is EngineEvent.NewWindow -> if (view.isActive && isWebUrl(event.url)) view.load(event.url)
                is EngineEvent.Request -> view.answerPageRequest(event.request.id, false, null, null, null)
                else -> Unit
            }
        }
        view.loadInitial(original)
    }

    fun cancel() {
        view.onEvent = null
        view.dispose()
    }
}
