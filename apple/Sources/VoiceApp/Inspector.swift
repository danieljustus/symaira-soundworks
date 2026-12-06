import SwiftUI
import SymairaTheme
import VoiceKit

/// What can be changed about the selected sentence or pause. Every control sends one edit to
/// the script; the track shows the result when the tool has laid the chapter out again.
struct Inspector: View {
    @Environment(AppModel.self) private var model
    let chapter: LoadedChapter
    let voices: [VoiceInfo]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SymairaSpacing.medium) {
                if let range = model.range {
                    RangeInspector(range: range, chapter: chapter)
                    SymairaFormDivider()
                }
                switch model.selectedItem {
                case .segment(let segment):
                    // Built anew when the sentence changes, so its fields never show an old text.
                    SegmentInspector(segment: segment, voices: voices)
                        .id("\(segment.index) \(segment.text) \(segment.style ?? "")")
                case .pause(let pause):
                    PauseInspector(
                        pause: pause,
                        segment: model.selection.flatMap { chapter.timeline.segmentBeforePause(at: $0) }
                    )
                    .id("\(model.selection ?? -1) \(pause.ms)")
                case .sound(let sound):
                    SoundInspector(sound: sound)
                        .id("\(sound.index) \(sound.description) \(sound.seconds) \(sound.gainDb) \(sound.take)")
                case nil:
                    Text(L("Nothing Selected"))
                        .symairaText(.heading)
                        .foregroundStyle(SymairaTokens.ink)
                    Text(L("Select a sentence, a pause or a sound in the track or in the script to change it. Drag the right edge of a pause in the track to make it longer or shorter."))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .symairaCard(padding: SymairaSpacing.medium)
        .disabled(model.isApplying || model.isRendering)
    }
}

/// The selected stretch of time: where it lies, what it spans, and what one does with it.
private struct RangeInspector: View {
    @Environment(AppModel.self) private var model
    let range: TimeRange
    let chapter: LoadedChapter

    var body: some View {
        let rate = Double(chapter.timeline.sampleRate)
        let sentences = chapter.timeline.items.filter {
            guard case .segment(let segment) = $0 else { return false }
            let (start, end) = (Double(segment.start) / rate, Double(segment.start + segment.samples) / rate)
            return end > range.start && start < range.end
        }.count
        SectionLabel(L("Selected Range"))
        Text("\(Clock.text(seconds: range.start, tenths: true)) – \(Clock.text(seconds: range.end, tenths: true))")
            .font(SymairaTypography.bodyMedium.monospacedDigit())
            .foregroundStyle(SymairaTokens.ink)
        Text(
            sentences == 1
                ? L("%@ long, touches 1 sentence.", Clock.text(seconds: range.length, tenths: true))
                : L("%@ long, touches %d sentences.", Clock.text(seconds: range.length, tenths: true), sentences)
        )
        .symairaText(.caption)
        .foregroundStyle(SymairaTokens.ink2)
        HStack {
            Button(L("Play in a Loop")) { model.playLooped() }
                .symairaButtonStyle(.secondary)
            Button(L("Clear")) { model.selectRange(nil) }
                .symairaButtonStyle(.secondary)
                .help(L("Clear Selection (Esc)"))
        }
    }
}

struct SectionLabel: View {
    let text: String

    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text.uppercased())
            .symairaText(.sectionLabel)
            .foregroundStyle(SymairaTokens.ink3)
    }
}

private struct SegmentInspector: View {
    @Environment(AppModel.self) private var model
    let segment: SegmentItem
    let voices: [VoiceInfo]
    @State private var text: String
    @State private var style: String

    init(segment: SegmentItem, voices: [VoiceInfo]) {
        self.segment = segment
        self.voices = voices
        _text = State(initialValue: segment.text)
        _style = State(initialValue: segment.style ?? "")
    }

    var body: some View {
        HStack {
            Text(L("Sentence %d", segment.index))
                .symairaText(.heading)
                .foregroundStyle(SymairaTokens.ink)
            Spacer()
            IconButton(L("Play Sentence"), icon: .play) { playSentence() }
                .help(L("Play Sentence"))
                .disabled(segment.status == .missing)
        }

        SectionLabel(L("Emphasis"))
        FlowLayout(spacing: 4) {
            ForEach(Array(segment.tokens.enumerated()), id: \.offset) { index, token in
                WordChip(token: token) { level in
                    model.setEmphasis(segment: segment.index, word: index + 1, level: level)
                }
            }
        }
        Text(L("Click a word to stress it. How clearly a stress is heard depends on the voice model."))
            .symairaText(.caption)
            .foregroundStyle(SymairaTokens.ink3)

        SymairaFormDivider()
        SectionLabel(L("Direction"))
        TextField(L("e.g. leise, besorgt"), text: $style)
            .textFieldStyle(.symaira)
            .onSubmit { model.setStyle(segment: segment.index, style: style) }
            .accessibilityLabel(L("Direction"))
        Text(L("Applies from this sentence to the end of the paragraph. Press Return to apply."))
            .symairaText(.caption)
            .foregroundStyle(SymairaTokens.ink3)

        if !segment.isHeading {
            SymairaFormDivider()
            SectionLabel(L("Speaker"))
            Picker(
                L("Speaker"),
                selection: Binding(
                    get: { voices.contains { $0.key == segment.voice } ? segment.voice : "" },
                    set: { model.setSpeaker(segment: segment.index, speaker: $0.isEmpty ? nil : $0) })
            ) {
                Text(L("Narrator")).tag("")
                ForEach(voices.map(\.key), id: \.self) { Text($0).tag($0) }
            }
            .pickerStyle(.menu)
            .labelsHidden()
            Text(L("Speaks the whole paragraph."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
        }

        SymairaFormDivider()
        SectionLabel(L("Text"))
        TextField(L("Text"), text: $text, axis: .vertical)
            .textFieldStyle(.symaira)
            .lineLimit(2...8)
            .accessibilityLabel(L("Text"))
        HStack {
            Button(L("Change Text")) { model.setText(segment: segment.index, text: text) }
                .symairaButtonStyle(.secondary)
                .disabled(text == segment.text || text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Button(L("Record Again")) { model.retake(segment: segment.index) }
                .symairaButtonStyle(.secondary)
                .disabled(segment.status == .missing)
                .help(L("Makes another take of this sentence with the next render."))
        }

        if let check = segment.check, check.differs {
            SymairaFormDivider()
            SectionLabel(L("Heard"))
            Text(check.heard)
                .symairaText(.body)
                .foregroundStyle(SymairaTokens.ink2)
                .textSelection(.enabled)
            if !check.missing.isEmpty {
                Text(L("Not heard: %@", check.missing.joined(separator: " ")))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink2)
            }
            if !check.extra.isEmpty {
                Text(L("Heard instead: %@", check.extra.joined(separator: " ")))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink2)
            }
        }

        if let off = segment.paceOff {
            SymairaFormDivider()
            SectionLabel(L("Pace"))
            let percent = Int((abs(off) * 100).rounded())
            Text(off > 0
                ? L("%d %% slower than this voice usually reads.", percent)
                : L("%d %% faster than this voice usually reads.", percent))
                .symairaText(.body)
                .foregroundStyle(SymairaTokens.ink2)
        }
    }

    private func playSentence() {
        if let index = model.selection { model.play(item: index) }
    }
}

/// One word of a sentence. A click stresses it or takes the stress away; the menu offers the
/// light level as well.
private struct WordChip: View {
    let token: Token
    let set: (Emphasis) -> Void

    var body: some View {
        let label = Text(token.text)
        Button {
            set(token.emphasis == .none ? .strong : .none)
        } label: {
            (token.emphasis == .strong ? label.bold().underline() : token.emphasis == .moderate ? label.underline() : label)
                .font(SymairaTypography.body)
                .foregroundStyle(token.word == nil ? SymairaTokens.ink3 : SymairaTokens.ink)
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                .background(
                    token.emphasis == .none ? SymairaTokens.raised : SymairaTokens.selection,
                    in: RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm)
                )
                .overlay {
                    RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm)
                        .strokeBorder(token.emphasis == .none ? SymairaTokens.line : SymairaTokens.selected, lineWidth: 1)
                }
        }
        .buttonStyle(.plain)
        .disabled(token.word == nil)
        .contextMenu {
            Button(L("No Stress")) { set(.none) }
            Button(L("Light Stress")) { set(.moderate) }
            Button(L("Strong Stress")) { set(.strong) }
        }
        .accessibilityLabel(token.text)
        .accessibilityValue(
            token.emphasis == .strong ? L("Strong Stress") : token.emphasis == .moderate ? L("Light Stress") : L("No Stress"))
    }
}

enum PauseValidation {
    static let maxMilliseconds = 60_000

    static func parse(_ text: String) -> Int? {
        guard let ms = Int(text.trimmingCharacters(in: .whitespacesAndNewlines)),
            (0...maxMilliseconds).contains(ms)
        else { return nil }
        return ms
    }
}

private struct PauseInspector: View {
    @Environment(AppModel.self) private var model
    let pause: PauseItem
    /// The sentence the pause follows; absent when the pause cannot be changed here.
    let segment: SegmentItem?
    @State private var custom: String

    init(pause: PauseItem, segment: SegmentItem?) {
        self.pause = pause
        self.segment = segment
        _custom = State(initialValue: String(pause.ms))
    }

    var body: some View {
        HStack {
            Text(L("Pause"))
                .symairaText(.heading)
                .foregroundStyle(SymairaTokens.ink)
            Spacer()
            Text(PauseLength.text(ms: pause.ms))
                .font(SymairaTypography.readout)
                .foregroundStyle(SymairaTokens.ink)
        }
        if let segment {
            Text(pause.isExplicit ? L("Set in the script after sentence %d.", segment.index) : L("Usual length after sentence %d.", segment.index))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)

            SectionLabel(L("Length"))
            SymairaSegmentedControl(
                L("Length"),
                selection: Binding(get: { pause.ms }, set: { model.setPause(afterSegment: segment.index, ms: $0) }),
                options: [200, 500, 1000, 2000].map { ($0, PauseLength.text(ms: $0)) })
            HStack(spacing: SymairaSpacing.small) {
                TextField("600", text: $custom)
                    .textFieldStyle(.symaira)
                    .frame(width: 90)
                    .onSubmit(applyCustom)
                    .accessibilityLabel(L("Length in milliseconds"))
                Text(L("ms"))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
            if PauseValidation.parse(custom) == nil {
                Text(L("Enter a whole number between 0 and 60000 ms."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.critical)
            } else {
                Text(L("Press Return to apply. In the track, drag the right edge of the pause."))
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
            if pause.isExplicit {
                Button(L("Use Usual Length")) { model.setPause(afterSegment: segment.index, ms: nil) }
                    .symairaButtonStyle(.secondary)
            }
        } else {
            Text(L("The silence at the start and end of a chapter is set for the whole script, in its head under pause."))
                .symairaText(.caption)
                .foregroundStyle(SymairaTokens.ink3)
        }
    }

    private func applyCustom() {
        guard let segment, let ms = PauseValidation.parse(custom) else { return }
        model.setPause(afterSegment: segment.index, ms: ms)
    }
}

/// Lays children out in rows, like words on a line.
struct FlowLayout: Layout {
    var spacing: CGFloat = 4

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let rows = arrange(subviews, width: proposal.width ?? .infinity)
        return CGSize(width: proposal.width ?? rows.width, height: rows.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (subview, point) in zip(subviews, arrange(subviews, width: bounds.width).points) {
            subview.place(at: CGPoint(x: bounds.minX + point.x, y: bounds.minY + point.y), proposal: .unspecified)
        }
    }

    private func arrange(_ subviews: Subviews, width: CGFloat) -> (points: [CGPoint], width: CGFloat, height: CGFloat) {
        var points = [CGPoint]()
        var (x, y, rowHeight, widest) = (CGFloat(0), CGFloat(0), CGFloat(0), CGFloat(0))
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            points.append(CGPoint(x: x, y: y))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
            widest = max(widest, x - spacing)
        }
        return (points, widest, y + rowHeight)
    }
}
