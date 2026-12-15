import AppKit
import SwiftUI
import SymairaTheme
import UniformTypeIdentifiers
import VoiceKit

// Parts of the studio that an audio editor has around its track: the amplitude scale, an overview
// of the whole chapter, a level meter, the selection readout, keyboard transport and the export
// sheet. None of them holds audio logic; they show and steer what AppModel and Player know.

/// The head of the track: the amplitude scale next to the wave lane.
struct TrackHeader: View {
    static let width: CGFloat = 40

    var body: some View {
        Canvas { context, size in
            var ticks = Path()
            for value in [1.0, 0.5, 0, -0.5, -1.0] {
                let y = Lane.middle - CGFloat(value) * Lane.reach
                ticks.move(to: CGPoint(x: size.width - 5, y: y))
                ticks.addLine(to: CGPoint(x: size.width, y: y))
                // A real minus sign, not a hyphen.
                let label = Text(
                    value == 0
                        ? "0"
                        : value.formatted(.number.precision(.fractionLength(1))).replacingOccurrences(of: "-", with: "−"))
                    .font(Font(SymairaFont.ctFont(size: 10, weight: 450, family: .text)).monospacedDigit())
                    .foregroundStyle(SymairaTokens.ink3)
                context.draw(label, at: CGPoint(x: size.width - 7, y: y), anchor: .trailing)
            }
            context.stroke(ticks, with: .color(SymairaTokens.line), lineWidth: 1)
            for layer in SoundLayer.allCases {
                let label = Text(Self.short(layer))
                    .font(Font(SymairaFont.ctFont(size: 9.5, weight: 500, family: .text)))
                    .foregroundStyle(SymairaTokens.ink3)
                context.draw(
                    label, at: CGPoint(x: size.width - 7, y: Lane.soundRowTop(layer) + Lane.soundRow / 2), anchor: .trailing)
            }
        }
        .frame(width: Self.width, height: Lane.height)
        .accessibilityHidden(true)
    }

    /// The name of a row of the sound lane, short enough for the head of the track.
    static func short(_ layer: SoundLayer) -> String {
        switch layer {
        case .music: L("Music")
        case .ambience: L("Amb.")
        case .sfx: L("SFX")
        }
    }
}

/// The whole chapter at a glance: its waveform, where sentences need a second listen, which part
/// the track shows, the selected range and the cursor. Click or drag to move the track there.
struct OverviewStrip: View {
    @Environment(AppModel.self) private var model
    let chapter: LoadedChapter
    static let height: CGFloat = 40

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            let scale = Double(width) / max(0.01, chapter.timeline.seconds)
            ZStack(alignment: .topLeading) {
                OverviewWave(chapter: chapter)
                OverviewMarks(scale: scale)
            }
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0).onChanged { value in
                    model.center(max(0, Double(value.location.x) / scale))
                })
        }
        .frame(height: Self.height)
        .accessibilityElement()
        .accessibilityLabel(L("Overview"))
        .accessibilityValue(
            L(
                "Showing %@ to %@ of %@", Clock.text(seconds: model.visible.start),
                Clock.text(seconds: model.visible.end), Clock.text(seconds: chapter.timeline.seconds)))
        .accessibilityAdjustableAction { direction in
            let page = max(1, model.visible.length)
            let middle = model.visible.start + model.visible.length / 2
            model.center(direction == .increment ? middle + page : max(0, middle - page))
        }
        .help(L("Click or drag to move the track to that part of the chapter."))
    }
}

/// The waveform and the marks of the overview. A view of its own that reads no live state, so
/// playback and scrolling do not redraw the whole chapter.
private struct OverviewWave: View {
    let chapter: LoadedChapter

    var body: some View {
        Canvas { context, size in
            let timeline = chapter.timeline
            let samplesPerPoint = Double(timeline.samples) / max(1, Double(size.width))
            let middle = size.height / 2 + 3
            let reach = size.height / 2 - 6
            var wave = Path()
            for (column, range) in chapter.peaks.columns(
                from: 0, samplesPerColumn: samplesPerPoint, count: Int(size.width.rounded(.up))
            ).enumerated() where range.upperBound - range.lowerBound > 0.004 {
                let x = CGFloat(column) + 0.5
                wave.move(to: CGPoint(x: x, y: middle - CGFloat(range.upperBound) * reach))
                wave.addLine(to: CGPoint(x: x, y: middle - CGFloat(range.lowerBound) * reach))
            }
            context.stroke(wave, with: .color(SymairaTokens.ink3), lineWidth: 1)
            // A sentence to review is a triangle, one that differs from its text a diamond: the
            // shape says it, the color repeats it.
            for item in timeline.items {
                guard case .segment(let segment) = item, segment.status == .review || segment.status == .bad else {
                    continue
                }
                let x = CGFloat(Double(segment.start) / samplesPerPoint)
                var mark = Path()
                if segment.status == .review {
                    mark.move(to: CGPoint(x: x, y: 7))
                    mark.addLine(to: CGPoint(x: x - 4, y: 0))
                    mark.addLine(to: CGPoint(x: x + 4, y: 0))
                } else {
                    mark.move(to: CGPoint(x: x, y: 0))
                    mark.addLine(to: CGPoint(x: x + 4, y: 4))
                    mark.addLine(to: CGPoint(x: x, y: 8))
                    mark.addLine(to: CGPoint(x: x - 4, y: 4))
                }
                mark.closeSubpath()
                context.fill(
                    mark, with: .color(segment.status == .review ? SymairaTokens.warning : SymairaTokens.critical))
            }
        }
        .accessibilityHidden(true)
    }
}

/// What changes while one works: the shown part, the selected range, the cursor.
private struct OverviewMarks: View {
    @Environment(AppModel.self) private var model
    /// Points per second of the overview.
    let scale: Double

    var body: some View {
        ZStack(alignment: .topLeading) {
            if let range = model.range {
                // At least 3 points, so a short range on a long chapter is still seen.
                Rectangle()
                    .fill(SymairaTokens.selected.opacity(0.35))
                    .frame(width: max(3, CGFloat(range.length * scale)), height: OverviewStrip.height)
                    .offset(x: CGFloat(range.start * scale))
            }
            RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm / 2)
                .stroke(SymairaTokens.selected, lineWidth: 1.5)
                .frame(width: max(3, CGFloat(model.visible.length * scale)), height: OverviewStrip.height)
                .offset(x: CGFloat(model.visible.start * scale))
            Rectangle()
                .fill(SymairaTokens.focus)
                .frame(width: 1.5, height: OverviewStrip.height)
                .offset(x: CGFloat(model.player.position * scale))
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// Peak and average level while playing: a quiet groove, the average as an ink bar, the peak as a
/// tick, the peak in numbers, and the word Clip when a peak reaches full scale.
struct LevelMeter: View {
    let player: Player
    private let width: CGFloat = 88

    var body: some View {
        HStack(spacing: SymairaSpacing.xSmall) {
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(SymairaTokens.raised)
                    .overlay(Capsule().stroke(SymairaTokens.line, lineWidth: 1))
                Capsule()
                    .fill(SymairaTokens.ink)
                    .frame(width: width * Level.fraction(db: player.average))
                Rectangle()
                    .fill(SymairaTokens.ink)
                    .frame(width: 2, height: 10)
                    .offset(x: max(0, width * Level.fraction(db: player.peak) - 2))
                    .opacity(player.isPlaying ? 1 : 0)
            }
            .frame(width: width, height: 6)
            // The peak in numbers; the word Clip in its place when a peak reaches full scale.
            let clips = player.isPlaying && Level.clips(db: player.peak)
            Text(clips ? L("Clip") : player.isPlaying ? Level.text(db: player.peak) : L("– dB"))
                .font(clips ? SymairaTypography.micro : SymairaTypography.caption.monospacedDigit())
                .foregroundStyle(clips ? SymairaTokens.critical : SymairaTokens.ink2)
                .frame(width: 66, alignment: .leading)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(L("Level"))
        .accessibilityValue(player.isPlaying ? Level.text(db: player.peak) : L("Not playing"))
        .help(L("Peak level while playing. The bar shows the average, the tick the peak."))
    }
}

/// Cursor and selected range in numbers, as the selection bar of an audio editor shows them.
struct SelectionReadout: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: SymairaSpacing.large) {
            readout(L("Cursor"), Clock.text(seconds: model.player.position, tenths: true))
            if let range = model.range {
                readout(
                    L("Selection"),
                    "\(Clock.text(seconds: range.start, tenths: true)) – \(Clock.text(seconds: range.end, tenths: true))")
                readout(L("Length"), Clock.text(seconds: range.length, tenths: true))
            } else {
                Text(L("Drag in the track to select a stretch, double-click to select a sentence."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
            Spacer(minLength: SymairaSpacing.medium)
            MarkLegend()
            Text(L("Word positions are estimated"))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
        }
        .lineLimit(1)
    }

    private func readout(_ label: String, _ value: String) -> some View {
        HStack(spacing: SymairaSpacing.xSmall) {
            Text(label)
                .font(SymairaTypography.label)
                .foregroundStyle(SymairaTokens.ink3)
            Text(value)
                .font(SymairaTypography.caption.monospacedDigit())
                .foregroundStyle(SymairaTokens.ink)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Explains the marks of the overview, when the chapter has any.
private struct MarkLegend: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let counts = model.chapter?.timeline.counts
        HStack(spacing: SymairaSpacing.medium) {
            if let review = counts?.review, review > 0 {
                mark(review: true, L("%d to review", review))
            }
            if let bad = counts?.bad, bad > 0 {
                mark(review: false, L("%d differ", bad))
            }
        }
    }

    private func mark(review: Bool, _ text: String) -> some View {
        HStack(spacing: SymairaSpacing.xSmall) {
            Canvas { context, _ in
                var shape = Path()
                if review {
                    shape.move(to: CGPoint(x: 5, y: 9))
                    shape.addLine(to: CGPoint(x: 1, y: 2))
                    shape.addLine(to: CGPoint(x: 9, y: 2))
                } else {
                    shape.move(to: CGPoint(x: 5, y: 1))
                    shape.addLine(to: CGPoint(x: 9, y: 5))
                    shape.addLine(to: CGPoint(x: 5, y: 9))
                    shape.addLine(to: CGPoint(x: 1, y: 5))
                }
                shape.closeSubpath()
                context.fill(shape, with: .color(review ? SymairaTokens.warning : SymairaTokens.critical))
            }
            .frame(width: 10, height: 10)
            .accessibilityHidden(true)
            Text(text)
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink2)
        }
    }
}

/// Keys of an audio editor while the studio is in front and no text field is being edited:
/// space plays and pauses, shift-space loops the selection, Home and End jump, the arrows step
/// through matches (with option: five seconds), Esc clears the selected range.
struct TransportKeys: NSViewRepresentable {
    let handle: @MainActor (_ keyCode: UInt16, _ modifiers: NSEvent.ModifierFlags) -> Bool

    func makeNSView(context: Context) -> KeyView { KeyView(handle: handle) }
    func updateNSView(_ view: KeyView, context: Context) { view.handle = handle }

    final class KeyView: NSView {
        var handle: @MainActor (UInt16, NSEvent.ModifierFlags) -> Bool
        private var monitor: Any?

        init(handle: @escaping @MainActor (UInt16, NSEvent.ModifierFlags) -> Bool) {
            self.handle = handle
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not used") }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                let (code, modifiers, number) = (
                    event.keyCode, event.modifierFlags.intersection(.deviceIndependentFlagsMask), event.windowNumber
                )
                let handled = MainActor.assumeIsolated { () -> Bool in
                    guard let self, let window = self.window, window.windowNumber == number,
                        window.attachedSheet == nil, !(window.firstResponder is NSText)
                    else { return false }
                    return self.handle(code, modifiers)
                }
                return handled ? nil : event
            }
        }
    }
}

/// Options for `symsound export`, then the save panel.
struct ExportSheet: View {
    @Environment(AppModel.self) private var model
    @State private var narrator = ""

    var body: some View {
        @Bindable var model = model
        let options = model.exportOptions
        NavigationStack {
            Form {
                bookSection
                Section(L("File")) {
                    Toggle(isOn: $model.exportOptions.acx) {
                        Text(L("Audible (ACX)"))
                        Text(
                            options.acx
                                ? L("One MP3 per chapter, 192 kbit/s, 44.1 kHz, −20 LUFS, peaks below −3 dB.")
                                : L("Sets everything below to what Audible asks for."))
                    }
                    .toggleStyle(.switch)
                    .tint(SymairaTokens.selected)
                    .accessibilityLabel(L("Audible (ACX)"))
                    LabeledContent {
                        SymairaSegmentedControl(
                            L("Format"), selection: $model.exportOptions.format,
                            options: [
                                (ExportOptions.Format.m4b, "M4B"), (.m4a, "M4A"), (.mp3, "MP3"), (.wav, "WAV"),
                            ])
                            .disabled(options.acx)
                            .symairaFormRowControl()
                    } label: {
                        Text(L("Format"))
                        Text(formatDescription(options.format))
                    }
                    Picker(selection: $model.exportOptions.bitrate) {
                        ForEach([64, 96, 128, 192], id: \.self) { Text(L("%d kbit/s", $0)).tag($0) }
                    } label: {
                        Text(L("Bit Rate"))
                        Text(
                            options.format.takesBitrate
                                ? L("96 kbit/s is plenty for speech.") : L("WAV is uncompressed and has no bit rate."))
                    }
                    .pickerStyle(.menu)
                    .disabled(!options.format.takesBitrate || options.acx)
                }
                Section {
                    Picker(
                        L("Target"),
                        selection: Binding(
                            get: { model.exportOptions.lufs ?? 0 },
                            set: { model.exportOptions.lufs = $0 == 0 ? nil : $0 })
                    ) {
                        Text(L("As Rendered")).tag(0.0)
                        Text(L("−16 LUFS, Podcast")).tag(-16.0)
                        Text(L("−19 LUFS, Audiobook")).tag(-19.0)
                        Text(L("−23 LUFS, Broadcast")).tag(-23.0)
                        Text(L("−20 LUFS, Audible")).tag(-20.0)
                    }
                    .pickerStyle(.menu)
                    .disabled(options.acx)
                } header: {
                    Text(L("Loudness"))
                } footer: {
                    Text(L("Needs FFmpeg. Podcasts usually aim for −16 LUFS, audiobooks for about −19 LUFS. Peaks are kept below −1.5 dB."))
                }
                Section(L("Chapters")) {
                    if let chapters = model.info?.project.chapters, chapters.count > 1 {
                        LabeledContent(L("Chapters")) {
                            SymairaSegmentedControl(
                                L("Chapters"),
                                selection: Binding(
                                    get: { model.exportOptions.chapter ?? -1 },
                                    set: { model.exportOptions.chapter = $0 < 0 ? nil : $0 }),
                                options: [(-1, L("All")), (model.chapterIndex, L("This Chapter"))])
                                .symairaFormRowControl()
                        }
                    }
                    Toggle(isOn: $model.exportOptions.split) {
                        Text(L("One File per Chapter"))
                        Text(
                            options.split
                                ? L("You choose a folder; every chapter becomes its own file.")
                                : L("One file with chapter marks."))
                    }
                    .toggleStyle(.switch)
                    .tint(SymairaTokens.selected)
                    .disabled(options.acx)
                    .accessibilityLabel(L("One File per Chapter"))
                }
            }
            .formStyle(.grouped)
            // Form rows are tools (workbench tier); the sheet footer is the page tier (CTRL-1).
            .symairaControlTier(.workbench)
            .navigationTitle(L("Export"))
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(L("Cancel")) { model.showsExport = false }
                        .symairaButtonStyle(.secondary)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(L("Choose Destination…")) {
                        // A narrator typed without Return still goes into the script before the export.
                        Task {
                            await model.setNarrator(narrator)
                            model.export()
                        }
                    }
                    .symairaButtonStyle(.primary)
                }
            }
        }
        .symairaControlTier(.page)
        .frame(width: 580, height: 760)
        .onAppear { narrator = model.info?.project.narrator ?? "" }
    }

    /// Cover and narrator live in the head of the script, so every export of it carries them.
    private var bookSection: some View {
        Section {
            LabeledContent {
                HStack(spacing: SymairaSpacing.small) {
                    if let file = model.coverFile, let image = NSImage(contentsOf: file) {
                        Image(nsImage: image)
                            .resizable()
                            .aspectRatio(contentMode: .fill)
                            .frame(width: 32, height: 32)
                            .clipShape(RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm))
                            .accessibilityHidden(true)
                    }
                    if model.coverFile != nil {
                        Button(L("Remove")) { Task { await model.setCover(nil) } }
                            .symairaButtonStyle(.secondary)
                    }
                    Button(L("Choose Image…"), action: chooseCover)
                        .symairaButtonStyle(.secondary)
                }
            } label: {
                Text(L("Cover"))
                Text(coverDescription)
            }
            LabeledContent {
                TextField(L("Narrator"), text: $narrator, prompt: Text(L("Name")))
                    .labelsHidden()
                    .frame(width: 280)
                    .onSubmit { Task { await model.setNarrator(narrator) } }
                    .accessibilityLabel(L("Narrator"))
            } label: {
                Text(L("Narrator"))
                Text(L("Shown as album artist and composer."))
            }
        } header: {
            Text(L("Book"))
        } footer: {
            Text(L("Written into the head of the script. M4B, M4A and MP3 carry the cover for players such as Apple Books; Audible takes its cover separately."))
        }
    }

    private var coverDescription: String {
        guard let file = model.coverFile else { return L("No cover yet.") }
        return FileManager.default.fileExists(atPath: file.path)
            ? file.lastPathComponent : L("%@ was not found.", file.lastPathComponent)
    }

    private func chooseCover() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.png, .jpeg, .gif, .webP, .bmp, .tiff]
        if let script = model.script { panel.directoryURL = script.deletingLastPathComponent() }
        if panel.runModal() == .OK, let url = panel.url { Task { await model.setCover(url) } }
    }

    private func formatDescription(_ format: ExportOptions.Format) -> String {
        switch format {
        case .m4b: L("Audiobook with chapter marks, for Apple Books and most players.")
        case .m4a: L("AAC audio with chapter marks.")
        case .mp3: L("Plays everywhere; chapter marks only in some players.")
        case .wav: L("Uncompressed, for further editing.")
        }
    }
}
