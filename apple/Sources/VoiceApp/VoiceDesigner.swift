import AVFoundation
import SwiftUI
import SymairaTheme
import VoiceKit

// Screen card (GUIDELINES section 2)
// Destination: Voices, sheet Generate Voice (also Generate Again for a generated voice).
// Job: set traits and a description, make a preview, listen, adjust, compare, save the chosen
//      preview as a voice. Primary action: Make Preview while the controls differ from the chosen
//      preview, then Save Voice.
// Data: `symsound voice design --draft` per preview, into a folder of its own in the temporary
//       directory; `symsound voice add --from` for the chosen one. The tool writes the description
//       from the traits; the app only passes the values on.
// States: no preview yet, making (progress, Stop), previews (list, one chosen), refusal (notice).

/// One preview: the draft the tool made and the settings it was made from.
private struct DesignPreview: Identifiable, Equatable {
    let id: Int
    let settings: DesignInput
    let draft: VoiceDraft
}

/// Everything that decides the sound of a preview.
private struct DesignInput: Equatable {
    var design: VoiceDesign
    var sampleText: String
    var language: String
}

struct VoiceDesigner: View {
    @Environment(AppModel.self) private var model
    /// The voice designed again, if any; saving under its name replaces it.
    let editing: VoiceEntry?

    @State private var input: DesignInput
    @State private var name: String
    @State private var about: String
    @State private var previews: [DesignPreview] = []
    @State private var chosen: Int?
    @State private var making = false
    @State private var saving = false
    @State private var problem: String?
    @State private var task: Task<Void, Never>?
    @State private var player: AVAudioPlayer?
    @State private var playing: Int?
    @State private var showsModel = false
    @State private var showsTimbre: Bool

    init(editing: VoiceEntry?) {
        self.editing = editing
        var design = editing?.designed ?? VoiceDesign()
        if editing?.designed == nil, let text = editing?.design { design.describe = text }
        _input = State(initialValue: DesignInput(
            design: design, sampleText: editing?.refText ?? "", language: editing?.language ?? "de"))
        _name = State(initialValue: editing?.name ?? "")
        _about = State(initialValue: editing?.about ?? "")
        _showsTimbre = State(initialValue: [design.brightness, design.fullness, design.edge, design.presence]
            .contains { $0 != 0 })
    }

    private var chosenPreview: DesignPreview? { previews.first { $0.id == chosen } }

    /// The controls show what the chosen preview was made from: saving keeps what was heard.
    private var showsChosen: Bool { chosenPreview?.settings == input }

    private var taken: Bool {
        guard case .loaded(let voices) = model.voices else { return false }
        let lower = name.lowercased()
        return lower != editing?.name && voices.contains { $0.name == lower }
    }

    private var replaces: String? {
        guard let editing, name.lowercased() == editing.name else { return nil }
        return editing.name
    }

    private var primaryTitle: String {
        if saving { return L("Saving Voice…") }
        if making { return L("Making Preview…") }
        return showsChosen ? L("Save Voice") : L("Make Preview")
    }

    private var primaryDisabled: Bool {
        if making || saving { return true }
        if showsChosen { return !VoiceText.isValidName(name) || taken }
        return !input.design.describesAnything
    }

    var body: some View {
        NavigationStack {
            Form {
                character
                sound
                description
                previewSettings
                if making {
                    Section {
                        ProgressRow(text: L("Making a preview, about 20 seconds…"), stop: { task?.cancel() })
                    }
                }
                if !previews.isEmpty { previewList }
                Section {
                    VoiceIdentityRows(name: $name, about: $about, taken: taken, replaces: replaces)
                } header: {
                    Text(L("Voice"))
                } footer: {
                    Text(L("Saved is the chosen preview, exactly as you heard it."))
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
            .navigationTitle(editing.map { L("Generate %@ Again", $0.name) } ?? L("Generate Voice"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel"), action: close)
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(primaryTitle) { if showsChosen { save() } else { make() } }
                        .symairaButtonStyle(.primary)
                        .disabled(primaryDisabled)
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 720, height: 760)
        .onDisappear {
            task?.cancel()
            player?.stop()
            // The library has its own copy of a saved preview.
            for preview in previews { try? FileManager.default.removeItem(at: preview.draft.folder) }
        }
    }

    // MARK: Sections

    private var character: some View {
        Section(L("Character")) {
            LabeledContent(L("Gender")) {
                SymairaSegmentedControl(
                    L("Gender"), selection: $input.design.gender,
                    options: [(String?.none, L("Open")), ("female", L("Female")), ("male", L("Male"))])
                    .symairaFormRowControl()
            }
            Picker(L("Age"), selection: $input.design.age) {
                Text(L("Open")).tag(String?.none)
                Text(L("Child")).tag(String?.some("child"))
                Text(L("Young")).tag(String?.some("young"))
                Text(L("Adult")).tag(String?.some("adult"))
                Text(L("Middle-Aged")).tag(String?.some("middle"))
                Text(L("Elderly")).tag(String?.some("old"))
            }
            .pickerStyle(.menu)
        }
    }

    private var sound: some View {
        Section {
            TraitSlider(title: L("Pitch"), low: L("Deeper"), high: L("Higher"), value: $input.design.pitch)
            TraitSlider(title: L("Warmth"), low: L("Cooler"), high: L("Warmer"), value: $input.design.warmth)
            TraitSlider(title: L("Roughness"), low: L("Smoother"), high: L("Rougher"), value: $input.design.texture)
            TraitSlider(title: L("Energy"), low: L("Calmer"), high: L("Livelier"), value: $input.design.energy)
            TraitSlider(title: L("Pace"), low: L("Slower"), high: L("Faster"), value: $input.design.pace)
            DisclosureGroup(L("Timbre"), isExpanded: $showsTimbre) {
                TraitSlider(title: L("Clarity"), low: L("Duller"), high: L("Clearer"), value: $input.design.brightness)
                TraitSlider(title: L("Fullness"), low: L("Thinner"), high: L("Fuller"), value: $input.design.fullness)
                TraitSlider(title: L("Edge"), low: L("Softer"), high: L("Sharper"), value: $input.design.edge)
                TraitSlider(title: L("Presence"), low: L("Plainer"), high: L("More Magnetic"), value: $input.design.presence)
                Text(L("Clarity, fullness and edge filter the sound of the preview. Presence is a word the model reads; it may follow it only faintly."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
        } header: {
            Text(L("Sound"))
        } footer: {
            Text(L("In the middle a trait is left to the model. The traits become words the model reads; it decides what it makes of them."))
        }
    }

    private var description: some View {
        Section {
            TextField(
                L("Description"), text: $input.design.describe,
                prompt: Text(L("Anything the controls do not say")), axis: .vertical
            )
            .labelsHidden()
            .lineLimit(2...4)
            .accessibilityLabel(L("Description"))
        } header: {
            Text(L("Description"))
        } footer: {
            Text(L("Added after the traits. English works best, e.g. reads like a bedtime story, slight Bavarian accent."))
        }
    }

    private var previewSettings: some View {
        Section {
            LabeledContent(L("Language")) {
                SymairaSegmentedControl(
                    L("Language"), selection: $input.language, options: [("de", L("German")), ("en", L("English"))])
                    .symairaFormRowControl()
            }
            LabeledContent {
                HStack(spacing: SymairaSpacing.small) {
                    Stepper(L("Variant"), value: $input.design.variant, in: 1...9999)
                        .labelsHidden()
                        .accessibilityValue(L("Variant %d", input.design.variant))
                    Button(L("Other Variant")) {
                        input.design.variant += 1
                        make()
                    }
                    .symairaButtonStyle(.secondary)
                    .disabled(making || saving || !input.design.describesAnything)
                    .help(L("Makes a preview of the next variant."))
                }
            } label: {
                Text(L("Variant"))
                Text(L("Variant %d", input.design.variant))
            }
            TextField(text: $input.sampleText, prompt: Text(L("Empty: a calm paragraph of about 12 seconds")), axis: .vertical) {
                Text(L("Preview Text"))
                Text(L("The preview becomes the reference recording of the voice. 5 to 30 seconds of speech give a stable voice."))
            }
            .lineLimit(2...4)
            .accessibilityLabel(L("Preview Text"))
            DisclosureGroup(L("Model Settings"), isExpanded: $showsModel) {
                LabeledContent {
                    LabeledSlider(
                        low: L("Freer"), high: L("Stricter"), value: $input.design.strength, range: 1...3, step: 0.25,
                        label: L("Follow the Description"))
                } label: {
                    Text(L("Follow the Description"))
                    Text(String(format: "%.2f", input.design.strength))
                }
                LabeledContent {
                    LabeledSlider(
                        low: L("Faster"), high: L("Finer"),
                        value: Binding(get: { Double(input.design.steps) }, set: { input.design.steps = Int($0.rounded()) }),
                        range: 4...30, step: 1, label: L("Model Steps"))
                } label: {
                    Text(L("Model Steps"))
                    Text(L("%d steps; more is slower.", input.design.steps))
                }
            }
        } header: {
            Text(L("Preview"))
        } footer: {
            Text(L("The same settings always give the same voice; another variant gives another voice for the same traits."))
        }
    }

    private var previewList: some View {
        Section {
            ForEach(previews.reversed()) { preview in
                PreviewRow(
                    preview: preview, chosen: chosen == preview.id, playing: playing == preview.id,
                    play: { toggle(preview) }, choose: { choose(preview) })
            }
            if let preview = chosenPreview {
                if let text = preview.draft.description {
                    Text(L("The model read: %@", text))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                        .textSelection(.enabled)
                }
                ForEach(preview.draft.notes, id: \.self) { note in
                    Text(note)
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.warning)
                }
                if !showsChosen {
                    Text(L("The controls changed since preview %d. Make a preview to hear them, or choose the preview again.", preview.id))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.warning)
                }
            }
        } header: {
            Text(L("Previews"))
        } footer: {
            Text(L("Choose a preview to hear it and to set the controls back to how it was made."))
        }
    }

    // MARK: Actions

    private func make() {
        let settings = input
        let sample = settings.sampleText.trimmingCharacters(in: .whitespacesAndNewlines)
        problem = nil
        making = true
        player?.stop()
        playing = nil
        task = Task {
            defer { making = false }
            do {
                let draft = try await model.designVoice(
                    settings.design, sampleText: sample.isEmpty ? nil : sample, language: settings.language)
                guard !Task.isCancelled else { return }
                let preview = DesignPreview(id: (previews.last?.id ?? 0) + 1, settings: settings, draft: draft)
                previews.append(preview)
                chosen = preview.id
                toggle(preview)
            } catch {
                guard !Task.isCancelled else { return }
                problem = VoiceText.message(error)
            }
        }
    }

    private func choose(_ preview: DesignPreview) {
        chosen = preview.id
        input = preview.settings
        if playing != preview.id { toggle(preview) }
    }

    private func toggle(_ preview: DesignPreview) {
        if playing == preview.id {
            player?.stop()
            playing = nil
            return
        }
        player?.stop()
        player = try? AVAudioPlayer(contentsOf: preview.draft.recording)
        playing = player?.play() == true ? preview.id : nil
    }

    private func save() {
        guard let preview = chosenPreview else { return }
        saving = true
        problem = nil
        Task {
            defer { saving = false }
            problem = await model.saveVoice(
                name: name, draft: preview.draft.folder, about: about, replace: replaces != nil)
            if problem == nil { close() }
        }
    }

    private func close() {
        task?.cancel()
        player?.stop()
        model.voiceSheet = nil
    }
}

/// A trait from -2 to 2 with the words for both ends.
private struct TraitSlider: View {
    let title: String
    let low: String
    let high: String
    @Binding var value: Int

    var body: some View {
        LabeledContent {
            LabeledSlider(
                low: low, high: high,
                value: Binding(get: { Double(value) }, set: { value = Int($0.rounded()) }),
                range: -2...2, step: 1, label: title, spoken: word)
        } label: {
            Text(title)
            Text(word)
        }
    }

    private var word: String {
        switch value {
        case ..<(-1): L("Much %@", low.lowercased())
        case -1: L("Slightly %@", low.lowercased())
        case 1: L("Slightly %@", high.lowercased())
        case 2...: L("Much %@", high.lowercased())
        default: L("Left to the model")
        }
    }
}

private struct LabeledSlider: View {
    let low: String
    let high: String
    @Binding var value: Double
    let range: ClosedRange<Double>
    let step: Double
    let label: String
    var spoken: String?

    var body: some View {
        HStack(spacing: SymairaSpacing.small) {
            Text(low)
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
                .frame(width: 72, alignment: .trailing)
            Slider(value: $value, in: range, step: step)
                .frame(width: 180)
                .accessibilityLabel(label)
                .accessibilityValue(spoken ?? String(format: "%g", value))
            Text(high)
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
                .frame(width: 72, alignment: .leading)
        }
    }
}

private struct PreviewRow: View {
    let preview: DesignPreview
    let chosen: Bool
    let playing: Bool
    let play: () -> Void
    let choose: () -> Void

    var body: some View {
        HStack(spacing: SymairaSpacing.medium) {
            IconButton(playing ? L("Stop") : L("Play Preview %d", preview.id), icon: playing ? .stop : .play, action: play)
                .help(playing ? L("Stop") : L("Play Preview %d", preview.id))
            Button(action: choose) {
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(L("Preview %d", preview.id))
                            .symairaText(chosen ? .bodyEmphasized : .body)
                            .foregroundStyle(SymairaTokens.ink)
                        Text(L("Variant %d, %@", preview.settings.design.variant, SoundText.seconds(preview.draft.seconds)))
                            .symairaText(.caption)
                            .foregroundStyle(SymairaTokens.ink3)
                    }
                    Spacer()
                    if chosen { SymairaBadge(L("Chosen"), tone: .positive, icon: .confirm) }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(chosen ? .isSelected : [])
        }
        .padding(.vertical, SymairaSpacing.xSmall)
    }
}
