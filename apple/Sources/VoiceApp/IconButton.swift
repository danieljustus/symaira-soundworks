import SwiftUI
import SymairaTheme

/// The native icon button of the UI catalog (E04): an icon-only label on a round glass button.
/// Callers add `.help` with the shortcut, as the label alone does not show one.
struct IconButton: View {
    let title: String
    let icon: SymairaIcon
    let action: () -> Void

    init(_ title: String, icon: SymairaIcon, action: @escaping () -> Void) {
        self.title = title
        self.icon = icon
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            // ponytail: Image(symairaIcon:) instead of Label(_:symairaIcon:): a glass button on
            // macOS draws no SymairaIconView, only an Image (as in menus and tab bars).
            Label { Text(title) } icon: { Image(symairaIcon: icon, size: 16) }
                .labelStyle(.iconOnly)
        }
        .symairaButtonStyle(.toolbar)
        .buttonBorderShape(.circle)
        .accessibilityLabel(title)
    }
}
