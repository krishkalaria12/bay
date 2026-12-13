import UIKit

/// UIRefreshControl owns the drag threshold, inset and bounce. This noninteractive overlay draws only
/// the feedback, so the web page keeps its normal scrolling and VoiceOver refresh action.
final class RefreshDrop: UIView {
  private let neck = CAShapeLayer()
  private let bead = UIView()
  private let spinner = UIActivityIndicatorView(style: .medium)
  private var detached = false
  private let sweep = CALayer()
  var showingDrop: Bool { !bead.isHidden }

  init() {
    super.init(frame: .zero)
    isUserInteractionEnabled = false
    accessibilityElementsHidden = true
    bead.isHidden = true
    sweep.opacity = 0
    sweep.backgroundColor = UIColor.white.cgColor
    sweep.shadowOpacity = 0.18
    sweep.shadowRadius = 3
    sweep.shadowOffset = CGSize(width: 0, height: 1)
    layer.addSublayer(sweep)
    neck.actions = ["hidden": NSNull(), "path": NSNull()]
    neck.fillColor = UIColor.black.cgColor
    layer.addSublayer(neck)
    bead.bounds = CGRect(x: 0, y: 0, width: 38, height: 38)
    bead.layer.cornerRadius = 19
    bead.layer.shadowOpacity = 0.12
    bead.layer.shadowRadius = 4
    bead.layer.shadowOffset = CGSize(width: 0, height: 1)
    addSubview(bead)
    spinner.center = CGPoint(x: 19, y: 19)
    bead.addSubview(spinner)
  }

  @available(*, unavailable)
  required init?(coder: NSCoder) { fatalError() }

  /// After a reload the spinner lifts, flattens under the camera, then spreads to both edges.
  /// Animate independently of WebKit's bounce, which ends before the highlight fades.
  func finish(completed: Bool) {
    let animate = completed && detached && !UIAccessibility.isReduceMotionEnabled
    let startY = bead.center.y
    update(pull: 0, refreshing: false)
    guard animate else { return }

    let height: [CGFloat] = [38, 18, 7, 6, 6, 2]
    let width: [CGFloat] = [38, 18, 28, bounds.width * 0.8, bounds.width, bounds.width]
    let frames: [NSNumber] = [0, 0.24, 0.38, 0.58, 0.72, 1]
    func track(_ key: String, _ values: [CGFloat]) -> CAKeyframeAnimation {
      let animation = CAKeyframeAnimation(keyPath: key)
      animation.keyTimes = frames
      animation.values = values
      animation.duration = 0.7
      return animation
    }
    let group = CAAnimationGroup()
    group.duration = 0.7
    group.animations = [
      track("position.y", [startY, 4, 3, 3, 3, 1]),
      track("bounds.size.width", width),
      track("bounds.size.height", height),
      track("cornerRadius", height.map { $0 / 2 }),
      track("opacity", [0.94, 0.56, 0.68, 0.88, 0.8, 0]),
    ]
    sweep.position = CGPoint(x: bounds.midX, y: 0)
    sweep.add(group, forKey: "finish")
  }

  func update(pull: CGFloat, refreshing: Bool) {
    sweep.removeAnimation(forKey: "finish")
    guard pull > 0 || refreshing else {
      bead.isHidden = true
      neck.path = nil
      spinner.stopAnimating()
      detached = false
      return
    }
    bead.isHidden = false
    let reduced = UIAccessibility.isReduceMotionEnabled
    // Only reach into the centre of a tall portrait safe area. On other layouts emerge at the page edge.
    let top = window?.safeAreaInsets.top ?? 0
    let island = top >= 54 && abs(convert(.zero, to: window).y - top) < 2
    let attached = !refreshing && !reduced && island
    let anchor: CGFloat = attached ? -13 : 0
    let x = bounds.midX
    let progress = min(1, pull / 82)
    let y = attached ? anchor - 19 + min(pull * 0.75, 70) : min(40, max(refreshing ? 24 : 0, pull / 2))
    let releasing = refreshing && !detached
    detached = refreshing
    let radius = refreshing ? 19 : min(19, pull * 0.48)
    bead.center = CGPoint(x: x, y: y)
    bead.transform = CGAffineTransform(scaleX: radius / 19, y: radius / 19)
    bead.alpha = refreshing ? 1 : min(1, max(0, (pull - 10) / 24))
    bead.layer.shadowOpacity = attached ? 0 : 0.12
    if releasing && neck.path != nil && !reduced {
      var collapse = CGAffineTransform(a: 1, b: 0, c: 0, d: 0, tx: 0, ty: -15)
      let retract = CABasicAnimation(keyPath: "path")
      retract.fromValue = neck.path
      retract.toValue = neck.path?.copy(using: &collapse)
      retract.duration = 0.14
      neck.path = nil
      neck.add(retract, forKey: "retract")
    } else if !refreshing && (!attached || y <= anchor) {
      neck.path = nil
    } else if attached {
      // The sides pinch in as the drop gets heavier, meeting the circle tangent to its shoulders.
      let waist = 18 - 16 * progress
      let path = UIBezierPath()
      path.move(to: CGPoint(x: x - 30, y: anchor - 2))
      path.addCurve(to: CGPoint(x: x - radius, y: y),
                    controlPoint1: CGPoint(x: x - waist, y: anchor),
                    controlPoint2: CGPoint(x: x - waist, y: y - radius))
      path.addLine(to: CGPoint(x: x + radius, y: y))
      path.addCurve(to: CGPoint(x: x + 30, y: anchor - 2),
                    controlPoint1: CGPoint(x: x + waist, y: y - radius),
                    controlPoint2: CGPoint(x: x + waist, y: anchor))
      path.close()
      neck.path = path.cgPath
    }
    spinner.startAnimating()
    spinner.alpha = refreshing ? 1 : max(0, min(1, (progress - 0.4) * 2))
    let colors = {
      self.bead.backgroundColor = attached ? .black : .secondarySystemBackground
      self.spinner.color = attached ? .white : .label
    }
    if releasing && !reduced {
      UIView.animate(withDuration: 0.18, animations: colors)
    } else {
      colors()
    }
  }
}
