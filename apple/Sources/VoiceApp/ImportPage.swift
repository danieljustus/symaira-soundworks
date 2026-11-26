import SwiftUI
import SymairaTheme
import UniformTypeIdentifiers
import VoiceKit

// Screen card
// Destination: Import, third of three.
// Job: turn a document into a script. Primary action: Create Script.
// Data: the chosen document; voices from `symsound voice list` for the narrator menu.
// States: nothing chosen (the button says why it is off), working (progress text), error (notice).
// Density: one form in the prose column. Platform: macOS. Keys: none.

/// Turns a text document into a script and opens it in the Studio.
struct ImportPage: View {
    @Environment(AppModel.self) private var model
    @State private var document: URL?
    @State private var voice = ""
    @State private var expand = false
    @State private var direct = false
    @State private var cast = false
    @State private var working = false
    @State private var problem: String?

    private var voiceNames: [String] {
        if case .loaded(let voices) = model.voices { voices.map(\.name) } else { [] }
    }

    private var hasLanguageModel: Bool {
        model.doctor?.findings.first { $0.name == "llm" }?.state == "ok"
    }

    var body: some View {
        SymairaPage(title: L("Import"), subtitle: L("Turn a document into a script"), scrolls: false) {
            Button(working ? L("Creating Script…") : L("Create Script"), action: create)
                .symairaButtonStyle(.primary)
                .frame(minWidth: 170)
                .disabled(document == nil || working)
            // Says why the button is off, or what is happening.
            if document == nil {
                Text(L("Choose a document first."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            } else if working {
                Text(
                    expand || direct || cast
                        ? L("Reading the document and asking the language model…") : L("Reading the document…")
                )
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
            }
        } content: {
            if let problem {
                SymairaNotice(message: problem, tone: .critical, onDismiss: { self.problem = nil })
            }
            Form {
                Section {
                    LabeledContent {
                        Button(L("Choose Document…"), action: choose)
                            .symairaButtonStyle(.secondary)
                    } label: {
                        Text(L("Document"))
                        Text(document?.lastPathComponent ?? L("Nothing chosen yet."))
                    }
                    Picker(selection: $voice) {
                        Text(L("Decide Later")).tag("")
                        ForEach(voiceNames, id: \.self) { Text($0).tag($0) }
                    } label: {
                        Text(L("Narrator"))
                        Text(L("The voice for everything without a speaker."))
                    }
                    .pickerStyle(.menu)
                } header: {
                    Text(L("Document"))
                } footer: {
                    Text(L("Text, Markdown, HTML, Word, RTF, OpenDocument, EPUB and PDF. The script is written next to the document."))
                }
                Section {
                    Toggle(isOn: $expand) {
                        Text(L("Write Out Numbers and Abbreviations"))
                        Text(L("3. Oktober becomes dritter Oktober."))
                    }
                    .accessibilityLabel(L("Write Out Numbers and Abbreviations"))
                    Toggle(isOn: $direct) {
                        Text(L("Add Directions, Emphasis and Pauses"))
                        Text(L("No word of the text is changed."))
                    }
                    .accessibilityLabel(L("Add Directions, Emphasis and Pauses"))
                    Toggle(isOn: $cast) {
                        Text(L("Mark Speakers in Dialogue"))
                        Text(L("Adds @name: to paragraphs that are only speech. Speech inside narration stays with the narrator."))
                    }
                    .accessibilityLabel(L("Mark Speakers in Dialogue"))
                } header: {
                    Text(L("Language Model"))
                } footer: {
                    Text(
                        hasLanguageModel
                            ? L("The model reworks the script after the import. Its result is checked: a rewrite that changes other words is refused.")
                            : L("No language model is set up. Set [llm] in the symsound configuration to use these."))
                }
                .toggleStyle(.switch)
                .tint(SymairaTokens.selected)
                .disabled(!hasLanguageModel)
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
        }
        .task { await model.loadVoices() }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = ["txt", "md", "html", "htm", "docx", "doc", "rtf", "odt", "epub", "pdf"]
            .compactMap { UTType(filenameExtension: $0) }
        if panel.runModal() == .OK { document = panel.url }
    }

    private func create() {
        guard let document else { return }
        working = true
        problem = nil
        Task {
            problem = await model.importDocument(
                document, voice: voice.isEmpty ? nil : voice, expand: expand && hasLanguageModel,
                direct: direct && hasLanguageModel, cast: cast && hasLanguageModel)
            working = false
        }
    }
}
