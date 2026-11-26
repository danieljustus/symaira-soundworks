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
        Form {
            Section(L("Appearance")) {
                LabeledContent(L("Appearance")) {
                    SymairaAppearancePicker(selection: $appearance).fixedSize().symairaFormRowControl()
                }
            }
            Section {
                LabeledContent {
                    TextField(L("Path"), text: $toolPath, prompt: Text(L("Auto-detect")))
                        .labelsHidden()
                        .frame(width: 280)
                        .accessibilityLabel(L("Path"))
                        .onSubmit { model.locateTool() }
                } label: {
                    Text(L("Path"))
                    Text(model.client?.executable.path ?? L("Not found."))
                }
            } header: {
                Text(L("Command Line Tool"))
            } footer: {
                Text(L("The app does all its work through symsound. Leave the path empty to find it in the app, in ~/.local/bin or through Homebrew."))
            }
            Section {
                if let doctor = model.doctor {
                    ForEach(Array(doctor.findings.enumerated()), id: \.offset) { _, finding in
                        LabeledContent {
                            SymairaStatusLabel(label(finding.state), tone: tone(finding.state))
                        } label: {
                            Text(finding.name)
                            Text(finding.hint.map { "\(finding.detail)\n\($0)" } ?? finding.detail)
                        }
                    }
                } else if model.client == nil {
                    SymairaNotice(message: L("The symsound command line tool was not found. Set its path in Settings."), tone: .critical)
                } else {
                    ProgressView(L("Checking setup…"))
                }
            } header: {
                Text(L("Setup"))
            } footer: {
                Text(L("What symsound doctor reports about models, tools and voices."))
            }
        }
        .formStyle(.grouped)
        .symairaControlTier(.workbench)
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
