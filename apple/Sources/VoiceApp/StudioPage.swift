import AppKit
import SwiftUI
import SymairaTheme
import VoiceKit

// Screen card (GUIDELINES section 2)
// Destination: Studio, the first of three (Studio, Voices, Import).
// Job: turn the open script into audio. Primary action: Render.
// Data: `symsound layout` for the overview, then timeline.json, mix.pk and mix.wav of the open
//       chapter from the workspace next to the script. Read again after every edit and render.
// States: no tool (error with the way to Settings), no script (empty with Create Script and
//         Open Script; with an empty voice library it leads to Voices first), reading (loading),
//         script cannot be laid out (Edit Text or Retry), nothing to say yet (empty with Write
//         Text), notes on the script (folded warning above track or text). Text mode: see
//         ScriptWriter.
// Density: workbench over the full width: audio track on top, script and inspector below.
// Platform: macOS workspace. Keys: voice_zoom, voice_last_script. Transport keys of an audio editor
//           (Space, Shift-Space, Home, End, arrows, Esc) while no text field is edited.

/// The workbench: the audio of a chapter as a track, its script underneath, and an inspector for
/// the selected sentence or pause.
struct StudioPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        @Bindable var model = model
        SymairaPage(title: title, subtitle: subtitle, scrolls: false, maxWidth: .infinity) {
            if model.script != nil, model.client != nil {
                SymairaSegmentedControl(
                    L("View"),
                    selection: Binding(get: { model.studioMode }, set: { mode in Task { await model.setMode(mode) } }),
                    options: [(StudioMode.audio, L("Audio")), (StudioMode.text, L("Text"))]
                )
                .help(L("Listen and fine-tune, or write the script as text."))
            }
            if model.info != nil, model.studioMode == .audio { ActionBar() }
        } content: {
            if model.client == nil {
                SymairaPageEmpty(
                    icon: .warning, title: L("Command Line Tool Not Found"),
                    message: L("Symaira Soundworks works through the symsound command line tool. Install it with make install, or set its path in Settings.")
                ) {
                    Button(L("Open Settings")) { openSettings() }
                        .symairaButtonStyle(.primary)
                }
            } else if model.script == nil, model.hasNoVoices {
                SymairaPageEmpty(
                    icon: .microphone, title: L("No Voice Yet"),
                    message: L("Every script is spoken by a voice from the library, and the library is empty. Generate a voice from a description or clone one from a recording first.")
                ) {
                    Button(L("Open Voices")) { model.destination = .voices }
                        .symairaButtonStyle(.primary)
                    Button(L("Create Script…")) { model.showsNewScript = true }
                        .symairaButtonStyle(.secondary)
                }
            } else if model.script == nil {
                SymairaPageEmpty(
                    icon: .document, title: L("No Script Open"),
                    message: L("Write a podcast or an audiobook from the first line, paste a text, open a script, or turn a document into one under Import.")
                ) {
                    Button(L("Create Script…")) { model.showsNewScript = true }
                        .symairaButtonStyle(.primary)
                    Button(L("Open Script…")) { model.chooseScript() }
                        .symairaButtonStyle(.secondary)
                }
            } else {
                VStack(alignment: .leading, spacing: SymairaSpacing.medium) {
                    if model.studioMode == .text {
                        if let notice = model.notice {
                            SymairaNotice(message: notice.message, tone: notice.tone, onDismiss: { model.notice = nil })
                        }
                        ScriptNotes(warnings: model.scriptWarnings)
                        ScriptWriter()
                    } else if case .failed(let message) = model.project {
                        SymairaPageEmpty(icon: .warning, title: L("Script Cannot Be Read"), message: message) {
                            Button(L("Edit Text")) { Task { await model.setMode(.text) } }
                                .symairaButtonStyle(.primary)
                            Button(L("Retry")) { Task { await model.reload() } }
                                .symairaButtonStyle(.secondary)
                        }
                    } else {
                        SymairaPageState(
                            state: model.project, loading: L("Reading script…"), retry: { Task { await model.reload() } }
                        ) { info in
                            if info.project.chapters.isEmpty {
                                SymairaPageEmpty(
                                    icon: .edit, title: L("Nothing to Say Yet"),
                                    message: L("The script has no text. Write or paste it under Text.")
                                ) {
                                    Button(L("Write Text")) { Task { await model.setMode(.text) } }
                                        .symairaButtonStyle(.primary)
                                }
                            } else {
                                Workbench(info: info)
                            }
                        }
                    }
                }
            }
        }
        .sheet(isPresented: $model.showsNewScript) {
            NewScriptSheet().environment(model)
        }
    }

    private var title: String {
        model.info?.project.title
            ?? model.script.map { $0.deletingPathExtension().lastPathComponent.replacingOccurrences(of: ".voice", with: "") }
            ?? L("Studio")
    }

    private var subtitle: String? {
        guard let project = model.info?.project else { return nil }
        return Self.subtitle(for: project)
    }

    static func subtitle(for project: Project) -> String {
        var parts = [
            project.chapters.count == 1 ? L("1 chapter") : L("%d chapters", project.chapters.count),
            Clock.text(seconds: project.seconds),
            project.counts.segments == 1 ? L("1 sentence") : L("%d sentences", project.counts.segments),
        ]
        if project.counts.missing > 0 { parts.append(L("%d not rendered", project.counts.missing)) }
        if let missingSounds = project.counts.soundsMissing, missingSounds > 0 {
            parts.append(missingSounds == 1 ? L("1 sound not made") : L("%d sounds not made", missingSounds))
        }
        if project.counts.review + project.counts.bad > 0 {
            parts.append(L("%d to review", project.counts.review + project.counts.bad))
        }
        return parts.joined(separator: " · ")
    }
}

/// Transport and level on the left, export and render on the right. Its height is fixed by the page.
private struct ActionBar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let player = model.player
        SymairaGlassEffectContainer(spacing: 0) {
            HStack(spacing: SymairaSpacing.small) {
                IconButton(player.isPlaying ? L("Pause Playback") : L("Play"), icon: player.isPlaying ? .pause : .play) {
                    model.playPause()
                }
                .help(player.isPlaying ? L("Pause Playback (Space)") : L("Play (Space)"))
                IconButton(L("Stop"), icon: .stop) { model.stop() }
                    .help(L("Stop and go back to where playback started"))
            }
        }
        .disabled(player.duration == 0)
        HStack(alignment: .firstTextBaseline, spacing: SymairaSpacing.xSmall) {
            Text(Clock.text(seconds: player.position, tenths: true))
                .font(SymairaTypography.readout)
                .foregroundStyle(SymairaTokens.ink)
            Text("/ \(Clock.text(seconds: player.duration, tenths: true))")
                .font(SymairaTypography.caption.monospacedDigit())
                .foregroundStyle(SymairaTokens.ink3)
        }
        .frame(minWidth: 132, alignment: .leading)
        .accessibilityElement(children: .combine)
        // Only the meter gives way in a narrow window. A ViewThatFits around the extra-large native
        // controls as well made AppKit's layout oscillate until it gave up (crash in _layoutViewTree).
        ViewThatFits(in: .horizontal) {
            LevelMeter(player: player)
            Color.clear.frame(width: 0, height: 0)
        }
        Spacer(minLength: SymairaSpacing.medium)
        Button(L("Export…")) { model.showsExport = true }
            .symairaButtonStyle(.secondary)
            .fixedSize()
            .disabled(model.isRendering || model.isApplying)
        if model.isRendering {
            Button(L("Stop Rendering")) { model.stopRendering() }
                .symairaButtonStyle(.primary)
                .frame(minWidth: 150)
        } else {
            Button(L("Render")) { model.render() }
                .symairaButtonStyle(.primary)
                .frame(minWidth: 150)
                .disabled(model.isApplying)
        }
    }
}

/// How the chapter is listened to: loop and speed. Neither changes the exported audio.
private struct ListeningControls: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        loop
        speed
    }

    private var loop: some View {
        Toggle(L("Loop"), isOn: Binding(get: { model.loops }, set: { _ in model.toggleLoop() }))
            .toggleStyle(.switch)
            .tint(SymairaTokens.selected)
            .fixedSize()
            .help(L("Repeat the selected range while it plays (Shift-Space)"))
            .accessibilityLabel(L("Loop"))
    }

    private var speed: some View {
        Picker(L("Speed"), selection: Binding(get: { model.player.rate }, set: { model.player.setRate($0) })) {
            ForEach([0.75, 1, 1.25, 1.5, 2] as [Double], id: \.self) { rate in
                Text(rate.formatted(.number.precision(.fractionLength(0...2))) + "×").tag(rate)
            }
        }
        .pickerStyle(.menu)
        .labelsHidden()
        .fixedSize()
        .help(L("Playback speed for listening. The exported audio is not changed."))
    }
}

private struct Workbench: View {
    @Environment(AppModel.self) private var model
    let info: RenderInfo

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: SymairaSpacing.medium) {
            if let notice = model.notice {
                SymairaNotice(message: notice.message, tone: notice.tone, onDismiss: { model.notice = nil })
            }
            ScriptNotes(warnings: model.scriptWarnings)
            if let progress = model.progress {
                HStack(spacing: SymairaSpacing.medium) {
                    ProgressView(value: Double(progress.done), total: Double(max(progress.of, 1)))
                    Text(
                        progress.of == 0
                            ? L("Starting the voice model…")
                            : progress.sounds
                                ? L("%d of %d sounds made", progress.done, progress.of)
                                : L("%d of %d sentences done", progress.done, progress.of)
                    )
                    .font(SymairaTypography.caption.monospacedDigit())
                    .foregroundStyle(SymairaTokens.ink2)
                    .frame(width: 190, alignment: .trailing)
                }
            }
            if let chapter = model.chapter {
                HStack(spacing: SymairaSpacing.small) {
                    if let chapters = model.info?.project.chapters, chapters.count > 1 {
                        Picker(L("Chapter"), selection: Binding(get: { model.chapterIndex }, set: { model.selectChapter($0) })) {
                            ForEach(chapters, id: \.index) { chapter in
                                Text("\(chapter.index + 1). \(chapter.title)").tag(chapter.index)
                            }
                        }
                        .pickerStyle(.menu)
                        .labelsHidden()
                        .fixedSize()
                    }
                    Picker(L("Find"), selection: $model.finder) {
                        Text(L("All")).tag(Finder.everything)
                        Text(L("Set Pauses")).tag(Finder.pauses)
                        Text(L("Emphasis")).tag(Finder.emphasis)
                        Text(L("Review")).tag(Finder.review)
                    }
                    // A filter with “All” as the unfiltered default is a menu (GUIDELINES FORM-5).
                    .pickerStyle(.menu)
                    .fixedSize()
                    SymairaGlassEffectContainer(spacing: 0) {
                        HStack(spacing: SymairaSpacing.small) {
                            IconButton(L("Previous Match"), icon: .back) { model.step(forward: false) }
                                .help(L("Previous Match (Left Arrow)"))
                            IconButton(L("Next Match"), icon: .forward) { model.step(forward: true) }
                                .help(L("Next Match (Right Arrow)"))
                        }
                    }
                    Button(L("Sound…")) { model.openSoundLab() }
                        .symairaButtonStyle(.secondary)
                        .fixedSize()
                        .disabled(model.isRendering || model.isApplying)
                        .help(L("Try music or a sound effect from a description and put it into the script."))
                    Spacer(minLength: SymairaSpacing.medium)
                    ListeningControls()
                    // Whole chapter and zoom to the selection live in the View menu (⌘0, ⌘E) and the
                    // track's context menu.
                    SymairaGlassEffectContainer(spacing: 0) {
                        HStack(spacing: SymairaSpacing.small) {
                            IconButton(L("Zoom Out"), icon: .zoomOut) { model.zoomOut() }
                                .help(L("Zoom Out (⌘-)"))
                            IconButton(L("Zoom In"), icon: .zoomIn) { model.zoomIn() }
                                .help(L("Zoom In (⌘+)"))
                        }
                    }
                }
                VStack(alignment: .leading, spacing: SymairaSpacing.small) {
                    HStack(spacing: 0) {
                        TrackHeader()
                        TimelineStrip(chapter: chapter)
                    }
                    HStack(spacing: 0) {
                        Color.clear.frame(width: TrackHeader.width, height: 1)
                        OverviewStrip(chapter: chapter)
                    }
                    SymairaFormDivider()
                    SelectionReadout()
                }
                .symairaCard(padding: SymairaSpacing.small)
                HStack(alignment: .top, spacing: SymairaSpacing.medium) {
                    ScriptList(chapter: chapter)
                    Inspector(chapter: chapter, voices: info.project.voices)
                        .frame(width: 320)
                }
                .frame(minHeight: 240, alignment: .top)
            } else {
                ProgressView(L("Reading chapter…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(TransportKeys { code, modifiers in key(code, modifiers) })
        .sheet(isPresented: $model.showsExport) {
            ExportSheet().environment(model)
        }
        .sheet(item: $model.soundLab) { request in
            SoundLab(request: request).environment(model)
        }
    }

    /// Keys of an audio editor; see `TransportKeys`.
    private func key(_ code: UInt16, _ modifiers: NSEvent.ModifierFlags) -> Bool {
        guard model.chapter != nil else { return false }
        let flags = modifiers.subtracting([.function, .numericPad, .capsLock])
        switch (code, flags) {
        case (49, []): model.playPause()
        case (49, [.shift]): model.playLooped()
        case (115, []): model.goToStart()
        case (119, []): model.goToEnd()
        case (123, []): model.step(forward: false)
        case (124, []): model.step(forward: true)
        case (123, [.option]): model.nudge(by: -5)
        case (124, [.option]): model.nudge(by: 5)
        case (53, []):
            guard model.range != nil else { return false }
            model.selectRange(nil)
        default: return false
        }
        return true
    }
}

/// What the tool leaves out of the script or does differently, with the line it is about
/// (`warnings` of `symsound layout` and `check`). One line until it is opened, so it never pushes
/// the track away; nothing at all when there is nothing to say.
struct ScriptNotes: View {
    let warnings: [PlanWarning]
    @State private var isExpanded = false

    var body: some View {
        if !warnings.isEmpty {
            DisclosureGroup(isExpanded: $isExpanded) {
                VStack(alignment: .leading, spacing: SymairaSpacing.xSmall) {
                    ForEach(Array(warnings.enumerated()), id: \.offset) { _, warning in
                        Text(Self.text(warning))
                            .symairaText(.secondary)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(.top, SymairaSpacing.xSmall)
            } label: {
                SymairaStatusLabel(Self.title(count: warnings.count), tone: .warning)
            }
            .symairaCard(padding: SymairaSpacing.small)
        }
    }

    static func title(count: Int) -> String {
        count == 1 ? L("1 note on this script") : L("%d notes on this script", count)
    }

    /// A note about the script as a whole has line 0 and no line number.
    static func text(_ warning: PlanWarning) -> String {
        warning.line > 0 ? L("Line %d: %@", warning.line, warning.message) : warning.message
    }
}
