import AVFoundation
import SwiftUI
import SymairaTheme
import UniformTypeIdentifiers
import VoiceKit

// Screen card
// Destination: Voices, second of three.
// Job: add a voice to speak with. Primary action: Add Voice.
// Data: `symsound voice list`; read when the page opens and after a voice was added.
// States: loading, error with Retry (also when the tool is missing), empty with the way to a voice.
// Density: prose column of cards. Platform: macOS. Keys: none.

/// The voice library: every voice scripts can name, with a sample to listen to.
struct VoicesPage: View {
    @Environment(AppModel.self) private var model
    @State private var adding = false
    @State private var speaking: String?
    @State private var problem: String?
    @State private var sample: AVAudioPlayer?

    var body: some View {
        SymairaPage(title: L("Voices"), subtitle: L("Voices that scripts can speak with")) {
            Button(L("Add Voice…")) { adding = true }
                .symairaButtonStyle(.primary)
                .disabled(model.client == nil)
        } content: {
            if let problem {
                SymairaNotice(message: problem, tone: .critical, onDismiss: { self.problem = nil })
            }
            SymairaPageState(
                state: model.voices, loading: L("Loading voices…"), retry: { Task { await model.loadVoices() } }
            ) { voices in
                if voices.isEmpty {
                    SymairaPageEmpty(
                        icon: .microphone, title: L("No Voices"),
                        message: L("Add a voice from a short recording, or describe a new one.")
                    )
                } else {
                    VStack(spacing: SymairaSpacing.medium) {
                        ForEach(voices) { voice in card(voice) }
                    }
                }
            }
        }
        .task { await model.loadVoices() }
        .sheet(isPresented: $adding) { AddVoiceSheet(isPresented: $adding) }
    }

    private func card(_ voice: VoiceEntry) -> some View {
        HStack(alignment: .center, spacing: SymairaSpacing.medium) {
            VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
                HStack(spacing: SymairaSpacing.small) {
                    Text(voice.name)
                        .symairaText(.heading)
                        .foregroundStyle(SymairaTokens.ink)
                    if let language = voice.language {
                        SymairaBadge(language == "en" ? L("English") : language == "de" ? L("German") : language)
                    }
                    if voice.default { SymairaBadge(L("Default"), tone: .informative, icon: .confirm) }
                }
                Text(voice.design ?? voice.description)
                    .symairaText(.body)
                    .foregroundStyle(SymairaTokens.ink2)
                if voice.design != nil {
                    Text(voice.description)
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                }
            }
            Spacer()
            Button(speaking == voice.name ? L("Speaking…") : L("Play Sample")) { play(voice) }
                .symairaButtonStyle(.secondary)
                .frame(minWidth: 130)
                .disabled(speaking != nil)
        }
        .symairaCard()
        .contextMenu {
            Button(L("Play Sample")) { play(voice) }
                .disabled(speaking != nil)
        }
    }

    private func play(_ voice: VoiceEntry) {
        speaking = voice.name
        problem = nil
        Task {
            defer { speaking = nil }
            do {
                let file = try await model.sample(of: voice)
                sample = try AVAudioPlayer(contentsOf: file)
                sample?.play()
            } catch {
                problem = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            }
        }
    }
}

/// Adds a voice: cloned from a recording, or designed from a description.
private struct AddVoiceSheet: View {
    private enum Source: Hashable { case recording, description }

    @Environment(AppModel.self) private var model
    @Binding var isPresented: Bool
    @State private var name = ""
    @State private var source = Source.recording
    @State private var recording: URL?
    @State private var design = ""
    @State private var language = "de"
    @State private var working = false
    @State private var problem: String?

    private var nameIsValid: Bool {
        !name.isEmpty && name.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }
    }

    private var canAdd: Bool {
        nameIsValid && !working
            && (source == .recording ? recording != nil : !design.trimmingCharacters(in: .whitespaces).isEmpty)
    }

    var body: some View {
        SymairaSheetScaffold(
            title: L("Add Voice"), dismiss: { isPresented = false },
            primaryTitle: working ? L("Adding Voice…") : L("Add Voice"), primaryDisabled: !canAdd, primary: add
        ) {
            if let problem {
                SymairaNotice(message: problem, tone: .critical)
            }
            SymairaFormSection {
                SymairaFormRow(L("Name"), description: L("How scripts call the voice, e.g. @anna.")) {
                    TextField("anna", text: $name)
                        .textFieldStyle(.symaira)
                        .frame(width: 220)
                }
                if !name.isEmpty, !nameIsValid {
                    Text(L("Use letters, digits, - and _ only."))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.critical)
                }
                SymairaFormDivider()
                SymairaFormRow(L("Source")) {
                    SymairaSegmentedControl(
                        L("Source"), selection: $source,
                        options: [
                            (value: Source.recording, label: L("Recording")),
                            (value: Source.description, label: L("Description")),
                        ])
                }
                SymairaFormDivider()
                if source == .recording {
                    SymairaFormRow(
                        L("Recording"),
                        description: recording?.lastPathComponent ?? L("5 to 30 seconds of clean speech. It is transcribed on this Mac.")
                    ) {
                        Button(L("Choose Recording…"), action: chooseRecording)
                            .symairaButtonStyle(.secondary)
                    }
                } else {
                    SymairaFormRow(L("Description"), description: L("What the new voice sounds like.")) {
                        TextField(L("e.g. ältere Frau, warm, ruhig"), text: $design)
                            .textFieldStyle(.symaira)
                            .frame(width: 280)
                    }
                }
                SymairaFormDivider()
                SymairaFormRow(L("Language")) {
                    SymairaSegmentedControl(
                        L("Language"), selection: $language,
                        options: [(value: "de", label: L("German")), (value: "en", label: L("English"))])
                }
            }
        }
        .frame(width: 600, height: 520)
    }

    private func chooseRecording() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.audio]
        if panel.runModal() == .OK { recording = panel.url }
    }

    private func add() {
        working = true
        problem = nil
        Task {
            problem = await model.addVoice(
                name: name, recording: source == .recording ? recording : nil,
                design: source == .description ? design : nil, language: language)
            working = false
            if problem == nil { isPresented = false }
        }
    }
}
