import Foundation

/// The peaks file next to a chapter mix: one minimum and maximum per 10 ms, so a waveform can be
/// drawn without reading the audio. Layout: `SVPK`, then version, sample rate, bucket size and
/// count as little endian u32, then count pairs of i16.
public struct Peaks: Sendable, Equatable {
    public let sampleRate: Int
    /// Samples per pair.
    public let bucket: Int
    public let low: [Int16]
    public let high: [Int16]

    public enum Failure: Error, Equatable {
        case notAPeaksFile
        case unknownVersion(Int)
        case truncated(expected: Int, found: Int)
    }

    public init(data: Data) throws {
        let header = 20
        guard data.count >= header, data.prefix(4) == Data("SVPK".utf8) else {
            throw Failure.notAPeaksFile
        }
        func u32(_ offset: Int) -> Int {
            var value: UInt32 = 0
            for i in 0..<4 { value |= UInt32(data[data.startIndex + offset + i]) << (8 * UInt32(i)) }
            return Int(value)
        }
        guard u32(4) == 1 else { throw Failure.unknownVersion(u32(4)) }
        let (rate, bucket, count) = (u32(8), u32(12), u32(16))
        guard data.count >= header + count * 4, rate > 0, bucket > 0 else {
            throw Failure.truncated(expected: header + count * 4, found: data.count)
        }
        func i16(_ offset: Int) -> Int16 {
            let base = data.startIndex + offset
            return Int16(bitPattern: UInt16(data[base]) | UInt16(data[base + 1]) << 8)
        }
        var low = [Int16](), high = [Int16]()
        low.reserveCapacity(count)
        high.reserveCapacity(count)
        for i in 0..<count {
            low.append(i16(header + i * 4))
            high.append(i16(header + i * 4 + 2))
        }
        self.sampleRate = rate
        self.bucket = bucket
        self.low = low
        self.high = high
    }

    /// Lowest and highest sample, as -1...1, for each of `count` columns that are
    /// `samplesPerColumn` wide and start at `startSample`. Columns outside the audio are silent.
    public func columns(from startSample: Double, samplesPerColumn: Double, count: Int) -> [ClosedRange<Float>] {
        guard samplesPerColumn > 0, count > 0 else { return [] }
        return (0..<count).map { column in
            let from = startSample + Double(column) * samplesPerColumn
            let first = max(0, Int((from / Double(bucket)).rounded(.down)))
            let last = min(low.count, Int(((from + samplesPerColumn) / Double(bucket)).rounded(.up)))
            guard first < last else { return 0...0 }
            var (lowest, highest) = (Int16.max, Int16.min)
            for i in first..<last {
                lowest = min(lowest, low[i])
                highest = max(highest, high[i])
            }
            return (Float(lowest) / 32768)...(Float(highest) / 32768)
        }
    }
}
