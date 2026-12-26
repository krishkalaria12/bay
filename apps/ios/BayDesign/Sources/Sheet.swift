import SwiftUI
import UIKit

extension View {
  /// Presents `content`, a `PanelSheet` or its levels, as Bay's sheet: as tall as what it holds up to `maxFraction` of
  /// the screen, then to the top on a pull. It's Bay's own because the system's can't fit its content before iOS 16,
  /// and gives neither its height nor its speed to what moves inside it. `onClosed` runs once it has gone.
  public func baySheet<Sheet: View>(
    isPresented: Binding<Bool>, maxFraction: CGFloat = 0.62, onClosed: @escaping () -> Void = {}, @ViewBuilder content: @escaping () -> Sheet
  ) -> some View {
    background(SheetPresenter(isPresented: isPresented, maxFraction: maxFraction, onClosed: onClosed, content: content).accessibilityHidden(true))
  }
}

/// Stands behind the view that opens the sheet and presents it over the whole window.
private struct SheetPresenter<Sheet: View>: UIViewControllerRepresentable {
  @Binding var isPresented: Bool
  let maxFraction: CGFloat
  let onClosed: () -> Void
  let content: () -> Sheet
  @Environment(\.accessibilityReduceMotion) private var reduced

  func makeUIViewController(context: Context) -> SheetAnchor { SheetAnchor() }

  func updateUIViewController(_ anchor: SheetAnchor, context: Context) {
    anchor.isWanted = isPresented
    anchor.onClosed = onClosed
    guard isPresented else { return anchor.close() }
    let binding = $isPresented
    anchor.show(
      AnyView(content()), environment: context.environment, fraction: maxFraction, reduced: reduced,
      isWanted: { binding.wrappedValue }, askToClose: { binding.wrappedValue = false })
  }

  static func dismantleUIViewController(_ anchor: SheetAnchor, coordinator: ()) {
    anchor.isWanted = false
    anchor.close()
  }
}

/// The view controller a sheet is presented from, holding the sheet while it's up.
private final class SheetAnchor: UIViewController {
  var isWanted = false
  var onClosed: () -> Void = {}
  private var sheet: SheetController?
  private var waiting = false

  override func loadView() {
    view = UIView()
    view.isUserInteractionEnabled = false
  }

  func show(
    _ content: AnyView, environment: EnvironmentValues, fraction: CGFloat, reduced: Bool, isWanted: @escaping () -> Bool, askToClose: @escaping () -> Void
  ) {
    let stage = SheetContent(content: content, environment: environment)
    let sheet = sheet ?? SheetController()
    self.sheet = sheet
    sheet.model.isWanted = isWanted
    sheet.model.askToClose = askToClose
    sheet.model.reduced = reduced
    sheet.model.fraction = fraction
    sheet.show(stage)
    if sheet.model.closing {
      sheet.reopen()
    } else if sheet.presentingViewController == nil {
      present()
    }
  }

  func close() {
    guard let sheet else { return }
    guard sheet.presentingViewController != nil else {
      self.sheet = nil
      return
    }
    sheet.model.close()
  }

  /// Another sheet may still be on its way out, and only one can be up here: this one follows it.
  private func present() {
    guard !waiting else { return }
    waiting = true
    DispatchQueue.main.async { [weak self] in self?.presentWhenFree() }
  }

  private func presentWhenFree() {
    guard isWanted, let sheet, sheet.presentingViewController == nil else { return waiting = false }
    guard view.window != nil, presenter.presentedViewController == nil else {
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in self?.presentWhenFree() }
      return
    }
    waiting = false
    sheet.model.closed = { [weak self, weak sheet] in
      guard let sheet else { return }
      if self?.sheet === sheet { self?.sheet = nil }
      sheet.leave { [weak self] in self?.onClosed() }
    }
    presenter.present(sheet, animated: false)
  }

  /// The controller that fills the window, or the sheet this view is itself inside.
  private var presenter: UIViewController {
    var top: UIViewController = self
    while let parent = top.parent { top = parent }
    return top
  }
}

/// The sheet's own window-wide layer: the dimmed page, the panel, and the one finger that moves it.
private final class SheetController: UIHostingController<SheetStage>, UIGestureRecognizerDelegate {
  let model = SheetModel()
  private var content: SheetContent?
  /// What was to be presented while the sheet was on its way out.
  private var afterward: [() -> Void] = []

  private var engaged = false
  private var anchor: CGFloat = 0
  private var held: CGFloat = 0
  private var lists: [UIScrollView] = []

  init() {
    super.init(rootView: SheetStage(model: model, content: nil))
    modalPresentationStyle = .overFullScreen
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { nil }

  func show(_ content: SheetContent) {
    rootView = SheetStage(model: model, content: content)
  }

  func reopen() {
    presentationController?.containerView?.isUserInteractionEnabled = true
    model.open()
  }

  func leave(then done: @escaping () -> Void) {
    let presenting = presentingViewController
    let steps = afterward
    afterward = []
    guard let presenting else { return done() }
    presenting.dismiss(animated: false) {
      done()
      steps.forEach { $0() }
    }
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .clear
    let pan = UIPanGestureRecognizer(target: self, action: #selector(panned))
    pan.delegate = self
    pan.maximumNumberOfTouches = 1
    view.addGestureRecognizer(pan)
  }

  override func viewDidLayoutSubviews() {
    super.viewDidLayoutSubviews()
    model.layout(screen: view.bounds.height, insets: view.window?.safeAreaInsets ?? view.safeAreaInsets)
  }

  /// A share sheet asked for as this one closes comes up from the screen below, once it's gone.
  override func present(_ controller: UIViewController, animated: Bool, completion: (() -> Void)? = nil) {
    guard model.closing || !model.isWanted(), let presenting = presentingViewController else {
      return super.present(controller, animated: animated, completion: completion)
    }
    afterward.append { presenting.present(controller, animated: animated, completion: completion) }
  }

  override func accessibilityPerformEscape() -> Bool {
    model.dismiss()
    return true
  }

  override var canBecomeFirstResponder: Bool { true }

  /// Esc on a keyboard closes the sheet in front.
  override var keyCommands: [UIKeyCommand]? {
    [UIKeyCommand(input: UIKeyCommand.inputEscape, modifierFlags: [], action: #selector(escapePressed))]
  }

  @objc private func escapePressed() { model.dismiss() }

  // MARK: The finger

  func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
    guard !model.closing else { return false }
    lists = []
    var view = touch.view
    while let current = view, current !== self.view {
      if current is UISlider { return false }
      if let list = current as? UIScrollView, list.isScrollEnabled, !(list is UITextView && !list.isFirstResponder) { lists.append(list) }
      view = current.superview
    }
    // On the dimmed page a touch only closes.
    return touch.location(in: self.view).y >= model.top
  }

  func gestureRecognizerShouldBegin(_ gesture: UIGestureRecognizer) -> Bool {
    guard let pan = gesture as? UIPanGestureRecognizer else { return true }
    let speed = pan.velocity(in: view)
    return abs(speed.y) > abs(speed.x)
  }

  /// Only beside the lists' own scrolling: a press or a hold on a row ends as the sheet starts to move.
  func gestureRecognizer(_ gesture: UIGestureRecognizer, shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool {
    other.view is UIScrollView && other is UIPanGestureRecognizer
  }

  @objc private func panned(_ pan: UIPanGestureRecognizer) {
    let y = pan.translation(in: view).y
    switch pan.state {
    case .began:
      engaged = false
      anchor = y
      take(pan, y: y)
    case .changed:
      if !engaged { take(pan, y: y) }
      if engaged { model.drag(to: held - (y - anchor)) } else { anchor = y }
    case .ended, .cancelled, .failed:
      if engaged { model.dragEnded(velocity: pan.state == .ended ? -pan.velocity(in: view).y : 0) }
      engaged = false
    default: break
    }
  }

  /// The sheet moves when it has somewhere to go that way and no list under the finger does.
  private func take(_ pan: UIPanGestureRecognizer, y: CGFloat) {
    let down = pan.velocity(in: view).y > 0
    let atTop = lists.allSatisfy { $0.contentOffset.y <= -$0.adjustedContentInset.top + 0.5 }
    guard model.height.moving || (down ? atTop : model.height.value < model.stops.high - 0.5) else { return }
    engaged = true
    anchor = y
    model.dragBegan()
    held = model.height.value
    for list in lists {
      // Off and on again: the list lets go of this finger, and takes the next one.
      list.panGestureRecognizer.isEnabled = false
      list.panGestureRecognizer.isEnabled = true
      if atTop { list.setContentOffset(CGPoint(x: list.contentOffset.x, y: -list.adjustedContentInset.top), animated: false) }
    }
  }
}

/// What a sheet shows, with everything its opener knew: its models, words and text size.
private struct SheetContent {
  let content: AnyView
  let environment: EnvironmentValues
}

private struct SheetStage: View {
  let model: SheetModel
  let content: SheetContent?
  /// The window's own: a screen drawn for its wallpaper (the tab view) doesn't pass its look on to a sheet.
  @Environment(\.colorScheme) private var scheme

  var body: some View {
    if let content {
      SheetFrame(model: model, height: model.height, content: content.content)
        .environment(\.colorScheme, scheme)
        .environment(\.self, content.environment)
    }
  }
}

private struct SheetFrame: View {
  @ObservedObject var model: SheetModel
  @ObservedObject var height: SpringValue
  let content: AnyView

  var body: some View {
    GeometryReader { area in
      let low = model.stops.low
      let shown = height.value
      ZStack(alignment: .bottom) {
        VStack(spacing: 0) {
          Color.clear.contentShape(Rectangle())
            .onTapGesture { model.dismiss() }
            .accessibilityElement()
            .accessibilityAddTraits(.isButton)
            .accessibilityLabel(Text(verbatim: model.closeLabel))
            .accessibilityAction { model.dismiss() }
            .accessibilityIdentifier("sheet-dismiss")
            // Read last: VoiceOver starts at the sheet's own heading.
            .accessibilitySortPriority(-1)
          Color.clear.frame(height: max(0, shown)).accessibilityHidden(true)
        }
        content
          .environment(\.sheetModel, model)
          .environment(\.room, area.size)
          .environment(\.sheetFootPadding, model.footPadding)
          .frame(maxWidth: SheetModel.maxWidth)
          .frame(height: max(shown, low, 1))
          .background(BayColor.surface)
          .clipShape(shape)
          // In dark mode the panel is nearly the colour of the screen it dims.
          .overlay(shape.strokeBorder(BayColor.hairline, lineWidth: 1 / UIScreen.main.scale).allowsHitTesting(false))
          .contentShape(shape)
          .accessibilityElement(children: .contain)
          .accessibilityAction(.escape) { model.dismiss() }
          .padding(SheetModel.margin)
          .offset(y: max(0, low - shown))
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottom)
      .background(BayColor.backdrop.opacity(low > 0 ? min(1, max(0, shown / low)) : 0).ignoresSafeArea())
      .opacity(model.opacity)
      .onAppear { model.layout(room: area.size.height) }
      .onChange(of: area.size.height) { model.layout(room: $0) }
    }
    .ignoresSafeArea(.container)
  }

  private var shape: RoundedRectangle { RoundedRectangle(cornerRadius: Radius.sheet, style: .continuous) }
}
