import AVFoundation
import AppKit
import SwiftUI
import SymairaTheme
import VoiceKit

// Screen card (GUIDELINES section 2)
// Destination: Studio, sound marks of the open script.
// Job: change a music, ambience or effect mark, and try a description before it goes into the
//      script. Primary action of the window: Make Versions; then Use Version n.
// Data: the sound items of timeline.json; `symsound edit sound`, `symsound edit add-sound`,
//       `symsound sfx|music --takes` into a folder of its own in the temporary directory.
// States: mark not made yet (Render), making (progress), takes made (list), refusal (notice).

/// Names of the layers as the app says them.
enum SoundText {
    static func layer(_ layer: SoundLayer) -> String {
        switch layer {
        case .music: L("Music")
        case .ambience: L("Ambience")
        case .sfx: L("Sound Effect")
        }
    }

    static func seconds(_ value: Double) -> String {
        value == value.rounded() ? L("%d s", Int(value)) : String(format: "%.1f s", value)
    }
}

/// Valid clip lengths for Stable Audio 3 (beds reserve up to 2 s for loop crossfade).
enum SoundLengthValidation {
    static let minSeconds = 0.5
    static let maxEffectSeconds = 384.0
    static let maxBedSeconds = 382.0

    static func maxSeconds(isBed: Bool) -> Double {
        isBed ? maxBedSeconds : maxEffectSeconds
    }

    static func parse(_ text: String, isBed: Bool) -> Double? {
        let normalized = text.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(of: ",", with: ".")
        guard let value = Double(normalized), value.isFinite,
            (minSeconds...maxSeconds(isBed: isBed)).contains(value)
        else { return nil }
        return value
    }

    static func removeLabFolders(for takes: [ComposedTake]) {
        let folders = Set(takes.map { $0.url.deletingLastPathComponent().standardizedFileURL })
        for folder in folders {
            try? FileManager.default.removeItem(at: folder)
        }
    }
}

/// What can be changed about a sound mark. Every control sends one edit to the script.
struct SoundInspector: View {
    @Environment(AppModel.self) private var model
    let sound: SoundItem
    @State private var description: String
    @State private var seconds: String

    init(sound: SoundItem) {
        self.sound = sound
        _description = State(initialValue: sound.description)
        _seconds = State(initialValue: sound.seconds == sound.seconds.rounded() ? String(Int(sound.seconds)) : String(sound.seconds))
    }

    var body: some View {
        HStack {
            Text(L("%@ %d", SoundText.layer(sound.layer), sound.index))
                .symairaText(.heading)
                .foregroundStyle(SymairaTokens.ink)
            Spacer()
            if !sound.stop {
                IconButton(L("Play Sound"), icon: .play) { play() }
                    .help(L("Play Sound"))
                    .disabled(sound.status == .missing)
            }
        }
        if sound.stop {
            Text(L("%@ ends here.", SoundText.layer(sound.layer)))
                .symairaText(.body)
                .foregroundStyle(SymairaTokens.ink2)
        } else {
            Text(caption)
                .symairaText(.caption)
                .foregroundStyle(sound.status == .missing ? SymairaTokens.warning : SymairaTokens.ink3)

            SymairaFormDivider()
            SectionLabel(L("Description"))
            TextField(L("e.g. heavy wooden door creaks open"), text: $description, axis: .vertical)
                .textFieldStyle(.symaira)
                .lineLimit(2...6)
                .accessibilityLabel(L("Description"))
            Button(L("Change Description")) {
                model.changeSound(sound.index, SoundChange(description: description.trimmingCharacters(in: .whitespacesAndNewlines)))
            }
            .symairaButtonStyle(.secondary)
            .disabled(description == sound.description || description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Text(L("Describe the sound in English; the model understands English best."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)

            SymairaFormDivider()
            SectionLabel(L("Length"))
            HStack(spacing: SymairaSpacing.small) {
                TextField("4", text: $seconds)
                    .textFieldStyle(.symaira)
                    .frame(width: 70)
                    .onSubmit(applySeconds)
                    .accessibilityLabel(L("Length in seconds"))
                Text(L("s"))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
                Spacer()
                Button(L("Usual Length")) { model.changeSound(sound.index, SoundChange(seconds: 0)) }
                    .symairaButtonStyle(.secondary)
            }
            if SoundLengthValidation.parse(seconds, isBed: sound.layer.isBed) == nil {
                Text(L("Enter a length between 0.5 and %d seconds.", Int(SoundLengthValidation.maxSeconds(isBed: sound.layer.isBed))))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.critical)
            } else {
                Text(sound.layer.isBed
                    ? L("Length of the loop; the bed repeats until its next mark. Press Return to apply.")
                    : L("Between 0.5 and 384 seconds. Press Return to apply."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }

            SymairaFormDivider()
            SectionLabel(L("Level"))
            SymairaSegmentedControl(
                L("Level"),
                selection: Binding(get: { sound.gainDb }, set: { model.changeSound(sound.index, SoundChange(gainDb: $0)) }),
                options: [-12.0, -6, 0, 6].map { ($0, $0 == 0 ? L("Usual") : SoundChange.level($0)) })
            Text(sound.layer.isBed
                ? L("Against the usual level under speech. Music and ambience are turned down while someone speaks.")
                : L("Against the usual level of an effect next to the speech."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)

            if !sound.layer.isBed {
                SymairaFormDivider()
                SectionLabel(L("Place"))
                SymairaSegmentedControl(
                    L("Place"),
                    selection: Binding(get: { sound.under }, set: { model.changeSound(sound.index, SoundChange(under: $0)) }),
                    options: [(false, L("Speech Waits")), (true, L("Under Speech"))])
            }

            SymairaFormDivider()
            SectionLabel(L("Version"))
            HStack {
                Text(L("Version %d", sound.take))
                    .symairaText(.body)
                    .foregroundStyle(SymairaTokens.ink)
                Spacer()
                Button(L("Next Version")) { model.changeSound(sound.index, SoundChange(take: sound.take + 1)) }
                    .symairaButtonStyle(.secondary)
                    .help(L("Makes another version of this sound with the next render."))
            }
            Button(L("Try Versions…")) { model.soundLab = SoundLabRequest(mark: sound) }
                .symairaButtonStyle(.secondary)
                .help(L("Make several versions side by side and keep the one you like."))
        }

        SymairaFormDivider()
        Button(L("Remove Mark"), role: .destructive) { model.changeSound(sound.index, SoundChange(remove: true)) }
            .symairaButtonStyle(.secondary)
    }

    private var caption: String {
        let length = SoundText.seconds(sound.seconds)
        if sound.status == .missing { return L("%@, not made yet. Render to make it.", length) }
        if sound.layer.isBed { return L("%@ loop, runs until the next mark of its kind.", length) }
        return sound.under ? L("%@, under the next sentence.", length) : L("%@, the speech waits for it.", length)
    }

    private func applySeconds() {
        guard let value = SoundLengthValidation.parse(seconds, isBed: sound.layer.isBed) else { return }
        model.changeSound(sound.index, SoundChange(seconds: value))
    }

    private func play() {
        if let index = model.selection { model.play(item: index) }
    }
}

/// The window to try a description: makes a few versions, plays them, and keeps one for a mark
/// of the script or as a file.
struct SoundLab: View {
    @Environment(AppModel.self) private var model
    let request: SoundLabRequest

    @State private var layer: SoundLayer
    @State private var description: String
    @State private var seconds: Double
    @State private var count = 3
    @State private var takes: [ComposedTake] = []
    @State private var chosen: Int?
    @State private var making = false
    @State private var problem: String?
    @State private var task: Task<Void, Never>?
    @State private var player: AVAudioPlayer?
    @State private var playing: Int?

    init(request: SoundLabRequest) {
        self.request = request
        _layer = State(initialValue: request.mark?.layer ?? .sfx)
        _description = State(initialValue: request.mark?.description ?? "")
        _seconds = State(initialValue: request.mark?.seconds ?? 5)
        _chosen = State(initialValue: request.mark?.take)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if request.mark == nil {
                        LabeledContent(L("Kind")) {
                            SymairaSegmentedControl(
                                L("Kind"), selection: $layer, options: SoundLayer.allCases.map { ($0, SoundText.layer($0)) })
                                .symairaFormRowControl()
                        }
                    }
                    TextField(text: $description, prompt: Text(L("In English, e.g. rain on a window, distant thunder.")), axis: .vertical) {
                        Text(L("Description"))
                    }
                    .lineLimit(2...4)
                    .accessibilityLabel(L("Description"))
                    Picker(L("Length"), selection: $seconds) {
                        ForEach(lengths, id: \.self) { Text(SoundText.seconds($0)).tag($0) }
                    }
                    .pickerStyle(.menu)
                    LabeledContent(L("Versions")) {
                        SymairaSegmentedControl(L("Versions"), selection: $count, options: (1...4).map { ($0, "\($0)") })
                            .symairaFormRowControl()
                    }
                } header: {
                    Text(L("Sound"))
                } footer: {
                    Text(L("Stable Audio 3 on this Mac. The first use downloads the model, about 5 GB."))
                }
                if making {
                    Section {
                        ProgressRow(text: L("Making %d version(s)…", count), stop: { task?.cancel() })
                    }
                }
                if !takes.isEmpty {
                    Section {
                        ForEach(takes) { take in
                            TakeRow(
                                take: take, chosen: chosen == take.take, playing: playing == take.take,
                                play: { toggle(take) }, choose: { chosen = take.take }, save: { save(take) })
                        }
                    } header: {
                        Text(L("Versions"))
                    } footer: {
                        Text(L("Version n here is version n in the script: the same description and length make the same sound."))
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
            .navigationTitle(request.mark.map { L("Try Versions of %@ %d", SoundText.layer($0.layer), $0.index) } ?? L("New Sound"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel"), action: close)
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(primaryTitle) { if takes.isEmpty { make() } else { keep() } }
                        .symairaButtonStyle(.primary)
                        .disabled(primaryDisabled)
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 580, height: 620)
        .onChange(of: description) { _, _ in clearTakes() }
        .onChange(of: seconds) { _, _ in clearTakes() }
        .onChange(of: layer) { old, new in
            clearTakes()
            if old.isBed != new.isBed { seconds = new.isBed ? 30 : 5 }
        }
        .onDisappear {
            task?.cancel()
            player?.stop()
            clearTakes()
        }
    }

    private var lengths: [Double] {
        let usual: [Double] = layer.isBed ? [10, 20, 30, 45, 60, 90] : [1, 2, 3, 4, 5, 8, 10, 15]
        return usual.contains(seconds) ? usual : (usual + [seconds]).sorted()
    }

    /// Make Versions until there are some, then keep the chosen one: one primary action at a time.
    private var primaryTitle: String {
        guard !takes.isEmpty, let chosen else { return L("Make Versions") }
        return request.mark == nil ? L("Add Version %d to Script", chosen) : L("Use Version %d", chosen)
    }

    private var primaryDisabled: Bool {
        making || description.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || (!takes.isEmpty && chosen == nil)
    }

    private func make() {
        let text = description.trimmingCharacters(in: .whitespacesAndNewlines)
        let (kind, length, versions) = (layer, seconds, count)
        problem = nil
        clearTakes()
        making = true
        task = Task {
            defer { making = false }
            do {
                let made = try await model.compose(layer: kind, description: text, seconds: length, takes: versions)
                guard !Task.isCancelled else {
                    SoundLengthValidation.removeLabFolders(for: made)
                    return
                }
                takes = made
                if !made.contains(where: { $0.take == chosen }) { chosen = made.first?.take }
            } catch {
                guard !Task.isCancelled else { return }
                problem = (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
            }
        }
    }

    private func clearTakes() {
        player?.stop()
        playing = nil
        SoundLengthValidation.removeLabFolders(for: takes)
        takes = []
    }

    private func toggle(_ take: ComposedTake) {
        if playing == take.take {
            player?.stop()
            playing = nil
            return
        }
        player?.stop()
        player = try? AVAudioPlayer(contentsOf: take.url)
        playing = player?.play() == true ? take.take : nil
        chosen = take.take
    }

    private func save(_ take: ComposedTake) {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.wav]
        panel.nameFieldStringValue = slug + ".wav"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
            try FileManager.default.copyItem(at: take.url, to: url)
        } catch {
            problem = error.localizedDescription
        }
    }

    private var slug: String {
        let words = description.lowercased().split { !$0.isLetter && !$0.isNumber }.prefix(5)
        return words.isEmpty ? "sound" : words.joined(separator: "-")
    }

    private func keep() {
        guard let chosen else { return }
        let text = description.trimmingCharacters(in: .whitespacesAndNewlines)
        if let mark = request.mark {
            model.changeSound(
                mark.index,
                SoundChange(
                    description: text == mark.description ? nil : text,
                    seconds: seconds == mark.seconds ? nil : seconds,
                    take: chosen == mark.take ? nil : chosen))
        } else {
            model.addSound(layer: layer, description: text, before: request.before, seconds: seconds, take: chosen > 1 ? chosen : nil)
        }
        close()
    }

    private func close() {
        task?.cancel()
        player?.stop()
        model.soundLab = nil
    }
}

private struct TakeRow: View {
    let take: ComposedTake
    let chosen: Bool
    let playing: Bool
    let play: () -> Void
    let choose: () -> Void
    let save: () -> Void

    var body: some View {
        HStack(spacing: SymairaSpacing.medium) {
            IconButton(playing ? L("Stop") : L("Play Version %d", take.take), icon: playing ? .stop : .play, action: play)
                .help(playing ? L("Stop") : L("Play Version %d", take.take))
            Button(action: choose) {
                HStack {
                    Text(L("Version %d", take.take))
                        .symairaText(chosen ? .bodyEmphasized : .body)
                        .foregroundStyle(SymairaTokens.ink)
                    Text(SoundText.seconds(take.seconds))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                    Spacer()
                    if chosen { SymairaBadge(L("Chosen"), tone: .positive, icon: .confirm) }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(chosen ? .isSelected : [])
            Button(L("Save As…"), action: save)
                .symairaButtonStyle(.secondary)
        }
        .padding(.vertical, SymairaSpacing.xSmall)
    }
}
