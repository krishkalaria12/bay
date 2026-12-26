import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// A long-pressed link's (or bare image's) menu: the linked page live in a card, then what to do with it. For a link,
/// "Where does it go?" follows its redirects and says where it ends.
struct LinkMenu: View {
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel
  @ObservedObject var browser: BrowserModel
  let link: LinkPress
  @State private var resolving = false
  @State private var choosingSpace = false
  @Environment(\.room) private var room

  private var routeDomain: String? {
    guard !link.image, browser.activeTab?.private == false else { return nil }
    return linkDomain(url: link.url)
  }

  private var destinationSpace: BrowserSpace? {
    guard routeDomain != nil, let id = app.store.spaceRoute(url: link.url, privately: false)?.spaceId,
          id != app.activeSpaceId else { return nil }
    return app.spaces.first { $0.id == id }
  }

  /// The answer once one came: the destination, or nil when the link couldn't be reached.
  @State private var answer: String??

  var body: some View {
    let domain = choosingSpace ? routeDomain : nil
    SheetLevels(domain, depth: domain == nil ? 0 : 1) {
      if let domain {
        SpaceRoutes(domain: domain, back: { choosingSpace = false }, close: close, open: { id in
          open(background: false, destination: id)
        })
      } else {
        menu
      }
    }
  }

  private var menu: some View {
    let title = strings.t("linkMenu.title")
    let routed = destinationSpace.map { spaceName($0, strings) }

    return PanelSheet(
      title: title, testID: "link-menu", words: strings.sheetWords(title), onClose: close,
      header: browser.preview.map { page in
        AnyView(PreviewHeader(page: page, keep: { browser.keepPreview(background: false) }, close: close))
      },
      accessory: {
        if browser.preview != nil {
          SheetIconButton(.tabs, label: strings.t("linkMenu.showTabs"), action: browser.showTabsFromPreview)
            .accessibilityIdentifier("link-show-tabs")
        }
        SheetIconButton(.close, label: strings.t("tabSheet.close"), action: close)
          .accessibilityIdentifier("link-close")
      }
    ) {
      if let page = browser.preview {
        PreviewHost(view: page.view)
          .overlay { PreviewRecovery(page: page) }
          .frame(height: min(390, room.height * 0.41))
          .background(BayColor.fill)
          .clipShape(RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
          .padding(.bottom, Space.md)
          .accessibilityIdentifier("link-preview")
      }
      if !link.title.isEmpty, link.title != link.url {
        BayText(link.title, variant: .callout, weight: .medium).lineLimit(2).padding(.horizontal, Space.xs)
      }
      BayText(link.url, variant: .footnote, tone: .muted).lineLimit(3)
        .padding(.horizontal, Space.xs)
        .padding(.bottom, Space.lg)
        .accessibilityIdentifier("link-menu-url")
      // Where the link ends, over the rows so that they stay under the finger that asked.
      if case .some(.some(let destination)) = answer {
        VStack(alignment: .leading, spacing: Space.xs) {
          BayText(strings.t("linkMenu.destination"), variant: .subhead, tone: .muted)
          Text(verbatim: destination).fieldFont().foregroundColor(BayColor.foreground)
            .textSelection(.enabled)
            .accessibilityIdentifier("link-destination-result")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(Space.lg)
        .background(BayColor.fill, in: RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .padding(.bottom, Space.md)
      } else if case .some(.none) = answer {
        BayText(strings.t("linkMenu.unreachable"), variant: .subhead, tone: .danger)
          .padding(.bottom, Space.md)
          .accessibilityIdentifier("link-destination-error")
      }
      // The likeliest is last, nearest the thumb.
      RowGroup {
        if link.image {
          ActionRow(strings.t("linkMenu.saveImage"), testID: "link-image-save", icon: .download, action: act { browser.saveImage(link.url) })
          RowDivider()
          ActionRow(strings.t("linkMenu.shareImage"), testID: "link-image-share", icon: .share, action: act { browser.share(link.url) })
          RowDivider()
          ActionRow(strings.t("linkMenu.copyImage"), testID: "link-image-copy", icon: .copy, action: act { browser.copy(link.url) })
          RowDivider()
          ActionRow(strings.t("linkMenu.openImage"), testID: "link-open-tab", icon: .add, action: { open(background: false) })
        } else {
          ActionRow(
            resolving ? strings.t("linkMenu.checking") : strings.t("linkMenu.where"), testID: "link-destination", icon: .forward,
            disabled: resolving, action: resolve)
          RowDivider()
          ActionRow(strings.t("linkMenu.share"), testID: "link-share", icon: .share, action: act { browser.share(link.url) })
          RowDivider()
          ActionRow(strings.t("linkMenu.copyLink"), testID: "link-copy", icon: .link, action: act { browser.copy(link.url) })
          if routeDomain != nil && app.spaces.count > 1 {
            RowDivider()
            ActionRow(strings.t("routes.choose"), testID: "link-choose-space", icon: .globe, choice: true) { choosingSpace = true }
          }
          RowDivider()
          ActionRow(
            routed.map { strings.t("routes.background", ["name": $0]) } ?? strings.t("linkMenu.openBackground"),
            testID: "link-open-background", icon: .tabs,
            action: { open(background: true, destination: destinationSpace?.id) })
          RowDivider()
          ActionRow(
            routed.map { strings.t("routes.open", ["name": $0]) } ?? strings.t("linkMenu.openTab"),
            testID: "link-open-tab", icon: .add, detail: routed == nil ? nil : strings.t("routes.reload"),
            action: { open(background: false, destination: destinationSpace?.id) })
        }
      }
    }
  }

  private func open(background: Bool, destination: String? = nil) {
    guard browser.panel == .link, let opener = browser.activeTab else { return }
    if let destination, destination != opener.spaceId, !opener.private {
      close()
      browser.openPageLink(link.url, from: opener, destination: destination, background: background)
    } else if browser.preview != nil {
      browser.keepPreview(background: background)
    } else {
      let privately = browser.inPrivate
      close()
      browser.openTab(link.url, privately: privately, background: background)
    }
  }

  private func close() {
    browser.panel = nil
  }

  /// Closes the menu, then does what was picked.
  private func act(_ action: @escaping () -> Void) -> () -> Void {
    {
      close()
      action()
    }
  }

  private func resolve() {
    guard !resolving else { return }
    resolving = true
    answer = nil
    let url = link.url
    Task {
      let destination = await resolveLink(http: app.http, url: url)
      // The menu may have moved on to another link meanwhile.
      guard browser.link?.url == url else { return }
      answer = .some(destination)
      resolving = false
    }
  }
}

/// Owned by the menu until adoption. Only a real tab can persist state or handle a page request.
@MainActor
final class LinkPreview: ObservableObject {
  let parent: BrowserTab
  let view: EngineView
  let link: LinkPress
  var original: String { link.url }
  @Published private(set) var state: NavigationState?
  @Published private(set) var renderer: RendererStatus?

  init(parent: BrowserTab, link: LinkPress) {
    self.parent = parent
    self.link = link
    view = EngineView(isPrivate: parent.private, profile: parent.spaceId)
  }

  var address: String {
    guard let url = state?.url, isWebUrl(value: url) else { return original }
    return url
  }

  func belongs(to tab: BrowserTab?) -> Bool {
    parent.id == tab?.id && parent.spaceId == tab?.spaceId && parent.private == tab?.private
  }

  func start(store: BrowserStore) {
    view.isLinkPreview = true
    view.pullToRefreshEnabled = false
    view.appLinks = .browser
    view.onEvent = { [weak self] event in
      MainActor.assumeIsolated {
        switch event {
        case .navigation(let state):
          guard let self else { return }
          let previous = self.address
          self.state = state
          // Apply user-agent changes here. Changing it during adoption would reload a filled-in form.
          if previous != self.address {
            self.view.desktopMode = store.siteSetting(url: self.address).desktopMode
          }
        case .renderer(let status):
          switch status {
          case .recovering, .stopped: self?.renderer = status
          case .cancelled, .recovered: self?.renderer = nil
          }
        case .newWindow(let url, _, _):
          if self?.view.isActive == true, isWebUrl(value: url) { try? self?.view.load(url) }
        case .pageRequest(let request):
          self?.view.answerPageRequest(id: request.id, accepted: false, value: nil, username: nil, password: nil)
        default: break
        }
      }
    }
    view.loadInitial(original)
  }

  func cancel() {
    view.parkPreview()
    view.onEvent = nil
    view.stop()
    view.removeFromSuperview()
  }
}

private struct PreviewRecovery: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var page: LinkPreview

  var body: some View {
    if let status = page.renderer {
      VStack(spacing: Space.md) {
        if case .stopped = status {
          BayText(strings.t("tabLife.stopped"), variant: .callout)
          PillButton(strings.t("tabLife.reload")) { try? page.view.load(page.address) }
        } else {
          ProgressView()
          BayText(strings.t("tabLife.recovering"), variant: .callout)
        }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .background(BayColor.background)
    }
  }
}

private struct PreviewHeader: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var page: LinkPreview
  let keep: () -> Void
  let close: () -> Void

  var body: some View {
    VStack(alignment: .leading, spacing: Space.xs) {
      BayText(hostOf(url: page.address), variant: .headline, weight: .semibold).lineLimit(1)
      BayText(strings.t("linkMenu.gesture"), variant: .footnote, tone: .muted)
      if let state = page.state, state.isLoading {
        ProgressView(value: state.progress).accessibilityHidden(true)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .contentShape(Rectangle())
    .highPriorityGesture(DragGesture(coordinateSpace: .global).onEnded { drag in
      guard abs(drag.translation.height) > abs(drag.translation.width) else { return }
      if drag.translation.height < -52 { keep() }
      if drag.translation.height > 52 { close() }
    })
    .accessibilityElement(children: .combine)
    .accessibilityIdentifier("link-preview-handle")
  }
}

/// SwiftUI owns this container, never the transferable WebKit view itself.
private struct PreviewHost: UIViewRepresentable {
  let view: EngineView

  func makeUIView(context: Context) -> UIView {
    let host = UIView()
    view.frame = host.bounds
    view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    host.addSubview(view)
    return host
  }

  func updateUIView(_ host: UIView, context: Context) {}
}
