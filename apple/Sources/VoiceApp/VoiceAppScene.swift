import SwiftUI
import SymairaTheme
import VoiceKit

/// Scenes of the app: one window with the workspace, and Settings (⌘,).
public struct VoiceAppScene: Scene {
    @State private var model = AppModel()
    @AppStorage(Preference.appearance) private var appearance: SymairaAppearance = .system

    public init() {}

    public var body: some Scene {
        Window(L("Symaira Voice"), id: "main") {
            MainView()
                .environment(model)
                .frame(minWidth: 1000, minHeight: 640)
                .onAppear { appearance.apply() }
                .onChange(of: appearance) { _, new in new.apply() }
        }
        .symairaWorkspaceWindow()
        .defaultSize(width: 1320, height: 860)
        .commands {
            SymairaCommands(
                destinations: Destination.allCases.map { (value: $0, label: $0.label) }, selection: $model.destination)
            CommandGroup(replacing: .newItem) {
                Button(L("Open Script…")) { model.chooseScript() }
                    .keyboardShortcut("o", modifiers: .command)
            }
            CommandGroup(after: .toolbar) {
                Button(L("Reload Script")) { Task { await model.reload() } }
                    .keyboardShortcut("r", modifiers: .command)
                    .disabled(model.script == nil)
            }
            CommandMenu(L("Studio")) {
                Button(L("Render")) { model.render() }
                    .keyboardShortcut(.return, modifiers: .command)
                    .disabled(model.info == nil || model.isRendering)
                Button(L("Render This Chapter")) { model.render(wholeScript: false) }
                    .keyboardShortcut(.return, modifiers: [.command, .shift])
                    .disabled(model.info == nil || model.isRendering)
                Button(L("Stop Rendering")) { model.stopRendering() }
                    .keyboardShortcut(".", modifiers: .command)
                    .disabled(!model.isRendering)
                Divider()
                Button(model.player.isPlaying ? L("Pause Playback") : L("Play")) { model.player.toggle() }
                    .keyboardShortcut("p", modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
                Button(L("Next Match")) { model.step(forward: true) }
                    .keyboardShortcut(.rightArrow, modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
                Button(L("Previous Match")) { model.step(forward: false) }
                    .keyboardShortcut(.leftArrow, modifiers: [.command, .option])
                    .disabled(model.chapter == nil)
            }
        }

        SymairaSettingsScene {
            SettingsView()
                .environment(model)
                .frame(width: 640, height: 640)
        }
    }
}
