import AppKit
import SwiftUI
import SymairaTheme
import VoiceKit

// Screen card (GUIDELINES section 2)
// Destination: Studio, its text mode.
// Job: write a script from nothing, or paste text in, and give every speaker a voice.
// Primary action: Save and Render.
// Data: the script file as text; `symsound write` saves it (and refuses what is not a script),
//       `symsound cast` lists the speakers, `symsound edit cast` gives one a voice.
// States: saved, saving shortly after typing stops, refused (notice with the reason).
// Density: the text over the full height, speakers and a short format guide beside it.
// Platform: macOS. Keys: ⌘S saves; ⌘Return (Studio menu) saves and renders.

/// The script as text: write, paste, mark speakers, directions, emphasis and pauses.
struct ScriptWriter: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        HStack(alignment: .top, spacing: SymairaSpacing.medium) {
            VStack(alignment: .leading, spacing: SymairaSpacing.small) {
                InsertBar()
                TextEditor(text: $model.editorText)
                    .font(.system(.body, design: .monospaced))
                    .scrollContentBackground(.hidden)
                    .padding(SymairaSpacing.small)
                    .symairaCard(padding: 0)
                    .accessibilityLabel(L("Script Text"))
                HStack(spacing: SymairaSpacing.medium) {
                    if let problem = model.textProblem {
                        SymairaStatusLabel(L("Not saved: %@", problem), tone: .critical)
                            .lineLimit(2)
                    } else if model.hasUnsavedText {
                        SymairaStatusLabel(L("Saving shortly…"), tone: .neutral)
                    } else {
                        SymairaStatusLabel(L("Saved"), tone: .positive)
                    }
                    Spacer(minLength: SymairaSpacing.medium)
                    Button(L("Save")) { Task { await model.saveText() } }
                        .symairaButtonStyle(.secondary)
                        .keyboardShortcut("s", modifiers: .command)
                        .disabled(!model.hasUnsavedText)
                    Button(L("Save and Render")) { Task { await model.saveAndRender() } }
                        .symairaButtonStyle(.primary)
                        .disabled(model.isRendering || !(model.cast?.speakers.allSatisfy(\.ready) ?? true))
                        .help(L("Saves the text, switches to the audio and renders what is missing (⌘Return)."))
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: SymairaSpacing.medium) {
                    CastPanel()
                    FormatGuide()
                }
            }
            .frame(width: 300)
        }
    }
}

/// Puts marks into the text where the cursor is: a speaker at the start of the line, a
/// direction, emphasis around the selection, a pause or a chapter heading.
private struct InsertBar: View {
    @Environment(AppModel.self) private var model
    @State private var asksForSpeaker = false
    @State private var newSpeaker = ""

    private var speakerNames: [String] {
        var names: [String] = []
        for name in (model.cast?.speakers.map(\.name) ?? []) + (model.cast?.library ?? [])
        where !names.contains(where: { $0.caseInsensitiveCompare(name) == .orderedSame }) {
            names.append(name)
        }
        return names
    }

    var body: some View {
        HStack(spacing: SymairaSpacing.small) {
            Menu(L("Speaker")) {
                ForEach(speakerNames, id: \.self) { name in
                    Button(name) { TextInsertion.atLineStart("@\(name): ", model: model) }
                }
                Divider()
                Button(L("New Speaker…")) { asksForSpeaker = true }
            }
            .symairaButtonStyle(.secondary)
            .fixedSize()
            .help(L("The paragraph of the cursor is spoken by this speaker."))
            Menu(L("Direction")) {
                ForEach(Self.directions, id: \.self) { direction in
                    Button(direction) { TextInsertion.insert("{\(direction)} ", model: model) }
                }
                Divider()
                Button(L("Own Direction")) { TextInsertion.insert("{}", cursorBack: 1, model: model) }
            }
            .symairaButtonStyle(.secondary)
            .fixedSize()
            .help(L("How the following text is spoken, until the paragraph ends."))
            Button(L("Emphasis")) { TextInsertion.wrap("**", model: model) }
                .symairaButtonStyle(.secondary)
                .help(L("Stresses the selected word."))
            Menu(L("Pause")) {
                Button(L("Short, half a second")) { TextInsertion.insert(" [500ms] ", model: model) }
                Button(L("One second")) { TextInsertion.insert(" [1s] ", model: model) }
                Button(L("Two seconds")) { TextInsertion.insert(" [2s] ", model: model) }
            }
            .symairaButtonStyle(.secondary)
            .fixedSize()
            Button(L("Chapter")) { TextInsertion.atLineStart("# ", model: model) }
                .symairaButtonStyle(.secondary)
                .help(L("Makes the line of the cursor the title of a new chapter."))
            Spacer(minLength: 0)
        }
        .alert(L("New Speaker"), isPresented: $asksForSpeaker) {
            TextField(L("Name, e.g. anna"), text: $newSpeaker)
            Button(L("Insert")) {
                let name = newSpeaker.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: " ", with: "_")
                if !name.isEmpty { TextInsertion.atLineStart("@\(name): ", model: model) }
                newSpeaker = ""
            }
            Button(L("Cancel"), role: .cancel) { newSpeaker = "" }
        } message: {
            Text(L("Letters, digits, - and _. Give the speaker a voice in the list beside the text."))
        }
    }

    /// Directions the voice model follows well; any other text works too.
    private static var directions: [String] {
        [L("calm"), L("quiet, worried"), L("cheerful"), L("excited"), L("sad"), L("whispering"), L("serious")]
    }
}

/// Edits the text where the editor's cursor is. The editor is an `NSTextView`, so a change made
/// through it keeps the editor's own undo. Without a cursor the text is added at the end.
@MainActor
private enum TextInsertion {
    static func insert(_ text: String, cursorBack: Int = 0, model: AppModel) {
        guard let view = textView() else {
            model.editorText += text
            return
        }
        view.insertText(text, replacementRange: view.selectedRange())
        if cursorBack > 0 {
            let location = view.selectedRange().location - cursorBack
            view.setSelectedRange(NSRange(location: max(0, location), length: 0))
        }
    }

    static func atLineStart(_ text: String, model: AppModel) {
        guard let view = textView() else {
            model.editorText += (model.editorText.hasSuffix("\n") || model.editorText.isEmpty ? "" : "\n\n") + text
            return
        }
        let line = (view.string as NSString).lineRange(for: NSRange(location: view.selectedRange().location, length: 0))
        let end = view.selectedRange().location + (text as NSString).length
        view.insertText(text, replacementRange: NSRange(location: line.location, length: 0))
        view.setSelectedRange(NSRange(location: end, length: 0))
    }

    static func wrap(_ mark: String, model: AppModel) {
        guard let view = textView() else { return }
        let range = view.selectedRange()
        let selected = (view.string as NSString).substring(with: range)
        view.insertText(mark + selected + mark, replacementRange: range)
        if selected.isEmpty {
            view.setSelectedRange(NSRange(location: range.location + (mark as NSString).length, length: 0))
        }
    }

    private static func textView() -> NSTextView? {
        guard let view = NSApp.keyWindow?.firstResponder as? NSTextView, view.isEditable else { return nil }
        return view
    }
}

/// Every speaker of the script with the voice that reads it.
private struct CastPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: SymairaSpacing.small) {
            Text(L("Speakers"))
                .symairaText(.heading)
                .foregroundStyle(SymairaTokens.ink)
                .accessibilityAddTraits(.isHeader)
            if let cast = model.cast {
                SymairaFormRow(L("Narrator"), description: L("Everything without a speaker mark.")) {
                    Text(cast.default ?? L("None"))
                        .symairaText(.secondary)
                }
                ForEach(cast.speakers) { speaker in
                    SymairaFormDivider()
                    row(speaker, library: cast.library)
                }
                if cast.speakers.isEmpty {
                    Text(L("Write @name: at the start of a paragraph to let another voice speak it."))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                }
            } else {
                Text(L("The speakers appear once the text is saved."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .symairaCard()
    }

    @ViewBuilder
    private func row(_ speaker: CastInfo.Speaker, library: [String]) -> some View {
        VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
            Text("@\(speaker.name)")
                .symairaText(.body)
                .foregroundStyle(SymairaTokens.ink)
            if speaker.source == "inline" {
                Text(L("Defined in the head of the script."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            } else {
                Picker(
                    L("Voice"),
                    selection: Binding(
                        get: { speaker.voice ?? "" },
                        set: { model.setCast(speaker: speaker.name, voice: $0.isEmpty ? nil : $0) })
                ) {
                    Text(L("Choose a Voice")).tag("")
                    ForEach(library, id: \.self) { Text($0).tag($0) }
                }
                .pickerStyle(.menu)
                .labelsHidden()
                .fixedSize()
                .disabled(model.isApplying || model.isRendering)
                if !speaker.ready {
                    SymairaStatusLabel(L("Needs a voice before rendering"), tone: .warning)
                }
            }
        }
        .accessibilityElement(children: .contain)
    }
}

/// The marks of the script format, short enough to keep in view while writing.
private struct FormatGuide: View {
    var body: some View {
        VStack(alignment: .leading, spacing: SymairaSpacing.small) {
            Text(L("How to Write"))
                .symairaText(.heading)
                .foregroundStyle(SymairaTokens.ink)
                .accessibilityAddTraits(.isHeader)
            ForEach(Self.marks, id: \.mark) { entry in
                VStack(alignment: .leading, spacing: 2) {
                    Text(entry.mark)
                        .font(.system(.callout, design: .monospaced))
                        .foregroundStyle(SymairaTokens.ink)
                    Text(entry.meaning)
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .symairaCard()
    }

    private static var marks: [(mark: String, meaning: String)] {
        [
            ("# " + L("Chapter title"), L("Starts a chapter.")),
            (L("A blank line"), L("Starts a new paragraph.")),
            ("@anna: …", L("Anna speaks this paragraph.")),
            ("{" + L("quiet, worried") + "}", L("How the text after it is spoken.")),
            ("**" + L("word") + "**", L("Stresses a word.")),
            ("[1s]", L("A pause of one second.")),
        ]
    }
}

/// Starts a script: empty, from a template, or from pasted text.
struct NewScriptSheet: View {
    @Environment(AppModel.self) private var model
    @State private var title = ""
    @State private var start: Start = .audiobook
    @State private var voice = ""
    @State private var text = ""
    @State private var working = false
    @State private var problem: String?

    enum Start: Hashable { case empty, audiobook, podcast, pasted }

    private var voiceNames: [String] {
        if case .loaded(let voices) = model.voices { voices.map(\.name) } else { [] }
    }

    var body: some View {
        NavigationStack {
            Form {
                Section(L("Script")) {
                    TextField(L("Title"), text: $title, prompt: Text(L("e.g. Episode 1")))
                    Picker(selection: $voice) {
                        Text(L("Default Voice")).tag("")
                        ForEach(voiceNames, id: \.self) { Text($0).tag($0) }
                    } label: {
                        Text(L("Narrator"))
                        Text(L("The voice for everything without a speaker."))
                    }
                    .pickerStyle(.menu)
                    LabeledContent {
                        SymairaSegmentedControl(
                            L("Start With"), selection: $start,
                            options: [
                                (Start.empty, L("Empty")), (Start.audiobook, L("Audiobook")),
                                (Start.podcast, L("Podcast")), (Start.pasted, L("Pasted Text")),
                            ])
                            .symairaFormRowControl()
                    } label: {
                        Text(L("Start With"))
                        Text(startDescription)
                    }
                }
                if start == .pasted {
                    Section {
                        TextEditor(text: $text)
                            .font(.system(.body, design: .monospaced))
                            .scrollContentBackground(.hidden)
                            .frame(minHeight: 200)
                            .accessibilityLabel(L("Text"))
                        Button(L("Paste from Clipboard")) {
                            text = NSPasteboard.general.string(forType: .string) ?? text
                        }
                        .symairaButtonStyle(.secondary)
                    } header: {
                        Text(L("Text"))
                    } footer: {
                        Text(L("Taken as it is: marks like @name:, {direction} and [1s] in the text count."))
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
            .navigationTitle(L("Create Script"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel")) { model.showsNewScript = false }
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(working ? L("Creating Script…") : L("Choose Location…"), action: create)
                        .symairaButtonStyle(.primary)
                        .disabled(working || (start == .pasted && text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 760, height: 560)
        .task { await model.loadVoices() }
    }

    private var startDescription: String {
        switch start {
        case .empty: L("Only the head with title and narrator.")
        case .audiobook: L("A first chapter to write on.")
        case .podcast: L("Two speakers in conversation; give each a voice afterwards.")
        case .pasted: L("Your own text, e.g. copied from another app.")
        }
    }

    private var body_: String {
        switch start {
        case .empty: ""
        case .audiobook: "# \(L("Chapter 1"))\n\n\(L("The first sentence of your story."))\n"
        case .podcast:
            "# \(L("Episode 1"))\n\n@\(L("host")): \(L("Welcome to a new episode."))\n\n"
                + "@\(L("guest")) {\(L("cheerful"))}: \(L("Thanks for having me."))\n"
        case .pasted: text
        }
    }

    private func create() {
        let panel = NSSavePanel()
        let name = title.trimmingCharacters(in: .whitespaces)
        panel.nameFieldStringValue = (name.isEmpty ? L("Script") : name) + ".voice.md"
        panel.message = L("Where should the script go? Its audio is kept in a folder next to it.")
        if let last = model.script { panel.directoryURL = last.deletingLastPathComponent() }
        guard panel.runModal() == .OK, var url = panel.url else { return }
        if !url.lastPathComponent.hasSuffix(".md") { url.appendPathExtension("md") }
        working = true
        problem = nil
        Task {
            problem = await model.createScript(
                at: url, title: name, voice: voice.isEmpty ? nil : voice, text: body_)
            working = false
        }
    }
}
