import AppKit
import SwiftUI
import SymairaTheme
import SymairaUpdateCheck
import VoiceKit

/// Settings (⌘,): appearance, where the command line tool is, whether everything it needs
/// is in place, and in-app updates.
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
            updatesSection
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
                if model.client == nil {
                    SymairaNotice(message: L("The symsound command line tool was not found. Set its path in Settings."), tone: .critical)
                } else {
                    switch model.doctorState {
                    case .loaded(let doctor):
                        ForEach(Array(doctor.findings.enumerated()), id: \.offset) { _, finding in
                            VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
                                LabeledContent {
                                    SymairaStatusLabel(Self.label(finding), tone: Self.tone(finding))
                                        .accessibilityHidden(true)
                                } label: {
                                    Text(Self.title(finding.name))
                                    Text(finding.detail)
                                        .symairaText(.caption)
                                        .foregroundStyle(SymairaTokens.ink2)
                                    if let hint = Self.hint(finding) {
                                        Text(hint)
                                            .symairaText(.caption)
                                            .foregroundStyle(SymairaTokens.ink3)
                                    }
                                }
                                .accessibilityElement(children: .combine)
                                .accessibilityValue(Self.label(finding))
                                if Self.showsOpenVoices(finding) {
                                    HStack {
                                        Spacer()
                                        Button(L("Open Voices")) { model.destination = .voices }
                                            .symairaButtonStyle(.secondary)
                                    }
                                }
                            }
                        }
                    case .failed(let message):
                        SymairaNotice(message: message, tone: .critical)
                    case .idle, .loading:
                        ProgressView(L("Checking setup…"))
                    }
                    HStack {
                        Spacer()
                        Button(L("Check Again")) { Task { await model.refreshDoctor() } }
                            .symairaButtonStyle(.secondary)
                            .disabled(isCheckingDoctor)
                    }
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

    private var updatesSection: some View {
        let updates = model.updates
        return Section {
            LabeledContent(L("Version")) {
                Text(verbatim: updates.currentVersion)
                    .symairaText(.body)
                    .textSelection(.enabled)
            }
            Toggle(
                L("Check for Updates Automatically"),
                isOn: Binding(get: { updates.autoCheckEnabled }, set: { updates.autoCheckEnabled = $0 })
            )
            LabeledContent {
                updateActions(updates)
            } label: {
                Text(L("Updates"))
                Text(updateStatusText(updates))
            }
            if updates.isInstalling {
                ProgressView(value: updates.installProgress) {
                    Text(L("Downloading and verifying update…"))
                }
            }
            if updates.isHomebrewInstalled {
                SymairaNotice(
                    message: L("Installed via Homebrew. Run %@ to update.", SoundworksUpdatePolicy.brewUpgradeCommand),
                    tone: .informative
                )
            }
            if let error = updates.installError {
                SymairaNotice(message: error, tone: .critical)
            }
        } header: {
            Text(L("About & Updates"))
        } footer: {
            Text(L("Direct downloads verify the published checksum and signature before replacing the app."))
        }
    }

    @ViewBuilder
    private func updateActions(_ updates: UpdateModel) -> some View {
        if updates.isInstalling {
            EmptyView()
        } else if case .readyToRelaunch = updates.status {
            Button(L("Relaunch")) { updates.relaunch() }
                .symairaButtonStyle(.primary)
        } else if case .available(let release) = updates.status {
            HStack(spacing: SymairaSpacing.small) {
                Button(L("Skip Version")) { updates.skip(release) }
                    .symairaButtonStyle(.secondary)
                if updates.canSelfUpdate {
                    Button(L("Install Update")) { Task { await updates.install(release) } }
                        .symairaButtonStyle(.primary)
                } else {
                    Button(L("Open Release Page")) {
                        NSWorkspace.shared.open(URL(string: release.htmlURL) ?? SoundworksUpdatePolicy.releasePageURL)
                    }
                    .symairaButtonStyle(.secondary)
                }
            }
        } else {
            Button(L("Check for Updates")) { Task { await updates.checkForUpdates() } }
                .symairaButtonStyle(.secondary)
                .disabled(updates.isChecking)
        }
    }

    private func updateStatusText(_ updates: UpdateModel) -> String {
        if updates.isChecking { return L("Checking for updates…") }
        switch updates.status {
        case .unknown:
            return L("Not checked yet.")
        case .upToDate:
            return L("Symaira Soundworks is up to date.")
        case .available(let release):
            return L("Version %@ is available.", SoundworksUpdatePolicy.displayVersion(fromTag: release.tagName))
        case .skipped(let release):
            return L("Version %@ was skipped.", SoundworksUpdatePolicy.displayVersion(fromTag: release.tagName))
        case .installing:
            return L("Downloading and verifying update…")
        case .readyToRelaunch:
            return L("Update installed. Relaunch to use the new version.")
        case .error(let message):
            return L("Could not check for updates: %@", message)
        }
    }

    private var isCheckingDoctor: Bool {
        if case .loading = model.doctorState { true } else { false }
    }

    /// Localised title of a doctor finding; an unknown name keeps the tool's key.
    static func title(_ name: String) -> String {
        switch name {
        case "config": L("Configuration")
        case "engine": L("Voice Worker")
        case "model: voice": L("Voice Model")
        case "model: listener": L("Listener")
        case "model: aligner": L("Aligner")
        case "model: sound": L("Sound Model")
        case "tool": L("Audio Tool")
        case "voices": L("Voices")
        case "provider": L("Provider")
        case "llm": L("Language Model")
        default: name
        }
    }

    /// A shell hint is shown only where the app has no action of its own for the finding.
    static func hint(_ finding: DoctorFinding) -> String? {
        showsOpenVoices(finding) ? nil : finding.hint
    }

    /// An empty voice library is handled on the Voices page, not in a shell.
    static func showsOpenVoices(_ finding: DoctorFinding) -> Bool {
        finding.name == "voices" && finding.detail == "the voice library is empty"
    }

    /// A warning needs attention only when the tool says it is not optional; older tools do not say.
    static func label(_ finding: DoctorFinding) -> String {
        switch finding.state {
        case "ok": L("In Place")
        case "warn": finding.optional == false ? L("Needs Attention") : L("Optional")
        default: L("Missing")
        }
    }

    static func tone(_ finding: DoctorFinding) -> SymairaTone {
        switch finding.state {
        case "ok": .positive
        case "warn": finding.optional == true ? .neutral : .warning
        default: .critical
        }
    }
}
