import BayCore
import SwiftUI
import UIKit

extension BrowserModel {
  func reviewHandoff(space: String, device: String, url: String, widgetKey: String? = nil) {
    guard !protectingPrivateInput else { return }
    guard UIApplication.shared.isProtectedDataAvailable else { return handoffFailed(locked: true) }
    guard !app.leavingSync,
      let offer = app.sync.handoff(space: space, device: device, url: url, widgetKey: widgetKey, nowMs: AppModel.now())
    else { return handoffFailed() }
    handoff = offer
  }

  func handoffFailed(locked: Bool = false) {
    handoff = nil
    showToast(strings.t(locked ? "handoff.locked" : "handoff.stale"))
  }

  func acceptHandoff(_ offer: HandoffOffer, _ choice: HandoffChoice) {
    handoff = nil
    guard !protectingPrivateInput else { return }
    guard UIApplication.shared.isProtectedDataAvailable else { return handoffFailed(locked: true) }
    let id = UUID().uuidString
    guard !app.leavingSync,
      let action = app.sync.handoffAction(offer: offer, choice: choice, newId: id, nowMs: AppModel.now())
    else { return handoffFailed() }

    let blank = activeTab.flatMap { !$0.private && $0.url.isEmpty && $0.spaceId == offer.spaceId ? $0.id : nil }
    if choice != .switchLocal || offer.localId != app.activeTabId { leaveCurrentTab() }
    guard app.dispatch(action) else { return handoffFailed() }
    if choice == .resume {
      app.reading.resumeSynced(space: offer.spaceId, tabId: id, url: offer.source.url, privateTab: false, percent: offer.source.percent)
    }
    if offer.localId == nil, let blank { close(blank) }
    didSelectTab()

  }
}

struct HandoffDialog: ViewModifier {
  @ObservedObject var browser: BrowserModel
  @EnvironmentObject private var strings: Strings
  @EnvironmentObject private var app: AppModel

  func body(content: Content) -> some View {
    content.confirmationDialog(
      strings.t("search.otherDevices"),
      isPresented: Binding(get: { browser.handoff != nil }, set: { if !$0 { browser.handoff = nil } }),
      titleVisibility: .visible, presenting: browser.handoff
    ) { offer in
      if offer.localId != nil {
        Button(strings.t("handoff.switch")) { browser.acceptHandoff(offer, .switchLocal) }.accessibilityIdentifier("handoff-switch")
      }
      Button(strings.t(offer.localId == nil ? "handoff.start" : "handoff.copy")) {
        browser.acceptHandoff(offer, .fromStart)
      }.accessibilityIdentifier("handoff-start")
      if offer.source.percent > 0 {
        Button(strings.t("handoff.resume", ["device": offer.source.name, "percent": String(offer.source.percent)])) {
          browser.acceptHandoff(offer, .resume)
        }.accessibilityIdentifier("handoff-resume")
      }
      Button(strings.t("tabs.cancel"), role: .cancel) {}.accessibilityIdentifier("handoff-cancel")
    } message: { offer in
      let space = app.spaces.first { $0.id == offer.spaceId }.map { spaceName($0, strings) }
      let status = offer.offline ? strings.t("sync.status.offline") : nil
      Text(verbatim: [status, offer.source.name, space, offer.source.age, displayUrl(url: offer.source.url)].compactMap { $0 }.joined(separator: " · "))
    }
    .onChange(of: app.activeSpaceId) { _ in
      if browser.handoff != nil { browser.handoffFailed() }
    }
    .onChange(of: app.syncView) { view in
      if let offer = browser.handoff, !view.types.tabs || !view.devices.contains(where: { $0.id == offer.source.deviceId }) {
        browser.handoffFailed()
      }
    }
    .onChange(of: app.showingPrivate) { if $0 { browser.handoff = nil } }
    .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataWillBecomeUnavailableNotification)) { _ in
      if browser.handoff != nil { browser.handoffFailed(locked: true) }
    }
  }
}
