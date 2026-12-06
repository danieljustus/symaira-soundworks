import SwiftUI
import SymairaTheme
import VoiceKit

/// The window: sidebar with the three destinations, the page of the chosen one next to it.
struct MainView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @State private var sidebar = SymairaSidebarState()

    var body: some View {
        SymairaWorkspace(
            sidebar: $sidebar,
            navigation: { showsLabel in Sidebar(showsLabel: showsLabel) },
            content: {
                switch model.destination {
                case .studio: StudioPage()
                case .voices: VoicesPage()
                case .importer: ImportPage()
                }
            }
        )
        .tint(SymairaTokens.selected)
        .navigationTitle(model.destination.label)
        .navigationSubtitle(model.script?.lastPathComponent ?? "")
        .toolbar { SymairaWorkspaceToolbar(sidebar: $sidebar) { openSettings() } }
        .background(WindowUndo { model.undoManager = $0 })
        .onAppear { model.start() }
    }
}

/// Hands over the undo manager of the window the view sits in, the one Edit > Undo and the
/// text fields of that window use. The environment value of SwiftUI stayed empty here.
private struct WindowUndo: NSViewRepresentable {
    let found: (UndoManager?) -> Void

    func makeNSView(context: Context) -> NSView { Probe(found: found) }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class Probe: NSView {
        let found: (UndoManager?) -> Void

        init(found: @escaping (UndoManager?) -> Void) {
            self.found = found
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not used") }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            found(window?.undoManager)
        }
    }
}

private struct Sidebar: View {
    @Environment(AppModel.self) private var model
    let showsLabel: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
            ForEach(Destination.allCases, id: \.self) { destination in
                SymairaNavigationButton(
                    destination.label, icon: destination.icon, isSelected: model.destination == destination,
                    showsLabel: showsLabel
                ) {
                    model.destination = destination
                }
            }
            Spacer()
            if showsLabel {
                SymairaStatusLabel(status.text, tone: status.tone)
                    .padding(.horizontal, SymairaSpacing.small)
            } else {
                SymairaStatusDot(tone: status.tone, accessibilityLabel: status.text)
                    .frame(maxWidth: .infinity)
            }
        }
        .padding(SymairaSpacing.medium)
    }

    /// One line about whether the tool behind the app can work.
    private var status: (text: String, tone: SymairaTone) {
        guard model.client != nil else { return (L("Tool not found"), .critical) }
        if model.isRendering { return (L("Rendering…"), .neutral) }
        switch model.doctorState {
        case .idle, .loading:
            return (L("Checking setup…"), .neutral)
        case .loaded(let doctor):
            return doctor.ok ? (L("Ready"), .positive) : (L("Setup incomplete"), .warning)
        case .failed:
            return (L("Setup check failed"), .critical)
        }
    }
}
