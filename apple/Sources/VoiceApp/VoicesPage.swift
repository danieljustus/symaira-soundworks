import AVFoundation
import SwiftUI
import SymairaTheme
import UniformTypeIdentifiers
import VoiceKit

// Screen card
// Destination: Voices, second of three.
// Job: make a voice to speak with: generate one from traits, clone one from a recording, or
//      import a voice file; listen, design again, export, remove. Primary action: Generate Voice.
// Data: `symsound voice list`; read when the page opens and after every change. Drafts from
//       `voice design` and `voice clone` live in the temporary directory until they are saved.
// States: loading, error with Retry (also when the tool is missing), empty with the three ways in.
// Density: prose column of cards. Platform: macOS. Keys: the menu has Generate, Clone, Import.

/// The voice library: every voice scripts can name, with a sample to listen to.
struct VoicesPage: View {
    @Environment(AppModel.self) private var model
    @State private var speaking: String?
    @State private var notice: Notice?
    @State private var sample: AVAudioPlayer?
    @State private var removing: VoiceEntry?

    var body: some View {
        @Bindable var model = model
        SymairaPage(title: L("Voices"), subtitle: L("Voices that scripts can speak with")) {
            HStack(spacing: SymairaSpacing.small) {
                Button(L("Import Voice…")) { model.chooseVoiceFile() }
                    .symairaButtonStyle(.secondary)
                Button(L("Clone Voice…")) { model.voiceSheet = .clone }
                    .symairaButtonStyle(.secondary)
                Button(L("Generate Voice…")) { model.voiceSheet = .design(nil) }
                    .symairaButtonStyle(.primary)
            }
            .disabled(model.client == nil)
        } content: {
            if let notice {
                SymairaNotice(message: notice.message, tone: notice.tone, onDismiss: { self.notice = nil })
            }
            SymairaPageState(
                state: model.voices, loading: L("Loading voices…"), retry: { Task { await model.loadVoices() } }
            ) { voices in
                if voices.isEmpty {
                    SymairaPageEmpty(
                        icon: .microphone, title: L("No Voices"),
                        message: L("Generate a voice from a description, clone one from a short recording, or import a voice file.")
                    )
                } else {
                    VStack(spacing: SymairaSpacing.medium) {
                        ForEach(voices) { voice in card(voice) }
                    }
                }
            }
        }
        .task { await model.loadVoices() }
        .sheet(item: $model.voiceSheet) { sheet in
            switch sheet {
            case .design(let voice): VoiceDesigner(editing: voice)
            case .clone: CloneVoiceSheet()
            case .importing(let file): ImportVoiceSheet(file: file)
            }
        }
        .confirmationDialog(
            L("Remove the voice %@?", removing?.name ?? ""),
            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }),
            presenting: removing
        ) { voice in
            Button(L("Remove Voice"), role: .destructive) { remove(voice) }
            Button(L("Cancel"), role: .cancel) {}
        } message: { _ in
            Text(L("Scripts that use it cannot be rendered until their speaker gets another voice. Export it first to keep a copy."))
        }
    }

    private func card(_ voice: VoiceEntry) -> some View {
        HStack(alignment: .center, spacing: SymairaSpacing.medium) {
            VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
                HStack(spacing: SymairaSpacing.small) {
                    Text(voice.name)
                        .symairaText(.heading)
                        .foregroundStyle(SymairaTokens.ink)
                    if let kind = VoiceText.kind(voice.kind) { SymairaBadge(kind) }
                    if let language = voice.language {
                        SymairaBadge(language == "en" ? L("English") : language == "de" ? L("German") : language)
                    }
                    if voice.default { SymairaBadge(L("Default"), tone: .neutral, icon: .confirm) }
                }
                if let about = voice.about {
                    Text(about)
                        .symairaText(.body)
                        .foregroundStyle(SymairaTokens.ink)
                }
                Text(voice.design ?? voice.description)
                    .symairaText(voice.about == nil ? .body : .caption)
                    .foregroundStyle(voice.about == nil ? SymairaTokens.ink2 : SymairaTokens.ink3)
                if voice.design != nil, voice.about == nil {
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
            Menu {
                actions(voice)
            } label: {
                Image(symairaIcon: .more, size: 18)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel(L("More Actions for %@", voice.name))
            .help(L("More Actions"))
        }
        .symairaCard()
        .contextMenu {
            Button(L("Play Sample")) { play(voice) }
                .disabled(speaking != nil)
            actions(voice)
        }
    }

    @ViewBuilder private func actions(_ voice: VoiceEntry) -> some View {
        if voice.kind == "designed" {
            Button(L("Generate Again…")) { model.voiceSheet = .design(voice) }
        }
        Button(L("Export…")) { export(voice) }
        Divider()
        Button(L("Remove…"), role: .destructive) { removing = voice }
    }

    private func play(_ voice: VoiceEntry) {
        speaking = voice.name
        notice = nil
        Task {
            defer { speaking = nil }
            do {
                let file = try await model.sample(of: voice)
                sample = try AVAudioPlayer(contentsOf: file)
                sample?.play()
            } catch {
                notice = Notice(message: (error as? LocalizedError)?.errorDescription ?? error.localizedDescription, tone: .critical)
            }
        }
    }

    private func export(_ voice: VoiceEntry) {
        Task {
            if let result = await model.exportVoice(voice) { notice = result }
        }
    }

    private func remove(_ voice: VoiceEntry) {
        Task {
            if let problem = await model.removeVoice(voice) {
                notice = Notice(message: problem, tone: .critical)
            } else {
                notice = Notice(message: L("Removed the voice %@.", voice.name), tone: .positive)
            }
        }
    }
}

/// Words and checks the voice sheets share.
enum VoiceText {
    static func kind(_ kind: String?) -> String? {
        switch kind {
        case "designed": L("Generated")
        case "cloned": L("Cloned")
        case "cloud": L("Cloud")
        default: nil
        }
    }

    /// A library name: letters, digits, - and _ (the tool checks it again).
    static func isValidName(_ name: String) -> Bool {
        !name.isEmpty && name.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }
    }

    /// A library name made from a file name: lower case, everything else becomes -.
    static func name(from text: String) -> String {
        let mapped = text.lowercased().map { $0.isLetter || $0.isNumber || $0 == "_" ? $0 : "-" }
        return String(mapped).split(separator: "-").joined(separator: "-")
    }

    static func message(_ error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }
}

/// Name, language and purpose of a voice that is about to go into the library.
struct VoiceIdentityRows: View {
    @Binding var name: String
    @Binding var about: String
    /// The name belongs to another voice of the library.
    let taken: Bool
    /// Saving replaces this voice (designing an existing voice again).
    var replaces: String?

    var body: some View {
        TextField(text: $name, prompt: Text("anna")) {
            Text(L("Name"))
            Text(L("How scripts call the voice, e.g. @anna."))
        }
        .accessibilityLabel(L("Name"))
        if !name.isEmpty, !VoiceText.isValidName(name) {
            Text(L("Use letters, digits, - and _ only."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.critical)
        } else if taken {
            Text(L("A voice of this name is in the library. Choose another name."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.critical)
        } else if let replaces {
            Text(L("Saving replaces the voice %@.", replaces))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.warning)
        }
        TextField(text: $about, prompt: Text(L("Purpose"))) {
            Text(L("Purpose"))
            Text(L("Optional, e.g. Narrator for children's books. Shown in the library and kept in the voice file."))
        }
        .accessibilityLabel(L("Purpose"))
    }
}

/// A voice cloned from a recording: transcribe, check the transcript, listen, save.
struct CloneVoiceSheet: View {
    private enum Work { case transcribing, speaking, saving }

    @Environment(AppModel.self) private var model
    @State private var name = ""
    @State private var about = ""
    @State private var language = "de"
    @State private var recording: URL?
    @State private var draft: VoiceDraft?
    @State private var transcript = ""
    @State private var testText = ""
    @State private var work: Work?
    @State private var problem: String?
    @State private var player: AVAudioPlayer?

    private var names: [String] {
        if case .loaded(let voices) = model.voices { voices.map(\.name) } else { [] }
    }

    private var taken: Bool { names.contains(name.lowercased()) }

    private var canSave: Bool {
        VoiceText.isValidName(name) && !taken && draft != nil && work == nil
            && !transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent {
                        HStack(spacing: SymairaSpacing.small) {
                            if let recording {
                                IconButton(L("Play Recording"), icon: .play) { play(recording) }
                                    .help(L("Play Recording"))
                            }
                            Button(recording == nil ? L("Choose Recording…") : L("Choose Another…"), action: chooseRecording)
                                .symairaButtonStyle(.secondary)
                        }
                    } label: {
                        Text(L("Recording"))
                        Text(recording?.lastPathComponent ?? L("WAV, M4A, MP3 or AIFF."))
                    }
                    LabeledContent(L("Language")) {
                        SymairaSegmentedControl(
                            L("Language"), selection: $language, options: [("de", L("German")), ("en", L("English"))])
                            .symairaFormRowControl()
                    }
                } header: {
                    Text(L("Recording"))
                } footer: {
                    Text(L("5 to 30 seconds of one person speaking clearly, without music. Clone only voices you may use."))
                }
                if work == .transcribing {
                    Section { ProgressRow(text: L("Transcribing the recording on this Mac…")) }
                }
                if let draft {
                    Section {
                        TextField(L("Transcript"), text: $transcript, axis: .vertical)
                            .labelsHidden()
                            .lineLimit(3...8)
                            .accessibilityLabel(L("Transcript"))
                        Text(L("%@ of recording.", SoundText.seconds(draft.seconds)))
                            .symairaText(.caption)
                            .foregroundStyle(SymairaTokens.ink3)
                        ForEach(draft.notes, id: \.self) { note in
                            Text(note)
                                .symairaText(.caption)
                                .foregroundStyle(SymairaTokens.warning)
                        }
                    } header: {
                        Text(L("Transcript"))
                    } footer: {
                        Text(L("What is said in the recording, word for word. The voice continues from it, so a wrong word changes how it speaks."))
                    }
                    Section {
                        TextField(
                            L("Sentence to try"), text: $testText,
                            prompt: Text(L("e.g. Good morning, this is how this voice sounds.")), axis: .vertical
                        )
                        .labelsHidden()
                        .lineLimit(1...3)
                        .accessibilityLabel(L("Sentence to try"))
                        HStack {
                            Button(work == .speaking ? L("Speaking…") : L("Listen")) { listen() }
                                .symairaButtonStyle(.secondary)
                                .disabled(work != nil)
                            if work == .speaking {
                                ProgressView().controlSize(.small).accessibilityLabel(L("Speaking…"))
                            }
                        }
                    } header: {
                        Text(L("Try It"))
                    } footer: {
                        Text(L("The clone speaks a sentence of your own. Takes about half a minute, most of it loading the model."))
                    }
                    Section(L("Voice")) {
                        VoiceIdentityRows(name: $name, about: $about, taken: taken)
                    }
                }
            }
            .formStyle(.grouped)
            // Form rows are tools (workbench tier); the sheet footer is the page tier (CTRL-1).
            .symairaControlTier(.workbench)
            .safeAreaInset(edge: .top) {
                if let problem {
                    SymairaNotice(message: problem, tone: .critical, onDismiss: { self.problem = nil })
                        .padding([.horizontal, .top], SymairaSpacing.large)
                }
            }
            .navigationTitle(L("Clone Voice"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel"), action: close)
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(work == .saving ? L("Saving Voice…") : L("Save Voice"), action: save)
                        .symairaButtonStyle(.primary)
                        .disabled(!canSave)
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 640, height: 720)
        .onChange(of: language) { _, _ in if recording != nil { transcribe() } }
        .onDisappear { player?.stop() }
    }

    private func chooseRecording() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.audio]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        recording = url
        if name.isEmpty { name = VoiceText.name(from: url.deletingPathExtension().lastPathComponent) }
        transcribe()
    }

    private func transcribe() {
        guard let recording else { return }
        work = .transcribing
        problem = nil
        draft = nil
        Task {
            defer { work = nil }
            do {
                let made = try await model.cloneVoice(recording: recording, refText: nil, language: language)
                draft = made
                transcript = made.refText ?? ""
            } catch {
                problem = VoiceText.message(error)
            }
        }
    }

    /// The draft with the transcript as it stands; an edited transcript makes a new draft
    /// (converting only, no listening).
    private func currentDraft() async throws -> VoiceDraft? {
        guard let recording, let draft else { return nil }
        let text = transcript.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if text == draft.refText { return draft }
        let made = try await model.cloneVoice(recording: recording, refText: text, language: language)
        self.draft = made
        return made
    }

    private func listen() {
        work = .speaking
        problem = nil
        let text = testText.trimmingCharacters(in: .whitespacesAndNewlines)
        let sentence = text.isEmpty ? (language == "en"
            ? "Good morning. This is how this voice sounds, calm and clear."
            : "Guten Morgen. So klingt diese Stimme, ruhig und deutlich.") : text
        Task {
            defer { work = nil }
            do {
                guard let draft = try await currentDraft() else { return }
                play(try await model.sample(sentence, draft: draft.folder, language: language))
            } catch {
                problem = VoiceText.message(error)
            }
        }
    }

    private func save() {
        work = .saving
        problem = nil
        Task {
            defer { work = nil }
            do {
                guard let draft = try await currentDraft() else { return }
                problem = await model.saveVoice(name: name, draft: draft.folder, about: about, replace: false)
                if problem == nil { close() }
            } catch {
                problem = VoiceText.message(error)
            }
        }
    }

    private func play(_ file: URL) {
        player?.stop()
        player = try? AVAudioPlayer(contentsOf: file)
        player?.play()
    }

    private func close() {
        player?.stop()
        model.voiceSheet = nil
    }
}

/// Adds the voice of a `.symvoice` file under a name of the library.
struct ImportVoiceSheet: View {
    @Environment(AppModel.self) private var model
    let file: URL
    @State private var name: String
    @State private var replace = false
    @State private var working = false
    @State private var problem: String?

    init(file: URL) {
        self.file = file
        _name = State(initialValue: VoiceText.name(from: file.deletingPathExtension().lastPathComponent))
    }

    private var taken: Bool {
        if case .loaded(let voices) = model.voices { voices.contains { $0.name == name.lowercased() } } else { false }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    LabeledContent(L("File"), value: file.lastPathComponent)
                    TextField(text: $name, prompt: Text("anna")) {
                        Text(L("Name"))
                        Text(L("How scripts call the voice, e.g. @anna."))
                    }
                    .accessibilityLabel(L("Name"))
                    if !name.isEmpty, !VoiceText.isValidName(name) {
                        Text(L("Use letters, digits, - and _ only."))
                            .symairaText(.caption)
                            .foregroundStyle(SymairaTokens.critical)
                    }
                    if taken {
                        Toggle(isOn: $replace) {
                            Text(L("Replace"))
                            Text(L("A voice of this name is in the library. Replace it, or choose another name."))
                        }
                        .toggleStyle(.switch)
                        .tint(SymairaTokens.selected)
                        .accessibilityLabel(L("Replace"))
                    }
                } header: {
                    Text(L("Voice File"))
                } footer: {
                    Text(L("The file is checked before anything goes into the library: one recording, its transcript and how the voice was made."))
                }
            }
            .formStyle(.grouped)
            // Form rows are tools (workbench tier); the sheet footer is the page tier (CTRL-1).
            .symairaControlTier(.workbench)
            .safeAreaInset(edge: .top) {
                if let problem {
                    SymairaNotice(message: problem, tone: .critical, onDismiss: { self.problem = nil })
                        .padding([.horizontal, .top], SymairaSpacing.large)
                }
            }
            .navigationTitle(L("Import Voice"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel")) { model.voiceSheet = nil }
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(working ? L("Importing…") : L("Import Voice"), action: add)
                        .symairaButtonStyle(.primary)
                        .disabled(working || !VoiceText.isValidName(name) || (taken && !replace))
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 560, height: 420)
    }

    private func add() {
        working = true
        problem = nil
        Task {
            problem = await model.importVoice(file, name: name, replace: taken && replace)
            working = false
            if problem == nil { model.voiceSheet = nil }
        }
    }
}

/// A small spinner with what is being done, where the result will appear.
struct ProgressRow: View {
    let text: String
    var stop: (() -> Void)?

    var body: some View {
        HStack(spacing: SymairaSpacing.small) {
            ProgressView().controlSize(.small).accessibilityLabel(text)
            Text(text)
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink2)
            Spacer()
            if let stop {
                Button(L("Stop"), action: stop)
                    .symairaButtonStyle(.secondary)
            }
        }
    }
}
