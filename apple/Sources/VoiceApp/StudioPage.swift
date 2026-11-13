import SwiftUI
import SymairaTheme
import VoiceKit

// Screen card (GUIDELINES section 2)
// Destination: Studio, the first of three (Studio, Voices, Import).
// Job: turn the open script into audio. Primary action: Render.
// Data: `symvoice layout` for the overview, then timeline.json, mix.pk and mix.wav of the open
//       chapter from the workspace next to the script. Read again after every edit and render.
// States: no tool (error with the way to Settings), no script (empty with Open Script),
//         reading (loading), script cannot be read (error with Retry).
// Density: workbench over the full width: audio track on top, script and inspector below.
// Platform: macOS workspace. Keys: voice_zoom, voice_last_script.

/// The workbench: the audio of a chapter as a track, its script underneath, and an inspector for
/// the selected sentence or pause.
struct StudioPage: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        SymairaPage(title: title, subtitle: subtitle, scrolls: false, maxWidth: .infinity) {
            if model.info != nil { ActionBar() }
        } content: {
            if model.client == nil {
                SymairaPageEmpty(
                    icon: .warning, title: L("Command Line Tool Not Found"),
                    message: L("Symaira Voice works through the symvoice command line tool. Install it with make install, or set its path in Settings.")
                ) {
                    Button(L("Open Settings")) { openSettings() }
                        .symairaButtonStyle(.primary)
                }
            } else if model.script == nil {
                SymairaPageEmpty(
                    icon: .document, title: L("No Script Open"),
                    message: L("Open a script, or turn a document into one under Import.")
                ) {
                    Button(L("Open Script…")) { model.chooseScript() }
                        .symairaButtonStyle(.primary)
                }
            } else {
                SymairaPageState(
                    state: model.project, loading: L("Reading script…"), retry: { Task { await model.reload() } }
                ) { info in
                    Workbench(info: info)
                }
            }
        }
    }

    private var title: String {
        model.info?.project.title ?? model.script?.deletingPathExtension().lastPathComponent ?? L("Studio")
    }

    private var subtitle: String? {
        guard let project = model.info?.project else { return nil }
        var parts = [
            project.chapters.count == 1 ? L("1 chapter") : L("%d chapters", project.chapters.count),
            Clock.text(seconds: project.seconds),
            project.counts.segments == 1 ? L("1 sentence") : L("%d sentences", project.counts.segments),
        ]
        if project.counts.missing > 0 { parts.append(L("%d not rendered", project.counts.missing)) }
        if project.counts.review + project.counts.bad > 0 {
            parts.append(L("%d to review", project.counts.review + project.counts.bad))
        }
        return parts.joined(separator: " · ")
    }
}

/// Transport on the left, export and render on the right. Its height is fixed by the page.
private struct ActionBar: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let player = model.player
        SymairaIconButton(player.isPlaying ? L("Pause Playback") : L("Play"), icon: player.isPlaying ? .pause : .play) {
            player.toggle()
        }
        .help(player.isPlaying ? L("Pause Playback") : L("Play"))
        .disabled(player.duration == 0)
        Text("\(Clock.text(seconds: player.position, tenths: true)) / \(Clock.text(seconds: player.duration))")
            .font(SymairaTypography.body.monospacedDigit())
            .foregroundStyle(SymairaTokens.ink2)
            .frame(minWidth: 104, alignment: .leading)
        if let chapters = model.info?.project.chapters, chapters.count > 1 {
            SymairaFilterMenu(
                L("Chapter"),
                selection: Binding(get: { model.chapterIndex }, set: { model.selectChapter($0) }),
                options: chapters.map { (value: $0.index, label: "\($0.index + 1). \($0.title)") })
        }
        Spacer(minLength: SymairaSpacing.medium)
        Menu {
            Button(L("M4A with Chapter Marks…")) { model.export(format: "m4a") }
            Button(L("M4B Audiobook…")) { model.export(format: "m4b") }
            Button(L("MP3…")) { model.export(format: "mp3") }
            Button(L("WAV…")) { model.export(format: "wav") }
        } label: {
            // A menu label shows only text and images (ICON-4); one row, or each becomes a button.
            HStack(spacing: SymairaSpacing.xSmall) {
                Text(L("Export"))
                Image(symairaIcon: .expand, size: 14)
            }
        }
        .menuStyle(.button)
        .symairaButtonStyle(.secondary)
        .fixedSize()
        .accessibilityLabel(L("Export"))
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

private struct Workbench: View {
    @Environment(AppModel.self) private var model
    @AppStorage(Preference.zoom) private var zoom = 140.0
    let info: RenderInfo

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: SymairaSpacing.medium) {
            if let notice = model.notice {
                SymairaNotice(message: notice.message, tone: notice.tone, onDismiss: { model.notice = nil })
            }
            if let progress = model.progress {
                HStack(spacing: SymairaSpacing.medium) {
                    ProgressView(value: Double(progress.done), total: Double(max(progress.of, 1)))
                        .progressViewStyle(SymairaProgressStyle())
                    Text(
                        progress.of == 0
                            ? L("Starting the voice model…") : L("%d of %d sentences done", progress.done, progress.of)
                    )
                    .font(SymairaTypography.caption.monospacedDigit())
                    .foregroundStyle(SymairaTokens.ink2)
                    .frame(width: 190, alignment: .trailing)
                }
            }
            if let chapter = model.chapter {
                HStack(spacing: SymairaSpacing.small) {
                    SymairaSegmentedControl(
                        L("Find"), selection: $model.finder,
                        options: [
                            (value: Finder.everything, label: L("All")),
                            (value: Finder.pauses, label: L("Set Pauses")),
                            (value: Finder.emphasis, label: L("Emphasis")),
                            (value: Finder.review, label: L("Review")),
                        ]
                    )
                    .frame(maxWidth: 460)
                    SymairaIconButton(L("Previous Match"), icon: .back) { model.step(forward: false) }
                        .help(L("Previous Match"))
                    SymairaIconButton(L("Next Match"), icon: .forward) { model.step(forward: true) }
                        .help(L("Next Match"))
                    Spacer()
                    Text(L("Word positions are estimated"))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                    SymairaIconButton(L("Zoom Out"), icon: .zoomOut) { zoom = max(8, zoom / 1.5) }
                        .help(L("Zoom Out"))
                    SymairaIconButton(L("Zoom In"), icon: .zoomIn) { zoom = min(480, zoom * 1.5) }
                        .help(L("Zoom In"))
                }
                TimelineStrip(chapter: chapter, zoom: $zoom)
                    .symairaCard(padding: SymairaSpacing.small)
                HStack(alignment: .top, spacing: SymairaSpacing.medium) {
                    ScriptList(chapter: chapter)
                    Inspector(chapter: chapter, voices: info.project.voices)
                        .frame(width: 320)
                }
            } else {
                SymairaLoadingState(L("Reading chapter…"))
            }
        }
    }
}
