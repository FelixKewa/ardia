import ArdiaDesign
import SwiftUI
import UIKit

@MainActor
final class StageBackdrop {
  private let view = UIVisualEffectView(effect: nil)
  private var animator: UIViewPropertyAnimator?
  private(set) var isShown = false

  init() {
    view.isUserInteractionEnabled = false
    view.accessibilityElementsHidden = true
    view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
  }

  var isAttached: Bool { view.window != nil && pending == nil }

  func attach(to host: UIView, style: UIUserInterfaceStyle) {
    view.overrideUserInterfaceStyle = style
    if view.superview !== host {
      view.removeFromSuperview()
      view.frame = host.bounds
      host.insertSubview(view, at: 0)
    }
    if isShown, animator == nil, view.window != nil, let pending { run(pending) }
  }

  private var pending: (spring: Spring, reduced: Bool)?

  func show(_ shown: Bool, on spring: Spring, reduced: Bool) {
    guard shown != isShown else { return }
    isShown = shown
    if let animator, animator.state == .active {
      animator.pauseAnimation()
      animator.isReversed = !shown
      animator.startAnimation()
      return
    }
    guard shown else {
      pending = nil
      view.effect = nil
      return
    }
    pending = (spring, reduced)
    guard view.window != nil else { return }
    run((spring, reduced))
  }

  private func run(_ timing: (spring: Spring, reduced: Bool)) {
    pending = nil
    let shape = timing.reduced ? Motion.stageReduced : Self.ramp(over: timing.spring)
    let animator = UIViewPropertyAnimator(duration: shape.duration, timingParameters: UICubicTimingParameters(controlPoint1: shape.start, controlPoint2: shape.end))
    animator.addAnimations { [view] in view.effect = UIBlurEffect(style: .systemThickMaterial) }
    animator.pausesOnCompletion = true
    animator.startAnimation()
    self.animator = animator
  }

  private static func ramp(over spring: Spring) -> ArdiaDesign.MotionCurve {
    ArdiaDesign.MotionCurve(0.35, 0, 0.25, 1, duration: spring.time(toReach: Self.rampReach))
  }

  private static let rampReach: CGFloat = 0.95

  func clear() {
    isShown = false
    pending = nil
    if let animator, animator.state == .active {
      animator.stopAnimation(true)
    }
    animator = nil
    view.effect = nil
    view.removeFromSuperview()
  }
}
