import Foundation

// What `symsound --json` and the files of a workspace say. Field names follow the JSON
// (snake case, decoded with `.convertFromSnakeCase`); nothing here is computed by the app.

/// How many segments of a chapter or script are in which state.
public struct Counts: Decodable, Sendable, Equatable {
    public var segments: Int
    public var ok: Int
    public var review: Int
    public var bad: Int
    public var missing: Int
}

public struct ChapterInfo: Decodable, Sendable, Equatable, Identifiable {
    public var index: Int
    public var title: String
    /// Directory of the chapter inside the workspace, e.g. `chapters/001`.
    public var dir: String
    public var samples: Int
    public var seconds: Double
    public var counts: Counts

    public var id: Int { index }
}

public struct VoiceInfo: Decodable, Sendable, Equatable, Identifiable {
    public var key: String
    public var description: String
    /// The library voice behind the name; absent for a voice defined in the script.
    public var library: String?

    public var id: String { key }
}

public struct PlanWarning: Decodable, Sendable, Equatable {
    /// Line in the script, 0 when the warning is about the script as a whole.
    public var line: Int
    public var message: String
}

public struct Project: Decodable, Sendable, Equatable {
    public var title: String?
    public var author: String?
    public var language: String
    public var seconds: Double
    public var counts: Counts
    public var chapters: [ChapterInfo]
    public var voices: [VoiceInfo]
    public var warnings: [PlanWarning]
}

/// Answer of `layout` and `render`: where things are and what there is.
public struct RenderInfo: Decodable, Sendable, Equatable {
    public var script: String
    public var workspace: String
    public var project: Project
}

public enum Status: String, Decodable, Sendable {
    case ok, review, bad, missing
}

public enum Emphasis: String, Decodable, Sendable, CaseIterable {
    case none, moderate, strong
}

/// A range of bytes in the script file.
public struct Span: Decodable, Sendable, Equatable {
    public var start: Int
    public var end: Int
}

/// A word with the punctuation attached to it.
public struct Token: Decodable, Sendable, Equatable {
    public var text: String
    /// Absent when the token has no letters or digits, so it cannot be stressed.
    public var word: Span?
    public var emphasis: Emphasis
}

/// What the listener heard in a clip, compared with the text.
public struct Check: Decodable, Sendable, Equatable {
    public var heard: String
    public var wordError: Double
    public var missing: [String]
    public var extra: [String]

    public var differs: Bool { !missing.isEmpty || !extra.isEmpty }
}

public struct SegmentItem: Decodable, Sendable, Equatable, Identifiable {
    /// Position and length in the chapter mix, in samples.
    public var start: Int
    public var samples: Int
    public var status: Status
    /// Running number through the whole script, starting at 1.
    public var index: Int
    public var kind: String
    public var take: Int
    public var voice: String
    /// Direction written in the script, e.g. "leise, besorgt".
    public var style: String?
    public var language: String
    public var text: String
    public var tokens: [Token]
    public var paragraph: Int
    /// Silence inside the clip before and after the speech, in samples.
    public var lead: Int
    public var trail: Int
    public var check: Check?
    /// Set when the pace is unusual for the voice: 0.5 is half as slow again, -0.3 is 30 %
    /// faster.
    public var paceOff: Double?
    /// Where each word is spoken, from `symsound` (absent in timelines from before 0.2).
    public var words: [WordTime]?

    public var id: Int { index }
    public var isHeading: Bool { kind == "heading" }
}

/// A word and where it is spoken, in samples from the start of its segment.
public struct WordTime: Decodable, Sendable, Equatable {
    /// Index into the tokens of the segment.
    public var token: Int
    public var start: Int
    public var end: Int
}

public struct PauseItem: Decodable, Sendable, Equatable {
    public var start: Int
    public var samples: Int
    public var ms: Int
    /// `start`, `end`, `sentence`, `paragraph`, `heading`, `chapter`, `scene`, `clause` or
    /// `explicit` (written into the script as `[600ms]`).
    public var kind: String

    public var isExplicit: Bool { kind == "explicit" }
}

public enum TimelineItem: Decodable, Sendable, Equatable {
    case segment(SegmentItem)
    case pause(PauseItem)

    private enum Keys: String, CodingKey { case type }

    public init(from decoder: Decoder) throws {
        let type = try decoder.container(keyedBy: Keys.self).decode(String.self, forKey: .type)
        switch type {
        case "segment": self = .segment(try SegmentItem(from: decoder))
        case "pause": self = .pause(try PauseItem(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "unknown timeline item \(type)"))
        }
    }

    public var start: Int {
        switch self {
        case .segment(let segment): segment.start
        case .pause(let pause): pause.start
        }
    }

    public var samples: Int {
        switch self {
        case .segment(let segment): segment.samples
        case .pause(let pause): pause.samples
        }
    }
}

/// `timeline.json` of a chapter: every clip and every pause with its exact place in the mix.
public struct Timeline: Decodable, Sendable, Equatable {
    public var schema: Int
    public var sampleRate: Int
    public var chapter: Int
    public var title: String
    public var samples: Int
    public var seconds: Double
    public var mix: String
    public var peaks: String
    public var peakBucket: Int
    public var counts: Counts
    public var items: [TimelineItem]
}

/// Who speaks in a script and with which voice, from `symsound cast`. Read from the script
/// alone, so it is there even while a speaker has no voice and the script cannot be laid out.
public struct CastInfo: Decodable, Sendable, Equatable {
    public struct Speaker: Decodable, Sendable, Equatable, Identifiable {
        public var name: String
        /// Library voice the name stands for, if any.
        public var voice: String?
        /// `head` (named in the script), `library` (a library voice of that name),
        /// `inline` (defined in the script) or `missing`.
        public var source: String
        public var ready: Bool

        public var id: String { name.lowercased() }
    }

    /// Voice for everything without a speaker mark.
    public var `default`: String?
    public var speakers: [Speaker]
    /// Names of all library voices.
    public var library: [String]
}

public struct VoiceEntry: Decodable, Sendable, Equatable, Identifiable {
    public var name: String
    public var description: String
    public var design: String?
    public var language: String?
    public var `default`: Bool

    public var id: String { name }
}

public struct DoctorFinding: Decodable, Sendable, Equatable, Identifiable {
    public var name: String
    public var state: String
    public var detail: String
    public var hint: String?

    public var id: String { name + detail }
}

public struct DoctorReport: Decodable, Sendable, Equatable {
    public var ok: Bool
    public var findings: [DoctorFinding]
}

/// One line of `symsound --json render`.
public enum RenderEvent: Decodable, Sendable, Equatable {
    case start(segments: Int, toSynthesise: Int)
    case clip(index: Int, done: Int, of: Int, status: Status)
    case failed(index: Int, message: String)
    case chapter(index: Int)
    case finished(RenderInfo)
    case exported
    case error(String)

    private enum Keys: String, CodingKey {
        case event, result, segments, toSynthesise, index, done, of, status, message, render, error
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: Keys.self)
        if let event = try values.decodeIfPresent(String.self, forKey: .event) {
            switch event {
            case "start":
                self = .start(
                    segments: try values.decode(Int.self, forKey: .segments),
                    toSynthesise: try values.decode(Int.self, forKey: .toSynthesise))
            case "clip":
                self = .clip(
                    index: try values.decode(Int.self, forKey: .index),
                    done: try values.decode(Int.self, forKey: .done),
                    of: try values.decode(Int.self, forKey: .of),
                    status: try values.decode(Status.self, forKey: .status))
            case "failed":
                self = .failed(
                    index: try values.decode(Int.self, forKey: .index),
                    message: try values.decode(String.self, forKey: .message))
            case "chapter":
                self = .chapter(index: try values.decode(Int.self, forKey: .index))
            default:
                throw DecodingError.dataCorruptedError(
                    forKey: .event, in: values, debugDescription: "unknown event \(event)")
            }
            return
        }
        switch try values.decode(String.self, forKey: .result) {
        case "rendered", "layout":
            self = .finished(try values.decode(RenderInfo.self, forKey: .render))
        case "error":
            self = .error(try values.decode(String.self, forKey: .error))
        default:
            self = .exported
        }
    }
}

extension JSONDecoder {
    /// Decoder for everything `symsound` writes.
    public static var symsound: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }
}
