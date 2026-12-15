import SwiftUI
import SymairaTheme
import VoiceKit

/// Texts of a script row: the length as a duration, not a position, and what VoiceOver reads
/// after the sentence itself.
enum ScriptRowText {
    static func statusText(_ status: Status) -> String {
        switch status {
        case .ok: L("Rendered")
        case .review: L("Review")
        case .bad: L("Differs")
        case .missing: L("Not rendered")
        }
    }

    static func length(seconds: Double) -> String {
        String(format: L("%.1f s"), locale: .current, max(0, seconds))
    }

    static func accessibilityValue(status: Status, seconds: Double) -> String {
        "\(statusText(status)), \(length(seconds: seconds))"
    }
}

/// The script of a chapter as rows: every sentence with its speaker and direction, and every
/// pause between them with its length. The finder narrows the rows to what is being looked for.
struct ScriptList: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let chapter: LoadedChapter

    var body: some View {
        let items = chapter.timeline.items
        let visible = items.indices.filter { model.finder.matches(items[$0]) }
        ScrollViewReader { proxy in
            ScrollView {
                if visible.isEmpty {
                    Text(emptyText)
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(SymairaSpacing.small)
                }
                LazyVStack(alignment: .leading, spacing: 2) {
                    ForEach(visible, id: \.self) { index in
                        row(index, items[index])
                            .id(index)
                    }
                }
            }
            .onChange(of: model.selection) { _, selection in
                guard let selection else { return }
                withAnimation(reduceMotion ? nil : .easeOut(duration: 0.15)) {
                    proxy.scrollTo(selection, anchor: .center)
                }
            }
        }
        .symairaCard(padding: SymairaSpacing.small)
    }

    private var emptyText: String {
        switch model.finder {
        case .everything: L("This chapter has no text.")
        case .pauses: L("No pause is set in this chapter. Select a pause in the track to set one.")
        case .emphasis: L("No word is stressed in this chapter. Select a sentence to stress a word.")
        case .review: L("Nothing to review in this chapter.")
        }
    }

    @ViewBuilder
    private func row(_ index: Int, _ item: TimelineItem) -> some View {
        let selected = model.selection == index
        switch item {
        case .segment(let segment):
            SegmentRow(segment: segment, selected: selected, seconds: seconds(segment.samples)) {
                model.select(index)
            }
            .contextMenu {
                Button(L("Play Sentence")) { model.play(item: index) }
                Button(L("Play Sentence in a Loop")) {
                    model.select(index)
                    model.selectRange(model.span(of: index))
                    model.playLooped()
                }
                Button(L("Record Again")) { model.retake(segment: segment.index) }
            }
        case .pause(let pause):
            let editable = chapter.timeline.segmentBeforePause(at: index)
            PauseRow(pause: pause, selected: selected, editable: editable != nil) {
                model.select(index)
            }
            .contextMenu {
                Button(L("Play Around Pause")) { model.play(item: index) }
                if let editable {
                    Divider()
                    ForEach([200, 500, 1000, 2000], id: \.self) { ms in
                        Button(PauseLength.text(ms: ms)) { model.setPause(afterSegment: editable.index, ms: ms) }
                    }
                    if pause.isExplicit {
                        Button(L("Use Usual Length")) { model.setPause(afterSegment: editable.index, ms: nil) }
                    }
                }
            }
        case .sound(let sound):
            SoundRow(sound: sound, selected: selected) { model.select(index) }
                .contextMenu {
                    if !sound.stop {
                        Button(L("Play Sound")) { model.play(item: index) }
                            .disabled(sound.status == .missing)
                        Button(L("Try Versions…")) { model.soundLab = SoundLabRequest(mark: sound) }
                        Divider()
                    }
                    Button(L("Remove Mark"), role: .destructive) { model.changeSound(sound.index, SoundChange(remove: true)) }
                }
        }
    }

    private func seconds(_ samples: Int) -> Double {
        Double(samples) / Double(chapter.timeline.sampleRate)
    }
}

/// Background of a row: selected, under the pointer, or plain.
private struct RowChrome: ViewModifier {
    let selected: Bool
    @State private var hovered = false

    func body(content: Content) -> some View {
        content
            .padding(.horizontal, SymairaSpacing.small)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                selected ? SymairaTokens.selection : hovered ? SymairaTokens.raised : .clear,
                in: RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm)
            )
            .overlay {
                if selected {
                    RoundedRectangle(cornerRadius: SymairaTokens.Radius.sm)
                        .strokeBorder(SymairaTokens.selected, lineWidth: 1)
                }
            }
            .contentShape(Rectangle())
            .onHover { hovered = $0 }
    }
}

private struct SegmentRow: View {
    let segment: SegmentItem
    let selected: Bool
    let seconds: Double
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .firstTextBaseline, spacing: SymairaSpacing.small) {
                Text("\(segment.index)")
                    .font(SymairaTypography.caption.monospacedDigit())
                    .foregroundStyle(SymairaTokens.ink3)
                    .frame(width: 30, alignment: .trailing)
                VStack(alignment: .leading, spacing: 3) {
                    StressedText(tokens: segment.tokens, heading: segment.isHeading)
                    HStack(spacing: SymairaSpacing.small) {
                        Text(segment.voice)
                            .symairaText(.caption)
                            .foregroundStyle(SymairaTokens.ink3)
                        if let style = segment.style {
                            Text("{\(style)}")
                                .symairaText(.caption)
                                .foregroundStyle(SymairaTokens.ink2)
                        }
                        switch segment.status {
                        case .ok: EmptyView()
                        case .review: SymairaBadge(L("Review"), tone: .warning, icon: .warning)
                        case .bad: SymairaBadge(L("Differs"), tone: .critical, icon: .error)
                        case .missing: SymairaBadge(L("Not rendered"), tone: .neutral, icon: .pending)
                        }
                    }
                }
                Spacer(minLength: SymairaSpacing.small)
                Text(segment.status == .missing ? "" : ScriptRowText.length(seconds: seconds))
                    .font(SymairaTypography.caption.monospacedDigit())
                    .foregroundStyle(SymairaTokens.ink3)
            }
            .padding(.vertical, 6)
            .modifier(RowChrome(selected: selected))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("Sentence %d, %@: %@", segment.index, segment.voice, segment.text))
        .accessibilityValue(ScriptRowText.accessibilityValue(status: segment.status, seconds: seconds))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

/// A sentence with its stressed words set apart by weight and underline.
struct StressedText: View {
    let tokens: [Token]
    var heading = false

    var body: some View {
        tokens.enumerated().reduce(Text("")) { text, entry in
            let (index, token) = entry
            var word = Text(token.text)
            switch token.emphasis {
            case .none: break
            case .moderate: word = word.underline()
            case .strong: word = word.underline().bold()
            }
            return text + (index == 0 ? Text("") : Text(" ")) + word
        }
        .font(heading ? SymairaTypography.subheading : SymairaTypography.body)
        .foregroundStyle(SymairaTokens.ink)
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
    }
}

private struct PauseRow: View {
    let pause: PauseItem
    let selected: Bool
    let editable: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: SymairaSpacing.small) {
                SymairaIconView(.pause, size: 12)
                    .frame(width: 30, alignment: .trailing)
                    .opacity(pause.isExplicit ? 1 : 0.55)
                Text(PauseLength.text(ms: pause.ms))
                    .font((pause.isExplicit ? SymairaTypography.label : SymairaTypography.caption).monospacedDigit())
                    .foregroundStyle(pause.isExplicit ? SymairaTokens.ink : SymairaTokens.ink3)
                Text(kind)
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink3)
            }
            .padding(.vertical, 2)
            .modifier(RowChrome(selected: selected))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("Pause, %@, %@", PauseLength.text(ms: pause.ms), kind))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private var kind: String {
        switch pause.kind {
        case "explicit": L("set in the script")
        case "sentence": L("after a sentence")
        case "paragraph": L("after a paragraph")
        case "heading": L("after a heading")
        case "scene": L("scene break")
        case "clause": L("within a sentence")
        case "start": L("start of the chapter")
        case "end": L("end of the chapter")
        default: pause.kind
        }
    }
}

/// A sound mark between the sentences: what it is, its description and its state.
private struct SoundRow: View {
    let sound: SoundItem
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(alignment: .firstTextBaseline, spacing: SymairaSpacing.small) {
                SymairaIconView(.audio, size: 12)
                    .frame(width: 30, alignment: .trailing)
                Text(SoundText.layer(sound.layer))
                    .symairaText(.bodyEmphasized)
                    .foregroundStyle(SymairaTokens.ink)
                Text(sound.stop ? L("ends here") : sound.description)
                    .symairaText(.caption)
                    .foregroundStyle(SymairaTokens.ink2)
                    .lineLimit(1)
                    .truncationMode(.tail)
                if sound.under, !sound.stop {
                    Text(L("under the next sentence"))
                        .symairaText(.caption)
                        .foregroundStyle(SymairaTokens.ink3)
                }
                if sound.status == .missing, !sound.stop {
                    SymairaBadge(L("Not made yet"), tone: .neutral, icon: .pending)
                }
                Spacer(minLength: SymairaSpacing.small)
            }
            .padding(.vertical, 3)
            .modifier(RowChrome(selected: selected))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(
            sound.stop
                ? L("%@ ends here.", SoundText.layer(sound.layer))
                : L("%@: %@", SoundText.layer(sound.layer), sound.description))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
