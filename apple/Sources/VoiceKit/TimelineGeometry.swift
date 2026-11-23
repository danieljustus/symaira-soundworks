import Foundation

/// What to look for when stepping through a timeline.
public enum Finder: String, Sendable, CaseIterable {
    case everything
    case pauses
    case emphasis
    case review

    public func matches(_ item: TimelineItem) -> Bool {
        switch (self, item) {
        case (.everything, _): true
        case (.pauses, .pause(let pause)): pause.isExplicit
        case (.pauses, .segment): false
        case (.emphasis, .segment(let segment)): segment.tokens.contains { $0.emphasis != .none }
        case (.review, .segment(let segment)): segment.status != .ok
        case (.review, .sound(let sound)): sound.status == .missing
        case (.emphasis, .pause), (.review, .pause), (.pauses, .sound), (.emphasis, .sound): false
        }
    }
}

/// Where a word sits in the mix, in samples.
public struct WordFrame: Sendable, Equatable {
    public var token: Int
    public var start: Int
    public var end: Int
}

extension Timeline {
    /// Index of the sentence or pause that covers a sample, or the last one before it. Sound
    /// marks lie in the lane under the track and are found with `sound(at:reach:)`.
    public func item(at sample: Int) -> Int? {
        guard !items.isEmpty else { return nil }
        var (low, high) = (0, items.count - 1)
        while low < high {
            let middle = (low + high + 1) / 2
            if items[middle].start <= sample { low = middle } else { high = middle - 1 }
        }
        // A mark shares its start with what follows it, so only a mark at the very end is found.
        while low > 0, case .sound = items[low] { low -= 1 }
        if case .sound = items[low] { return nil }
        return low
    }

    /// The sound marks of the chapter with their index in `items`.
    public var sounds: [(index: Int, sound: SoundItem)] {
        items.enumerated().compactMap { index, item in
            if case .sound(let sound) = item { (index, sound) } else { nil }
        }
    }

    /// The mark of a layer at a sample of the sound lane: the one heard there, else one that
    /// starts within `reach` samples (a stop, or an effect too short to hit).
    public func sound(at sample: Int, layer: SoundLayer, reach: Int) -> Int? {
        let marks = sounds.filter { $0.sound.layer == layer }
        if let heard = marks.last(where: {
            !$0.sound.stop && $0.sound.start <= sample && sample < $0.sound.start + $0.sound.heard(sampleRate: sampleRate)
        }) {
            return heard.index
        }
        return marks.filter { abs($0.sound.start - sample) <= reach }
            .min { abs($0.sound.start - sample) < abs($1.sound.start - sample) }?.index
    }

    /// The next item after `current` (or before it) that the finder matches. Stops at the ends.
    public func step(from current: Int?, forward: Bool, finder: Finder) -> Int? {
        let candidates = forward
            ? Array(((current ?? -1) + 1)..<items.count)
            : Array((0..<(current ?? items.count)).reversed())
        return candidates.first { finder.matches(items[$0]) }
    }

    /// The segment a pause follows. `symsound edit pause` sets the pause after a segment, so only
    /// such a pause can be changed; the silence at the start of a chapter cannot.
    public func segmentBeforePause(at index: Int) -> SegmentItem? {
        guard index > 0, items.indices.contains(index), case .pause(let pause) = items[index],
            pause.kind != "end", case .segment(let segment) = items[index - 1]
        else { return nil }
        return segment
    }

    /// The pause whose end lies within `reach` samples of a position, when it can be changed:
    /// the handle one drags in the track to make a pause longer or shorter.
    public func pauseHandle(near sample: Double, reach: Double) -> (item: Int, segment: Int, ms: Int)? {
        for (index, item) in items.enumerated() {
            guard case .pause(let pause) = item else { continue }
            let end = Double(pause.start + pause.samples)
            if end > sample + reach { break }
            if abs(end - sample) <= reach, let segment = segmentBeforePause(at: index) {
                return (index, segment.index, pause.ms)
            }
        }
        return nil
    }

    /// Index of the item of a segment number.
    public func index(ofSegment number: Int) -> Int? {
        items.firstIndex {
            if case .segment(let segment) = $0 { segment.index == number } else { false }
        }
    }
}

extension SegmentItem {
    /// Where each word is spoken in the chapter mix, as `symsound` placed it: shared out by
    /// length between the pauses it measured in the clip.
    public func wordFrames() -> [WordFrame] {
        (words ?? []).map { WordFrame(token: $0.token, start: start + $0.start, end: start + $0.end) }
    }
}

/// Lengths as people write them in a script: `600ms`, `1.5s`.
public enum PauseLength {
    public static func text(ms: Int) -> String {
        if ms < 1000 { return "\(ms) ms" }
        let seconds = Double(ms) / 1000
        return seconds == seconds.rounded() ? "\(Int(seconds)) s" : String(format: "%.1f s", seconds)
    }

    /// The value `symsound edit pause --length` takes.
    public static func argument(ms: Int) -> String { "\(max(0, ms))ms" }

    /// Length of a pause after its end was dragged by `points` on a track that shows
    /// `pointsPerSecond`.
    public static func dragged(from ms: Int, by points: Double, pointsPerSecond: Double) -> Int {
        snapped(ms: Double(ms) + points / pointsPerSecond * 1000)
    }

    /// Rounds to steps that are easy to hear apart: 50 ms below a second, 100 ms above.
    public static func snapped(ms: Double) -> Int {
        let step = ms < 1000 ? 50.0 : 100.0
        return Int(max(0, min(10_000, (ms / step).rounded() * step)))
    }
}

public enum Clock {
    /// `1:05.3` for positions, `1:05` for lengths.
    public static func text(seconds: Double, tenths: Bool = false) -> String {
        let total = max(0, seconds)
        let minutes = Int(total) / 60
        if tenths {
            return String(format: "%d:%04.1f", minutes, total - Double(minutes * 60))
        }
        let whole = Int(total.rounded())
        return whole >= 3600
            ? String(format: "%d:%02d:%02d", whole / 3600, whole % 3600 / 60, whole % 60)
            : String(format: "%d:%02d", whole / 60, whole % 60)
    }
}
