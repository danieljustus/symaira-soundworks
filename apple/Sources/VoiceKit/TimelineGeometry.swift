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
        case (.emphasis, .pause), (.review, .pause): false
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
    /// Index of the item that covers a sample, or the last one before it.
    public func item(at sample: Int) -> Int? {
        guard !items.isEmpty else { return nil }
        var (low, high) = (0, items.count - 1)
        while low < high {
            let middle = (low + high + 1) / 2
            if items[middle].start <= sample { low = middle } else { high = middle - 1 }
        }
        return low
    }

    /// The next item after `current` (or before it) that the finder matches. Stops at the ends.
    public func step(from current: Int?, forward: Bool, finder: Finder) -> Int? {
        let candidates = forward
            ? Array(((current ?? -1) + 1)..<items.count)
            : Array((0..<(current ?? items.count)).reversed())
        return candidates.first { finder.matches(items[$0]) }
    }

    /// The segment a pause follows. `symvoice edit pause` sets the pause after a segment, so only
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
    /// Where each word probably sits: the speech between the silent edges of the clip is shared
    /// out by the length of the words, with a breath after punctuation.
    ///
    /// ponytail: an estimate, not a measurement. `symvoice align` measures word times with a
    /// forced aligner; storing those at render time would make this exact.
    public func wordFrames() -> [WordFrame] {
        let speechStart = start + min(lead, samples)
        let speechEnd = max(speechStart, start + samples - trail)
        let weights = tokens.map { token -> Double in
            let letters = Double(token.text.unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) }.count)
            let breath: Double =
                switch token.text.last {
                case ".", "!", "?", ":", ";", "…": 3
                case ",", "–": 1.5
                default: 0
                }
            return max(1, letters) + 1 + breath
        }
        let total = weights.reduce(0, +)
        guard total > 0 else { return [] }
        var frames = [WordFrame]()
        var passed = 0.0
        for (i, weight) in weights.enumerated() {
            let from = speechStart + Int(Double(speechEnd - speechStart) * passed / total)
            passed += weight
            let to = speechStart + Int(Double(speechEnd - speechStart) * passed / total)
            frames.append(WordFrame(token: i, start: from, end: to))
        }
        return frames
    }
}

/// Lengths as people write them in a script: `600ms`, `1.5s`.
public enum PauseLength {
    public static func text(ms: Int) -> String {
        if ms < 1000 { return "\(ms) ms" }
        let seconds = Double(ms) / 1000
        return seconds == seconds.rounded() ? "\(Int(seconds)) s" : String(format: "%.1f s", seconds)
    }

    /// The value `symvoice edit pause --length` takes.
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
