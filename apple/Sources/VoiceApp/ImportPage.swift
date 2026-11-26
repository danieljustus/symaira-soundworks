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
        SymairaPage(title: L("Import"), subtitle: L("Turn a document into a script")) {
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
            SymairaFormSection(
                L("Document"),
                footer: L("Text, Markdown, HTML, Word, RTF, OpenDocument, EPUB and PDF. The script is written next to the document.")
            ) {
                SymairaFormRow(L("Document"), description: document?.lastPathComponent ?? L("Nothing chosen yet.")) {
                    Button(L("Choose Document…"), action: choose)
                        .symairaButtonStyle(.secondary)
                }
                SymairaFormDivider()
                SymairaFormRow(L("Narrator"), description: L("The voice for everything without a speaker.")) {
                    SymairaFilterMenu(
                        L("Narrator"), selection: $voice,
                        options: [(value: "", label: L("Decide Later"))] + voiceNames.map { (value: $0, label: $0) })
                }
            }
            SymairaFormSection(
                L("Language Model"),
                footer: hasLanguageModel
                    ? L("The model reworks the script after the import. Its result is checked: a rewrite that changes other words is refused.")
                    : L("No language model is set up. Set [llm] in the symsound configuration to use these.")
            ) {
                SymairaFormRow(
                    L("Write Out Numbers and Abbreviations"), description: L("3. Oktober becomes dritter Oktober.")
                ) {
                    switchControl($expand, L("Write Out Numbers and Abbreviations"))
                }
                SymairaFormDivider()
                SymairaFormRow(
                    L("Add Directions, Emphasis and Pauses"), description: L("No word of the text is changed.")
                ) {
                    switchControl($direct, L("Add Directions, Emphasis and Pauses"))
                }
                SymairaFormDivider()
                SymairaFormRow(
                    L("Mark Speakers in Dialogue"),
                    description: L("Adds @name: to paragraphs that are only speech. Speech inside narration stays with the narrator.")
                ) {
                    switchControl($cast, L("Mark Speakers in Dialogue"))
                }
            }
            .disabled(!hasLanguageModel)
        }
        .task { await model.loadVoices() }
    }

    /// A switch without a text of its own, centered on the label line of its row (the row aligns
    /// trailing content on the first text baseline, which a switch does not have).
    private func switchControl(_ isOn: Binding<Bool>, _ label: String) -> some View {
        Toggle(isOn: isOn) { EmptyView() }
            .toggleStyle(.symairaSwitch)
            .accessibilityLabel(label)
            .alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 4 }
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
