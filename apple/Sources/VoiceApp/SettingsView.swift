import SwiftUI
import SymairaTheme
import VoiceKit

/// Settings (⌘,): appearance, where the command line tool is, and whether everything it needs
/// is in place.
struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @AppStorage(Preference.appearance) private var appearance: SymairaAppearance = .system
    @AppStorage(Preference.toolPath) private var toolPath = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SymairaSpacing.large) {
                SymairaFormSection(L("Appearance")) {
                    SymairaFormRow(L("Appearance")) {
                        SymairaAppearancePicker(selection: $appearance)
                    }
                }
                SymairaFormSection(
                    L("Command Line Tool"),
                    footer: L("The app does all its work through symsound. Leave the path empty to find it in the app, in ~/.local/bin or through Homebrew.")
                ) {
                    SymairaFormRow(
                        L("Path"), description: model.client?.executable.path ?? L("Not found.")
                    ) {
                        TextField(L("Auto-detect"), text: $toolPath)
                            .textFieldStyle(.symaira)
                            .frame(width: 280)
                            .onSubmit { model.locateTool() }
                    }
                }
                SymairaFormSection(L("Setup"), footer: L("What symsound doctor reports about models, tools and voices.")) {
                    if let doctor = model.doctor {
                        ForEach(Array(doctor.findings.enumerated()), id: \.offset) { index, finding in
                            if index > 0 { SymairaFormDivider() }
                            SymairaFormRow(finding.name, description: finding.hint.map { "\(finding.detail)\n\($0)" } ?? finding.detail) {
                                SymairaStatusLabel(label(finding.state), tone: tone(finding.state))
                            }
                        }
                    } else if model.client == nil {
                        SymairaNotice(message: L("The symsound command line tool was not found. Set its path in Settings."), tone: .critical)
                    } else {
                        SymairaLoadingState(L("Checking setup…"))
                    }
                }
            }
            .padding(SymairaSpacing.xLarge)
        }
    }

    private func label(_ state: String) -> String {
        switch state {
        case "ok": L("In Place")
        case "warn": L("Optional")
        default: L("Missing")
        }
    }

    private func tone(_ state: String) -> SymairaTone {
        switch state {
        case "ok": .positive
        case "warn": .warning
        default: .critical
        }
    }
}
