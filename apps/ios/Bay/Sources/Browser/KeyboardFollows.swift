import SwiftUI

/// Puts the keyboard away as a list is scrolled.
struct KeyboardFollows: ViewModifier {
  func body(content: Content) -> some View {
    if #available(iOS 16, *) { content.scrollDismissesKeyboard(.immediately) } else { content }
  }
}
