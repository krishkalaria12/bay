import BayCore
import BayDesign
import BayEngine
import SwiftUI

/// A page's `alert`/`confirm`/`prompt`, the server's HTTP sign-in, a link to another app or a device permission, as one
/// sheet instead of WebKit's own dialogs. The page waits until this answers, so dismissing the sheet cancels the
/// dialog, as a dismissed browser dialog would.
struct PageRequestPanel: View {
  @EnvironmentObject private var strings: Strings
  @ObservedObject var browser: BrowserModel
  let request: PageRequest
  @Environment(\.dynamicTypeSize) private var sizeCategory
  @State private var value = ""
  @State private var username = ""
  @State private var password = ""
  @State private var save = false

  var body: some View {
    let host = hostOf(url: request.url)
    let site = host.isEmpty ? strings.t("pageRequest.thisPage") : host
    let asks = request.kind == .permission
    let title = asks ? strings.t(Self.wish(request.permission), ["site": site]) : site
    PanelSheet(
      title: title, testID: "page-request", words: strings.sheetWords(title), onClose: { browser.answerPageRequest(accepted: false) },
      // Who asks and what for is one sentence, which wraps rather than losing its end.
      header: !asks ? nil : AnyView(
        BayText(title, variant: .headline, weight: .semibold)
          .fixedSize(horizontal: false, vertical: true)
          .accessibilityAddTraits(.isHeader)
          .accessibilityIdentifier("page-request-permission-message"))
    ) {
      if asks { answers } else { question(host) }
    }
    .onAppear { value = request.defaultValue ?? "" }
  }

  /// Answers of the same size and look, apart from each other, so that neither is picked by habit or by a slip.
  @ViewBuilder private var answers: some View {
    let refuse = SheetButton(strings.t(request.kind == .permission ? "pageRequest.dontAllow" : "pageRequest.cancel")) {
      browser.answerPageRequest(accepted: false)
    }
    .accessibilityIdentifier("page-request-cancel")
    let accept = SheetButton(okLabel, action: submit)
      .accessibilityLabel(Text(verbatim: request.kind == .external ? strings.t("pageRequest.openElsewhere") : okLabel))
      .accessibilityIdentifier("page-request-ok")
    if request.kind == .alert {
      accept
    } else if sizeCategory.isAccessibilitySize {
      VStack(spacing: Space.md) { accept; refuse }
    } else {
      HStack(spacing: Space.md) { refuse; accept }
    }
  }

  private func question(_ host: String) -> some View {
    VStack(alignment: .leading, spacing: Space.sm) {
      message
      if request.kind == .prompt {
        field(strings.t("pageRequest.answer"), text: $value, id: "page-request-input")
      }
      if request.kind == .auth {
        field(strings.t("pageRequest.username"), text: $username, id: "page-request-username").textContentType(.username)
        SecureField(strings.t("pageRequest.password"), text: $password)
          .fieldFont()
          .textContentType(.password)
          .submitLabel(.go)
          .onSubmit(submit)
          .padding(.horizontal, Space.lg)
          .frame(minHeight: 44)
          .background(BayColor.fill, in: Capsule())
          .accessibilityIdentifier("page-request-password")
        RowGroup {
          ActionRow(
            strings.t("pageRequest.savePassword", ["host": host.isEmpty ? strings.t("pageRequest.thisSite") : host]),
            testID: "page-request-save-password", icon: .key, toggle: save) { save.toggle() }
        }
      }
      answers.padding(.top, Space.sm)
      if !request.url.isEmpty {
        BayText(request.url, variant: .subhead, tone: .muted).lineLimit(1).padding(.top, Space.xs)
          .accessibilityIdentifier("page-request-url")
      }
    }
  }

  @ViewBuilder private var message: some View {
    switch request.kind {
    case .auth:
      BayText(
        request.realm.map { strings.t("pageRequest.auth.realm", ["realm": $0]) } ?? strings.t("pageRequest.auth.site"), variant: .subhead,
        tone: .muted
      )
      .accessibilityIdentifier("page-request-realm")
    case .external:
      BayText(strings.t("pageRequest.external")).accessibilityIdentifier("page-request-external-message")
      BayText(request.externalUrl ?? "", variant: .subhead, tone: .muted).lineLimit(2).accessibilityIdentifier("page-request-external")
    default:
      if !request.message.isEmpty { BayText(request.message).accessibilityIdentifier("page-request-message") }
    }
  }

  private var okLabel: String {
    switch request.kind {
    case .auth: return strings.t("pageRequest.signIn")
    case .external: return strings.t("pageRequest.open")
    case .permission: return strings.t("pageRequest.allow")
    default: return strings.t("pageRequest.ok")
    }
  }

  /// What a site asking for a device wants, in Bay's own words.
  private static func wish(_ permission: String?) -> String {
    switch permission {
    case "microphone": return "pageRequest.wants.microphone"
    case "location": return "pageRequest.wants.location"
    case "camera-microphone": return "pageRequest.wants.cameraMicrophone"
    default: return "pageRequest.wants.camera"
    }
  }

  private func field(_ label: String, text: Binding<String>, id: String) -> some View {
    TextField(label, text: text)
      .fieldFont()
      .textInputAutocapitalization(.never)
      .disableAutocorrection(true)
      .submitLabel(.done)
      .onSubmit(submit)
      .padding(.horizontal, Space.lg)
      .frame(minHeight: 44)
      .background(BayColor.fill, in: Capsule())
      .accessibilityIdentifier(id)
  }

  private func submit() {
    browser.answerPageRequest(
      accepted: true, value: request.kind == .prompt ? value : nil, username: request.kind == .auth ? username : nil,
      password: request.kind == .auth ? password : nil, save: request.kind == .auth && save)
  }
}
