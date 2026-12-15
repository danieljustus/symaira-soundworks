import AppKit
import SwiftUI
import SymairaTheme
import VoiceKit

/// Heights of the lanes of the timeline, top to bottom. The track header uses them too.
enum Lane {
    static let ruler: CGFloat = 20
    static let wave: CGFloat = 112
    static let script: CGFloat = 34
    static let gap: CGFloat = 6
    /// One row each for music, ambience and sound effects.
    static let soundRow: CGFloat = 15
    static var waveTop: CGFloat { ruler + gap }
    static var scriptTop: CGFloat { waveTop + wave + gap }
    static var soundTop: CGFloat { scriptTop + script }
    static var height: CGFloat { soundTop + soundRow * CGFloat(SoundLayer.allCases.count) }

    /// Top of the row of a layer in the sound lane.
    static func soundRowTop(_ layer: SoundLayer) -> CGFloat {
        soundTop + soundRow * CGFloat(SoundLayer.allCases.firstIndex(of: layer) ?? 0)
    }

    /// The layer of the sound row at a height, if it is one.
    static func soundLayer(at y: CGFloat) -> SoundLayer? {
        guard y >= soundTop else { return nil }
        let row = Int((y - soundTop) / soundRow)
        return SoundLayer.allCases.indices.contains(row) ? SoundLayer.allCases[row] : nil
    }
    /// How far a full-scale sample reaches from the middle of the wave lane.
    static var reach: CGFloat { wave / 2 - 4 }
    static var middle: CGFloat { waveTop + wave / 2 }
}

/// A pause whose length is being dragged.
private struct PauseDrag: Equatable {
    var item: Int
    var segment: Int
    var ms: Int
}

/// What the pointer is doing in the track.
private enum PointerMode: Equatable {
    /// Pressed, not moved far enough to be a drag.
    case pending
    /// Dragging the end of a pause.
    case pause(PauseDrag)
    /// Selecting a range from a moment, in seconds.
    case range(from: Double)
}

/// A pinch that started at a moment of the track.
private struct Pinch {
    var zoom: Double
    var anchor: Double
    var x: Double
}

/// The audio track of a chapter with its script underneath: the waveform, every pause with its
/// length, and each word roughly where it is spoken. As in an audio editor: click to place the
/// cursor, drag to select a range, double-click to select a sentence, shift-click to extend,
/// pinch to zoom. Dragging the right edge of a pause changes its length.
struct TimelineStrip: View {
    @Environment(AppModel.self) private var model
    let chapter: LoadedChapter

    @State private var offset: CGFloat = 0
    @State private var viewport: CGFloat = 0
    @State private var position = ScrollPosition(x: 0)
    @State private var mode: PointerMode?
    @State private var pinch: Pinch?

    /// Points per second.
    private var zoom: Double { model.zoom }
    private var samplesPerPoint: Double { Double(chapter.timeline.sampleRate) / zoom }
    private var contentWidth: CGFloat { max(1, CGFloat(Double(chapter.timeline.samples) / samplesPerPoint)) }

    private var dragged: PauseDrag? {
        if case .pause(let drag) = mode { drag } else { nil }
    }

    var body: some View {
        ScrollView(.horizontal) {
            Color.clear
                .frame(width: contentWidth, height: Lane.height)
                .contentShape(Rectangle())
                .gesture(pointer)
                .simultaneousGesture(magnify)
        }
        .scrollPosition($position)
        .onScrollGeometryChange(for: [CGFloat].self) {
            [$0.contentOffset.x, $0.containerSize.width, $0.contentSize.width]
        } action: { _, new in
            offset = new[0]
            viewport = new[1]
            model.trackDidScroll(left: Double(new[0]) / zoom, width: Double(new[1]))
        }
        .background {
            let rate = Double(chapter.timeline.sampleRate)
            let renderer = TimelineRenderer(
                chapter: chapter, samplesPerPoint: samplesPerPoint, offset: offset, selection: model.selection,
                finder: model.finder, dragged: dragged.map { ($0.item, $0.ms) },
                range: model.range.map { (Int($0.start * rate), Int($0.end * rate)) })
            Canvas { context, size in renderer.draw(&context, size) }
        }
        .overlay(alignment: .topLeading) {
            Playhead(player: model.player, zoom: zoom, offset: offset)
        }
        .frame(height: Lane.height)
        .contextMenu {
            Button(L("Zoom to Selection")) { model.zoomToSelection() }
                .disabled(!model.canZoomToSelection)
            Button(L("Show Whole Chapter")) { model.zoomToFit() }
        }
        .focusable()
        .onChange(of: model.selection) { _, selection in reveal(selection) }
        .onChange(of: model.player.position) { _, seconds in follow(seconds) }
        .onChange(of: model.scrollRequest) { _, request in
            guard let request else { return }
            // One layout pass later: a zoom changes the width of the content in the same update.
            DispatchQueue.main.async {
                let width = CGFloat(Double(chapter.timeline.samples) / Double(chapter.timeline.sampleRate) * model.zoom)
                position.scrollTo(x: max(0, min(CGFloat(request.left * model.zoom), width - viewport)))
            }
        }
        .accessibilityElement()
        .accessibilityLabel(L("Timeline"))
        .accessibilityValue(
            L("%@ of %@", Clock.text(seconds: model.player.position), Clock.text(seconds: chapter.timeline.seconds)))
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: model.nudge(by: 5)
            case .decrement: model.nudge(by: -5)
            @unknown default: break
            }
        }
    }

    // MARK: Pointer

    private func seconds(_ x: CGFloat) -> Double { max(0, Double(x) / zoom) }

    private var pointer: some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                if mode == nil {
                    mode = pauseEdge(at: value.startLocation.x).map { .pause($0) } ?? .pending
                }
                switch mode {
                case .pause(var drag):
                    guard case .pause(let pause) = chapter.timeline.items[drag.item] else { return }
                    drag.ms = PauseLength.dragged(from: pause.ms, by: Double(value.translation.width), pointsPerSecond: zoom)
                    mode = .pause(drag)
                case .pending:
                    guard abs(value.translation.width) > 3 else { return }
                    let from = seconds(value.startLocation.x)
                    mode = .range(from: from)
                    model.selectRange(TimeRange(from, seconds(value.location.x)))
                case .range(let from):
                    model.selectRange(TimeRange(from, seconds(value.location.x)))
                case nil:
                    break
                }
            }
            .onEnded { value in
                let finished = mode
                mode = nil
                switch finished {
                case .pause(let drag):
                    if case .pause(let pause) = chapter.timeline.items[drag.item], pause.ms != drag.ms {
                        model.select(drag.item, seek: false)
                        model.setPause(afterSegment: drag.segment, ms: drag.ms)
                    }
                case .range:
                    if let range = model.range, !model.player.isPlaying { model.player.seek(to: range.start) }
                case .pending, nil:
                    if let layer = Lane.soundLayer(at: value.startLocation.y) {
                        clickSound(at: value.location.x, layer: layer)
                    } else {
                        click(at: value.location.x)
                    }
                }
            }
    }

    /// A click places the cursor and selects what is under it; shift extends a range from the
    /// cursor, a double-click selects the whole item as a range.
    private func click(at x: CGFloat) {
        let moment = min(seconds(x), chapter.timeline.seconds)
        let event = NSApp.currentEvent
        if event?.modifierFlags.contains(.shift) == true {
            model.selectRange(TimeRange(model.range?.start ?? model.player.position, moment))
            return
        }
        let index = chapter.timeline.item(at: Int(Double(x) * samplesPerPoint))
        if (event?.clickCount ?? 1) >= 2, let index, let span = model.span(of: index) {
            model.select(index, seek: false)
            model.selectRange(span)
            model.player.seek(to: span.start)
            return
        }
        model.selectRange(nil)
        model.select(index, seek: false)
        model.player.seek(to: moment)
    }

    /// A click in the sound lane selects the mark of that row under the pointer and places the
    /// cursor at its start; a double-click selects the time it is heard.
    private func clickSound(at x: CGFloat, layer: SoundLayer) {
        let sample = Int(Double(x) * samplesPerPoint)
        guard let index = chapter.timeline.sound(at: sample, layer: layer, reach: Int(6 * samplesPerPoint)),
            let span = model.span(of: index)
        else {
            click(at: x)
            return
        }
        model.select(index, seek: false)
        model.selectRange((NSApp.currentEvent?.clickCount ?? 1) >= 2 ? span : nil)
        model.player.seek(to: span.start)
    }

    private var magnify: some Gesture {
        MagnifyGesture()
            .onChanged { value in
                if pinch == nil {
                    pinch = Pinch(
                        zoom: zoom, anchor: seconds(value.startLocation.x), x: Double(value.startLocation.x - offset))
                }
                guard let pinch else { return }
                model.setZoom(pinch.zoom * value.magnification, keeping: pinch.anchor, at: pinch.x)
            }
            .onEnded { _ in pinch = nil }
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
        guard let span = model.span(of: selection) else { return }
        let (left, right) = (CGFloat(span.start * zoom), CGFloat(min(span.end, span.start + 10) * zoom))
        if left < offset || right > offset + viewport {
            position.scrollTo(x: max(0, min(left - 40, contentWidth - viewport)))
        }
    }

    /// Turns the page when playback leaves the visible part.
    private func follow(_ seconds: Double) {
        guard model.player.isPlaying, viewport > 0, mode == nil else { return }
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

/// Where the length label of a pause goes in the visible part of the track.
struct PauseLabelPlacement: Equatable {
    enum Position: Equatable { case inside, above }
    var x: CGFloat
    var position: Position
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
    /// Selected range in samples.
    let range: (start: Int, end: Int)?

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
            case .pause(let pause):
                gap(&context, pause, index: index, selected: index == selection, viewportWidth: size.width)
            case .sound: break
            }
        }
        soundLane(&context, size, from: firstSample, to: lastSample)
        selectedRange(&context, size)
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
            } else if segment.status == .review || segment.status == .bad {
                // Too narrow for the word: the mark of the overview, triangle or diamond.
                let x = rect.midX
                var mark = Path()
                if segment.status == .review {
                    mark.move(to: CGPoint(x: x, y: rect.minY - 1))
                    mark.addLine(to: CGPoint(x: x - 4, y: rect.minY - 8))
                    mark.addLine(to: CGPoint(x: x + 4, y: rect.minY - 8))
                } else {
                    mark.move(to: CGPoint(x: x, y: rect.minY - 9))
                    mark.addLine(to: CGPoint(x: x + 4, y: rect.minY - 5))
                    mark.addLine(to: CGPoint(x: x, y: rect.minY - 1))
                    mark.addLine(to: CGPoint(x: x - 4, y: rect.minY - 5))
                }
                mark.closeSubpath()
                context.fill(mark, with: .color(color))
            }
        }
    }

    /// Picks the centre of a pause label so that the whole number stays visible: inside the gap
    /// when it fits there and inside the viewport, above a marked pause when the gap is too
    /// narrow, and nowhere when the visible part cannot hold it.
    static func pauseLabelPlacement(
        gap: CGRect, viewportWidth: CGFloat, labelWidth: CGFloat, marked: Bool, margin: CGFloat = 3
    ) -> PauseLabelPlacement? {
        guard labelWidth > 0, viewportWidth > 0, gap.maxX > 0, gap.minX < viewportWidth else { return nil }
        let half = labelWidth / 2 + margin
        let visibleLeft = max(gap.minX, 0)
        let visibleRight = min(gap.maxX, viewportWidth)
        if labelWidth + margin * 2 <= gap.width {
            let x = min(max(gap.midX, visibleLeft + half), visibleRight - half)
            if x - half >= visibleLeft, x + half <= visibleRight {
                return PauseLabelPlacement(x: x, position: .inside)
            }
        }
        if marked {
            let x = min(max(gap.midX, half), viewportWidth - half)
            if x - half >= 0, x + half <= viewportWidth {
                return PauseLabelPlacement(x: x, position: .above)
            }
        }
        return nil
    }

    private func gap(
        _ context: inout GraphicsContext, _ pause: PauseItem, index: Int, selected: Bool, viewportWidth: CGFloat
    ) {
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
        if let placement = Self.pauseLabelPlacement(
            gap: rect, viewportWidth: viewportWidth, labelWidth: needed, marked: marked
        ) {
            let y = placement.position == .inside ? rect.midY : rect.minY - 7
            context.draw(label, at: CGPoint(x: placement.x, y: y), anchor: .center)
        }
    }

    /// Music and ambience as bars for as long as they are heard, sound effects as a marker with
    /// a bar for their length; each in its own row, labelled with its description.
    private func soundLane(_ context: inout GraphicsContext, _ size: CGSize, from first: Int, to last: Int) {
        var rows = Path()
        for layer in SoundLayer.allCases.dropFirst() {
            let y = Lane.soundRowTop(layer)
            rows.move(to: CGPoint(x: 0, y: y))
            rows.addLine(to: CGPoint(x: size.width, y: y))
        }
        rows.move(to: CGPoint(x: 0, y: Lane.soundTop))
        rows.addLine(to: CGPoint(x: size.width, y: Lane.soundTop))
        context.stroke(rows, with: .color(SymairaTokens.line.opacity(0.6)), lineWidth: 0.5)
        for (index, sound) in timeline.sounds {
            let heard = sound.heard(sampleRate: timeline.sampleRate)
            guard sound.start <= last, sound.start + heard >= first || sound.stop else { continue }
            let selected = index == selection
            let top = Lane.soundRowTop(sound.layer) + 1.5
            let height = Lane.soundRow - 3
            let left = x(sound.start)
            if sound.stop {
                // The end of a bed: a short closing line.
                var line = Path()
                line.move(to: CGPoint(x: left, y: top))
                line.addLine(to: CGPoint(x: left, y: top + height))
                context.stroke(line, with: .color(selected ? SymairaTokens.selected : SymairaTokens.ink3), lineWidth: selected ? 2.5 : 1.5)
                continue
            }
            let rect = CGRect(x: left, y: top, width: max(2, CGFloat(Double(heard) / samplesPerPoint)), height: height)
            let shape = Path(roundedRect: rect, cornerRadius: 3)
            context.fill(shape, with: .color(selected ? SymairaTokens.selection : SymairaTokens.raised))
            if sound.status == .missing {
                context.stroke(shape, with: .color(SymairaTokens.ink3), style: StrokeStyle(lineWidth: 1, dash: [3, 2]))
            } else {
                context.stroke(shape, with: .color(selected ? SymairaTokens.selected : SymairaTokens.line), lineWidth: selected ? 1.5 : 1)
            }
            if !sound.layer.isBed {
                // Where the effect starts, also when it is too short to show its length.
                var mark = Path()
                mark.move(to: CGPoint(x: left, y: top - 1))
                mark.addLine(to: CGPoint(x: left + 4, y: top + height / 2))
                mark.addLine(to: CGPoint(x: left, y: top + height + 1))
                mark.addLine(to: CGPoint(x: left - 4, y: top + height / 2))
                mark.closeSubpath()
                context.fill(mark, with: .color(selected ? SymairaTokens.selected : SymairaTokens.ink2))
            }
            let text = sound.status == .missing ? L("%@ (not made yet)", sound.description) : sound.description
            let label = context.resolve(
                Text(text).font(Self.font(sound.status == .missing ? 450 : 500, size: 10))
                    .foregroundStyle(selected ? SymairaTokens.ink : SymairaTokens.ink2))
            let inset: CGFloat = sound.layer.isBed ? 5 : 7
            let visibleLeft = max(rect.minX + inset, 4)
            let room = rect.maxX - visibleLeft - 4
            if room > 24 {
                var clipped = context
                clipped.clip(to: Path(CGRect(x: visibleLeft, y: rect.minY, width: room, height: rect.height)))
                clipped.draw(label, at: CGPoint(x: visibleLeft, y: rect.midY), anchor: .leading)
            }
        }
    }

    /// The selected range, over the wave and the words, with a line at each end.
    private func selectedRange(_ context: inout GraphicsContext, _ size: CGSize) {
        guard let range else { return }
        let (left, right) = (x(range.start), x(range.end))
        guard right >= 0, left <= size.width else { return }
        let area = CGRect(x: left, y: Lane.waveTop, width: max(1, right - left), height: Lane.height - Lane.waveTop)
        context.fill(Path(area), with: .color(SymairaTokens.selected.opacity(0.14)))
        var edges = Path()
        for at in [left, right] {
            edges.move(to: CGPoint(x: at, y: Lane.waveTop))
            edges.addLine(to: CGPoint(x: at, y: Lane.height))
        }
        context.stroke(edges, with: .color(SymairaTokens.selected), lineWidth: 1)
    }

    private func wave(_ context: inout GraphicsContext, _ size: CGSize) {
        let columns = chapter.peaks.columns(
            from: Double(offset) * samplesPerPoint, samplesPerColumn: samplesPerPoint, count: Int(size.width.rounded(.up)))
        let middle = Lane.middle
        let reach = Lane.reach
        var axis = Path()
        axis.move(to: CGPoint(x: 0, y: middle))
        axis.addLine(to: CGPoint(x: size.width, y: middle))
        context.stroke(axis, with: .color(SymairaTokens.line), lineWidth: 1)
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
