import SwiftUI
import SymairaTheme

extension View {
    /// The form of a sheet: grouped rows, which are tools (workbench tier; the sheet footer is the
    /// page tier, CTRL-1), and above them the problem of the last action until it is dismissed.
    func sheetForm(problem: Binding<String?>) -> some View {
        formStyle(.grouped)
            .symairaControlTier(.workbench)
            .safeAreaInset(edge: .top) {
                if let message = problem.wrappedValue {
                    SymairaNotice(message: message, tone: .critical, onDismiss: { problem.wrappedValue = nil })
                        .padding([.horizontal, .top], SymairaSpacing.large)
                }
            }
    }
}
