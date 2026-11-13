import SwiftUI
import SymairaTheme
import VoiceKit

/// Heights of the lanes of the timeline, top to bottom.
private enum Lane {
    static let ruler: CGFloat = 20
    static let wave: CGFloat = 96
    static let script: CGFloat = 34
    static let gap: CGFloat = 6
    static var waveTop: CGFloat { ruler + gap }
    static var scriptTop: CGFloat { waveTop + wave + gap }
    static var height: CGFloat { scriptTop + script }
}

/// A pause whose length is being dragged.
private struct PauseDrag: Equatable {
    var item: Int
    var segment: Int
    var ms: Int
}

/// The audio track of a chapter with its script underneath: the waveform, every pause with its
/// length, and each word roughly where it is spoken. Click to select, drag the right edge of a
/// pause to change its length.
struct TimelineStrip: View {
    @Environment(AppModel.self) private var model
    let chapter: LoadedChapter
    /// Points per second.
    @Binding var zoom: Double

    @State private var offset: CGFloat = 0
    @State private var viewport: CGFloat = 0
    @State private var position = ScrollPosition(x: 0)
    @State private var drag: PauseDrag?

    private var samplesPerPoint: Double { Double(chapter.timeline.sampleRate) / zoom }
    private var contentWidth: CGFloat { max(1, CGFloat(Double(chapter.timeline.samples) / samplesPerPoint)) }

    var body: some View {
        ScrollView(.horizontal) {
            Color.clear
                .frame(width: contentWidth, height: Lane.height)
                .contentShape(Rectangle())
                .gesture(pointer)
        }
        .scrollPosition($position)
        .onScrollGeometryChange(for: [CGFloat].self) { [$0.contentOffset.x, $0.containerSize.width] } action: { _, new in
            offset = new[0]
            viewport = new[1]
        }
        .background {
            let renderer = TimelineRenderer(
                chapter: chapter, samplesPerPoint: samplesPerPoint, offset: offset, selection: model.selection,
                finder: model.finder, dragged: drag.map { ($0.item, $0.ms) })
            Canvas { context, size in renderer.draw(&context, size) }
        }
        .overlay(alignment: .topLeading) {
            Playhead(player: model.player, zoom: zoom, offset: offset)
        }
        .frame(height: Lane.height)
        .focusable()
        .onKeyPress(.space) {
            model.player.toggle()
            return .handled
        }
        .onKeyPress(.leftArrow) {
            model.step(forward: false)
            return .handled
        }
        .onKeyPress(.rightArrow) {
            model.step(forward: true)
            return .handled
        }
        .onChange(of: model.selection) { _, selection in reveal(selection) }
        .onChange(of: model.player.position) { _, seconds in follow(seconds) }
        .accessibilityElement()
        .accessibilityLabel(L("Timeline"))
        .accessibilityValue(
            L("%@ of %@", Clock.text(seconds: model.player.position), Clock.text(seconds: chapter.timeline.seconds)))
    }

    // MARK: Pointer

    private var pointer: some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                if value.translation == .zero {
                    drag = pauseEdge(at: value.startLocation.x)
                }
                guard var current = drag, case .pause(let pause) = chapter.timeline.items[current.item] else { return }
                current.ms = PauseLength.dragged(
                    from: pause.ms, by: Double(value.translation.width), pointsPerSecond: zoom)
                drag = current
            }
            .onEnded { value in
                if let finished = drag {
                    drag = nil
                    if case .pause(let pause) = chapter.timeline.items[finished.item], pause.ms != finished.ms {
                        model.select(finished.item, seek: false)
                        model.setPause(afterSegment: finished.segment, ms: finished.ms)
                    }
                    return
                }
                let sample = Int(Double(value.location.x) * samplesPerPoint)
                model.select(chapter.timeline.item(at: sample), seek: false)
                model.player.seek(to: Double(sample) / Double(chapter.timeline.sampleRate))
            }
    }

    /// The pause whose right edge is within reach of the pointer, when it can be changed.
    private func pauseEdge(at x: CGFloat) -> PauseDrag? {
        chapter.timeline.pauseHandle(near: Double(x) * samplesPerPoint, reach: 5 * samplesPerPoint)
            .map { PauseDrag(item: $0.item, segment: $0.segment, ms: $0.ms) }
    }

    // MARK: Scrolling

    /// Brings a selected item into view.
    private func reveal(_ selection: Int?) {
        guard let selection, chapter.timeline.items.indices.contains(selection), viewport > 0 else { return }
        let item = chapter.timeline.items[selection]
        let (left, right) = (
            CGFloat(Double(item.start) / samplesPerPoint), CGFloat(Double(item.start + item.samples) / samplesPerPoint)
        )
        if left < offset || right > offset + viewport {
            position.scrollTo(x: max(0, min(left - 40, contentWidth - viewport)))
        }
    }

    /// Turns the page when playback leaves the visible part.
    private func follow(_ seconds: Double) {
        guard model.player.isPlaying, viewport > 0 else { return }
        let x = CGFloat(seconds * zoom)
        if x > offset + viewport - 24 || x < offset {
            position.scrollTo(x: max(0, min(x - 40, contentWidth - viewport)))
        }
    }
}

/// The line that shows where playback is. A view of its own, so that a moving playhead does not
/// redraw the waveform.
private struct Playhead: View {
    let player: Player
    let zoom: Double
    let offset: CGFloat

    var body: some View {
        Rectangle()
            .fill(SymairaTokens.focus)
            .frame(width: 1.5, height: Lane.height)
            .offset(x: CGFloat(player.position * zoom) - offset)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

/// Draws the visible part of a timeline. A plain value, so drawing reads no live state.
struct TimelineRenderer {
    let chapter: LoadedChapter
    let samplesPerPoint: Double
    let offset: CGFloat
    let selection: Int?
    let finder: Finder
    /// Item and length in ms of a pause that is being dragged.
    let dragged: (item: Int, ms: Int)?

    private var timeline: Timeline { chapter.timeline }

    private func x(_ sample: Int) -> CGFloat { CGFloat(Double(sample) / samplesPerPoint) - offset }

    private static func font(_ weight: Double, size: CGFloat = 11.5) -> Font {
        Font(SymairaFont.ctFont(size: size, weight: weight, family: .text))
    }

    func draw(_ context: inout GraphicsContext, _ size: CGSize) {
        ruler(&context, size)
        let firstSample = Int(Double(offset) * samplesPerPoint)
        let lastSample = Int(Double(offset + size.width) * samplesPerPoint)
        guard let first = timeline.item(at: firstSample) else { return }
        for index in first..<timeline.items.count {
            let item = timeline.items[index]
            if item.start > lastSample { break }
            switch item {
            case .segment(let segment): block(&context, segment, selected: index == selection)
            case .pause(let pause): gap(&context, pause, index: index, selected: index == selection)
            }
        }
        wave(&context, size)
        var taken = [ClosedRange<CGFloat>]()
        for index in first..<timeline.items.count {
            let item = timeline.items[index]
            if item.start > lastSample { break }
            if case .segment(let segment) = item { words(&context, segment, size, taken: &taken) }
        }
    }

    private func ruler(_ context: inout GraphicsContext, _ size: CGSize) {
        let pointsPerSecond = Double(timeline.sampleRate) / samplesPerPoint
        let step = [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600].first { $0 * pointsPerSecond >= 72 } ?? 600
        var second = (Double(offset) / pointsPerSecond / step).rounded(.down) * step
        var ticks = Path()
        while second * pointsPerSecond - Double(offset) < Double(size.width) {
            let at = CGFloat(second * pointsPerSecond) - offset
            ticks.move(to: CGPoint(x: at, y: Lane.ruler - 5))
            ticks.addLine(to: CGPoint(x: at, y: Lane.ruler))
            let label = Text(Clock.text(seconds: second, tenths: step < 1))
                .font(Self.font(450, size: 10.5).monospacedDigit())
                .foregroundStyle(SymairaTokens.ink3)
            context.draw(label, at: CGPoint(x: at + 3, y: 0), anchor: .topLeading)
            second += step
        }
        context.stroke(ticks, with: .color(SymairaTokens.line), lineWidth: 1)
    }

    private func frame(start: Int, samples: Int) -> CGRect {
        CGRect(
            x: x(start), y: Lane.waveTop, width: max(1, CGFloat(Double(samples) / samplesPerPoint)),
            height: Lane.wave)
    }

    private func block(_ context: inout GraphicsContext, _ segment: SegmentItem, selected: Bool) {
        let rect = frame(start: segment.start, samples: segment.samples).insetBy(dx: 0.5, dy: 0)
        let shape = Path(roundedRect: rect, cornerRadius: 4)
        context.fill(shape, with: .color(selected ? SymairaTokens.selection : SymairaTokens.raised))
        if selected {
            context.stroke(shape, with: .color(SymairaTokens.selected), lineWidth: 1.5)
        } else if segment.status == .missing {
            context.stroke(shape, with: .color(SymairaTokens.ink3), style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
        } else {
            // In light appearance the fill alone barely stands out from the card (COLOR-4).
            context.stroke(shape, with: .color(SymairaTokens.line), lineWidth: 1)
        }
        // A state is said in words, not only shown by a color.
        let note: (String, Color)? =
            switch segment.status {
            case .ok: nil
            case .review: (L("Review"), SymairaTokens.warning)
            case .bad: (L("Differs"), SymairaTokens.critical)
            case .missing: (L("Not rendered"), SymairaTokens.ink3)
            }
        if let (text, color) = note {
            let label = context.resolve(Text(text).font(Self.font(600, size: 10.5)).foregroundStyle(color))
            if label.measure(in: rect.size).width + 10 <= rect.width {
                context.draw(label, at: CGPoint(x: rect.minX + 5, y: rect.minY + 3), anchor: .topLeading)
            }
        }
    }

    private func gap(_ context: inout GraphicsContext, _ pause: PauseItem, index: Int, selected: Bool) {
        let ms = dragged?.item == index ? dragged?.ms ?? pause.ms : pause.ms
        let rect = frame(start: pause.start, samples: pause.samples).insetBy(dx: 0.5, dy: 14)
        let shape = Path(roundedRect: rect, cornerRadius: 3)
        let marked = pause.isExplicit || dragged?.item == index
        if selected {
            context.fill(shape, with: .color(SymairaTokens.selection))
        }
        if marked || selected {
            // A pause set in the script has an outline; the usual ones are just room.
            context.stroke(
                shape, with: .color(selected ? SymairaTokens.selected : SymairaTokens.ink3),
                lineWidth: selected ? 1.5 : 1)
        }
        let label = context.resolve(
            Text(PauseLength.text(ms: ms))
                .font(Self.font(marked ? 600 : 450, size: 10.5).monospacedDigit())
                .foregroundStyle(marked ? SymairaTokens.ink : SymairaTokens.ink3))
        let needed = label.measure(in: CGSize(width: 200, height: 20)).width
        if needed + 6 <= rect.width {
            context.draw(label, at: CGPoint(x: rect.midX, y: rect.midY), anchor: .center)
        } else if marked || dragged?.item == index {
            // Too narrow for its length: say it above the gap.
            context.draw(label, at: CGPoint(x: rect.midX, y: rect.minY - 7), anchor: .center)
        }
    }

    private func wave(_ context: inout GraphicsContext, _ size: CGSize) {
        let columns = chapter.peaks.columns(
            from: Double(offset) * samplesPerPoint, samplesPerColumn: samplesPerPoint, count: Int(size.width.rounded(.up)))
        let middle = Lane.waveTop + Lane.wave / 2
        let reach = Lane.wave / 2 - 4
        var path = Path()
        for (column, range) in columns.enumerated() where range.upperBound - range.lowerBound > 0.004 {
            let at = CGFloat(column) + 0.5
            path.move(to: CGPoint(x: at, y: middle - CGFloat(range.upperBound) * reach))
            path.addLine(to: CGPoint(x: at, y: middle - CGFloat(range.lowerBound) * reach))
        }
        context.stroke(path, with: .color(SymairaTokens.ink2), lineWidth: 1)
    }

    /// The words of a segment under its audio, each at its place. Words that would run into
    /// each other are left out, so a zoomed-out timeline shows fewer words instead of an
    /// unreadable row. Stressed words go first: they are what one looks for.
    private func words(
        _ context: inout GraphicsContext, _ segment: SegmentItem, _ size: CGSize, taken: inout [ClosedRange<CGFloat>]
    ) {
        let frames = segment.wordFrames()
        let dimmed = finder != .everything && !finder.matches(.segment(segment))
        let (left, right) = (x(segment.start), x(segment.start + segment.samples))
        let stressedFirst =
            frames.filter { segment.tokens[$0.token].emphasis != .none }
            + frames.filter { segment.tokens[$0.token].emphasis == .none }
        for frame in stressedFirst {
            let token = segment.tokens[frame.token]
            let stressed = token.emphasis != .none
            let label = context.resolve(
                Text(token.text)
                    .font(Self.font(token.emphasis == .strong ? 600 : stressed ? 550 : 450))
                    .foregroundStyle(dimmed ? SymairaTokens.ink3 : stressed ? SymairaTokens.ink : SymairaTokens.ink2))
            let width = label.measure(in: CGSize(width: 400, height: 30)).width
            // At its place, but inside the block of its sentence where the block is wide enough.
            let at = max(left, min(x(frame.start), right - width))
            guard at + width >= 0, at <= size.width else { continue }
            let room = (at - 3)...(at + width + 3)
            guard !taken.contains(where: { $0.overlaps(room) }) else { continue }
            taken.append(room)
            context.draw(label, at: CGPoint(x: at, y: Lane.scriptTop + 2), anchor: .topLeading)
            if stressed {
                // Stress is marked by weight and an underline: two lines for strong, one for light.
                var line = Path()
                line.move(to: CGPoint(x: at, y: Lane.scriptTop + 20))
                line.addLine(to: CGPoint(x: at + width, y: Lane.scriptTop + 20))
                if token.emphasis == .strong {
                    line.move(to: CGPoint(x: at, y: Lane.scriptTop + 23.5))
                    line.addLine(to: CGPoint(x: at + width, y: Lane.scriptTop + 23.5))
                }
                context.stroke(line, with: .color(SymairaTokens.ink), lineWidth: 1.5)
            }
        }
    }
}
