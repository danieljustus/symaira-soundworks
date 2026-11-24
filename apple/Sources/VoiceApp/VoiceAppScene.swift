import SwiftUI
import SymairaTheme
import VoiceKit

/// Scenes of the app: one window with the workspace, and Settings (⌘,).
public struct VoiceAppScene: Scene {
    @State private var model = AppModel()
    @AppStorage(Preference.appearance) private var appearance: SymairaAppearance = .system

    public init() {}

    public var body: some Scene {
        Window(L("Symaira Soundworks"), id: "main") {
            MainView()
                .environment(model)
                .frame(minWidth: 1000, minHeight: 640)
                .onAppear { appearance.apply() }
                .onChange(of: appearance) { _, new in new.apply() }
                // Text typed in the last moment before quitting is saved, not lost.
                .onReceive(NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)) { _ in
                    model.saveTextNow()
                }
        }
        .symairaWorkspaceWindow()
        .defaultSize(width: 1320, height: 860)
        .commands {
            SymairaCommands(
                destinations: Destination.allCases.map { (value: $0, label: $0.label) }, selection: $model.destination)
            CommandGroup(replacing: .newItem) {
                Button(L("Create Script…")) {
                    model.destination = .studio
                    model.showsNewScript = true
                }
                .keyboardShortcut("n", modifiers: .command)
                Button(L("Open Script…")) { model.chooseScript() }
                    .keyboardShortcut("o", modifiers: .command)
                Divider()
                Button(L("Generate Voice…")) {
                    model.destination = .voices
                    model.voiceSheet = .design(nil)
                }
                .keyboardShortcut("n", modifiers: [.command, .option])
                .disabled(model.client == nil)
                Button(L("Clone Voice…")) {
                    model.destination = .voices
                    model.voiceSheet = .clone
                }
                .disabled(model.client == nil)
                Button(L("Import Voice…")) { model.chooseVoiceFile() }
                    .disabled(model.client == nil)
            }
            CommandGroup(after: .toolbar) {
                Button(L("Reload Script")) { Task { await model.reload() } }
                    .keyboardShortcut("r", modifiers: .command)
                    .disabled(model.script == nil)
                Divider()
                Button(L("Zoom In")) { model.zoomIn() }
                    .keyboardShortcut("+", modifiers: .command)
                    .disabled(model.chapter == nil)
                Button(L("Zoom Out")) { model.zoomOut() }
                    .keyboardShortcut("-", modifiers: .command)
                    .disabled(model.chapter == nil)
                Button(L("Show Whole Chapter")) { model.zoomToFit() }
                    .keyboardShortcut("0", modifiers: .command)
                    .disabled(model.chapter == nil)
                Button(L("Zoom to Selection")) { model.zoomToSelection() }
                    .keyboardShortcut("e", modifiers: .command)
                    .disabled(!model.canZoomToSelection)
                Divider()
                Button(L("Previous Chapter")) { model.previousChapter() }
                    .keyboardShortcut("[", modifiers: .command)
                    .disabled(!model.hasPreviousChapter)
                Button(L("Next Chapter")) { model.nextChapter() }
                    .keyboardShortcut("]", modifiers: .command)
                    .disabled(!model.hasNextChapter)
            }
            CommandMenu(L("Studio")) {
                // In the text view this saves the text first.
                Button(L("Render")) { Task { await model.saveAndRender() } }
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(model.info == nil || model.isRendering)
                Button(L("Render This Chapter")) { model.render(wholeScript: false) }
                    .keyboardShortcut(.return, modifiers: [.command, .shift])
                    .disabled(model.info == nil || model.isRendering)
                Button(L("Stop Rendering")) { model.stopRendering() }
                    .keyboardShortcut(".", modifiers: .command)
                    .disabled(!model.isRendering)
                Divider()
                Button(L("Export…")) { model.showsExport = true }
                    .keyboardShortcut("e", modifiers: [.command, .shift])
                    .disabled(model.info == nil || model.isRendering || model.isApplying)
            }
            // Plain keys (Space, Home, End, arrows) work in the studio as in an audio editor; the
            // menu carries modified shortcuts so that typing in a text field is never taken over.
            CommandMenu(L("Transport")) {
                Button(model.player.isPlaying ? L("Pause Playback") : L("Play")) { model.playPause() }
                    .keyboardShortcut("p", modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
                Button(L("Stop")) { model.stop() }
                    .disabled(model.chapter == nil)
                Button(L("Play Selection in a Loop")) { model.playLooped() }
                    .keyboardShortcut("l", modifiers: [.command, .option])
                    .disabled(!model.canZoomToSelection)
                Toggle(L("Loop"), isOn: Binding(get: { model.loops }, set: { _ in model.toggleLoop() }))
                    .keyboardShortcut("l", modifiers: .command)
                Divider()
                Button(L("Go to Start")) { model.goToStart() }
                    .keyboardShortcut(.home, modifiers: .command)
                    .disabled(model.chapter == nil)
                Button(L("Go to End")) { model.goToEnd() }
                    .keyboardShortcut(.end, modifiers: .command)
                    .disabled(model.chapter == nil)
                Button(L("Back 5 Seconds")) { model.nudge(by: -5) }
                    .disabled(model.chapter == nil)
                Button(L("Forward 5 Seconds")) { model.nudge(by: 5) }
                    .disabled(model.chapter == nil)
                Divider()
                Button(L("Next Match")) { model.step(forward: true) }
                    .keyboardShortcut(.rightArrow, modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
                Button(L("Previous Match")) { model.step(forward: false) }
                    .keyboardShortcut(.leftArrow, modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
                Button(L("Clear Selection")) { model.selectRange(nil) }
                    .disabled(model.range == nil)
                Divider()
                Picker(L("Speed"), selection: Binding(get: { model.player.rate }, set: { model.player.setRate($0) })) {
                    ForEach([0.75, 1, 1.25, 1.5, 2], id: \.self) { rate in
                        Text(rate.formatted(.number.precision(.fractionLength(0...2))) + "×").tag(rate)
                    }
                }
            }
        }

        SymairaSettingsScene {
            SettingsView()
                .environment(model)
                .frame(width: 640, height: 640)
        }
    }
}
