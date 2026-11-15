import Foundation

/// A stretch of a chapter selected in the track, in seconds. `start` is never after `end`.
public struct TimeRange: Equatable, Sendable {
    public private(set) var start: Double
    public private(set) var end: Double

    /// The range between two points, in either order.
    public init(_ a: Double, _ b: Double) {
        start = min(a, b)
        end = max(a, b)
    }

    public var length: Double { end - start }

    public func contains(_ seconds: Double) -> Bool { seconds >= start && seconds <= end }

    /// The part that lies inside a chapter of `duration` seconds.
    public func clamped(to duration: Double) -> TimeRange {
        TimeRange(max(0, min(start, duration)), max(0, min(end, duration)))
    }
}

/// Horizontal zoom of a track, in points per second.
public enum Zoom {
    /// From a whole audiobook chapter on one screen to single syllables.
    public static let limits: ClosedRange<Double> = 0.5...960

    public static func clamped(_ zoom: Double) -> Double {
        min(limits.upperBound, max(limits.lowerBound, zoom))
    }

    /// The zoom that shows `seconds` in `width` points.
    public static func fit(seconds: Double, width: Double) -> Double {
        clamped(max(1, width) / max(0.05, seconds))
    }

    /// The left edge, in seconds, that keeps the moment `anchor` at `x` points from the left
    /// edge of the track after zooming to `zoom`. Zooming with the pointer keeps what is under it
    /// in place.
    public static func leftEdge(keeping anchor: Double, at x: Double, zoom: Double) -> Double {
        max(0, anchor - x / zoom)
    }
}

/// Signal level as a meter shows it.
public enum Level {
    /// The quietest level a meter shows, in dBFS.
    public static let floor = -60.0

    /// Where a level in dBFS sits on a meter from `floor` to 0 dB, as 0...1.
    public static func fraction(db: Double) -> Double {
        guard db.isFinite else { return 0 }
        return min(1, max(0, (db - floor) / -floor))
    }

    /// `−12 dB`, or `−∞ dB` below the floor of the meter.
    public static func text(db: Double) -> String {
        guard db.isFinite, db > floor else { return "−∞ dB" }
        let rounded = Int(db.rounded())
        return rounded < 0 ? "−\(-rounded) dB" : "\(rounded) dB"
    }

    /// A peak this close to full scale is likely clipped.
    public static func clips(db: Double) -> Bool { db.isFinite && db > -0.3 }
}

/// What `symvoice export` is asked to write.
public struct ExportOptions: Equatable, Sendable {
    public enum Format: String, CaseIterable, Sendable {
        case m4a, m4b, mp3, wav

        /// WAV is uncompressed; the others take a bit rate.
        public var takesBitrate: Bool { self != .wav }
    }

    public var format: Format = .m4b
    /// kbit/s for compressed formats.
    public var bitrate = 96
    /// Loudness target in LUFS; `nil` leaves the level as rendered.
    public var lufs: Double?
    /// One file per chapter instead of one file with chapter marks.
    public var split = false
    /// Zero based chapter; `nil` exports all.
    public var chapter: Int?
    /// What Audible (ACX) asks for. Fixes format, bit rate, loudness and one file per chapter.
    public var acx = false {
        didSet {
            guard acx else { return }
            (format, bitrate, lufs, split) = (.mp3, 192, -20, true)
        }
    }

    public init() {}

    /// Arguments after `symvoice --json`.
    public func arguments(script: URL, output: URL) -> [String] {
        var arguments = ["export", script.path, "--output", output.path, "--format", format.rawValue]
        if format.takesBitrate { arguments += ["--bitrate", String(bitrate)] }
        if let lufs { arguments += ["--lufs", String(format: "%g", lufs)] }
        if split { arguments.append("--split") }
        if acx { arguments.append("--acx") }
        if let chapter { arguments += ["--chapters", String(chapter + 1)] }
        return arguments
    }
}
