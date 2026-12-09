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
    /// Sound marks that need a clip, and how many of them have none yet; absent when 0.
    public var sounds: Int?
    public var soundsMissing: Int?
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
    /// Cover image from the head of the script, as written there (relative to the script).
    public var cover: String?
    /// Narrator from the head, written as album artist and composer when exporting.
    public var narrator: String?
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

/// Which bed or kind of sound a mark is: `[music: …]`, `[ambience: …]` or `[sfx: …]`.
public enum SoundLayer: String, Decodable, Sendable, CaseIterable {
    case music, ambience, sfx

    /// Music and ambience run under the speech until the next mark of their layer.
    public var isBed: Bool { self != .sfx }
}

/// A sound mark of the script with its place in the mix.
public struct SoundItem: Decodable, Sendable, Equatable {
    /// Where the mark sits in the speech mix, in samples. An effect the speech waits for takes
    /// `samples` there; a bed and an effect under speech take none of it.
    public var start: Int
    public var samples: Int
    public var status: Status
    /// Running number through the whole script, starting at 1, as `symsound check` counts.
    public var index: Int
    public var layer: SoundLayer
    public var description: String
    /// Ends the bed of its layer.
    public var stop: Bool
    /// An effect under the next sentence instead of a wait for it.
    public var under: Bool
    /// Length of the clip, for a bed the length of its loop.
    public var seconds: Double
    /// Level against the usual level of the layer, in dB.
    public var gainDb: Double
    /// Version, 1 for the first.
    public var take: Int
    /// How long the sound is heard in the full mix, in samples from `start` (absent before 0.3).
    public var audible: Int?

    /// Samples the sound is heard for: what `symsound` measured, else the length of the clip.
    public func heard(sampleRate: Int) -> Int {
        if let audible, audible > 0 { return audible }
        return stop ? 0 : max(samples, Int(seconds * Double(sampleRate)))
    }
}

public enum TimelineItem: Decodable, Sendable, Equatable {
    case segment(SegmentItem)
    case pause(PauseItem)
    case sound(SoundItem)

    private enum Keys: String, CodingKey { case type }

    public init(from decoder: Decoder) throws {
        let type = try decoder.container(keyedBy: Keys.self).decode(String.self, forKey: .type)
        switch type {
        case "segment": self = .segment(try SegmentItem(from: decoder))
        case "pause": self = .pause(try PauseItem(from: decoder))
        case "sound": self = .sound(try SoundItem(from: decoder))
        default:
            throw DecodingError.dataCorrupted(
                .init(codingPath: decoder.codingPath, debugDescription: "unknown timeline item \(type)"))
        }
    }

    public var start: Int {
        switch self {
        case .segment(let segment): segment.start
        case .pause(let pause): pause.start
        case .sound(let sound): sound.start
        }
    }

    public var samples: Int {
        switch self {
        case .segment(let segment): segment.samples
        case .pause(let pause): pause.samples
        case .sound(let sound): sound.samples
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
    /// The stereo mix with music and effects, when the chapter has sound marks; `mix` is the
    /// speech alone, which the waveform shows.
    public var soundMix: String?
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
    /// `designed`, `cloned` or `cloud`; absent from tools older than voice design.
    public var kind: String?
    public var design: String?
    /// Traits a designed voice was made from, to design it again.
    public var designed: VoiceDesign?
    /// What the voice is for, in the words of whoever made it.
    public var about: String?
    /// What is said in the reference recording.
    public var refText: String?
    public var language: String?
    public var `default`: Bool

    public var id: String { name }
}

/// Traits and model settings of a designed voice, as `symsound voice design` takes them and
/// `voice.toml` keeps them. The tool turns them into the description the model reads.
public struct VoiceDesign: Codable, Sendable, Equatable, Hashable {
    /// `female`, `male`, or nil to leave it to the model.
    public var gender: String?
    /// `child`, `young`, `adult`, `middle`, `old`, or nil.
    public var age: String?
    /// Each trait from -2 to 2; 0 leaves it to the model.
    public var pitch = 0
    public var warmth = 0
    public var texture = 0
    /// Timbre after the descriptors of VCTK-RVA. Brightness (muffled to clear), fullness (thin to
    /// full) and edge (soft to sharp) filter the recording; presence (flat to magnetic) is a word.
    public var brightness = 0
    public var fullness = 0
    public var edge = 0
    public var presence = 0
    public var energy = 0
    public var pace = 0
    /// Free description, added after the traits.
    public var describe = ""
    /// Another variant is another voice for the same description.
    public var variant = 1
    /// How strictly the model follows the description, 1 to 3.
    public var strength = 2.0
    /// Steps of the model, 4 to 30.
    public var steps = 10

    public init() {}

    private enum Keys: String, CodingKey {
        case gender, age, pitch, warmth, texture, brightness, fullness, edge, presence, energy, pace, describe
        case variant, strength, steps
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: Keys.self)
        gender = try values.decodeIfPresent(String.self, forKey: .gender)
        age = try values.decodeIfPresent(String.self, forKey: .age)
        pitch = try values.decodeIfPresent(Int.self, forKey: .pitch) ?? 0
        warmth = try values.decodeIfPresent(Int.self, forKey: .warmth) ?? 0
        texture = try values.decodeIfPresent(Int.self, forKey: .texture) ?? 0
        brightness = try values.decodeIfPresent(Int.self, forKey: .brightness) ?? 0
        fullness = try values.decodeIfPresent(Int.self, forKey: .fullness) ?? 0
        edge = try values.decodeIfPresent(Int.self, forKey: .edge) ?? 0
        presence = try values.decodeIfPresent(Int.self, forKey: .presence) ?? 0
        energy = try values.decodeIfPresent(Int.self, forKey: .energy) ?? 0
        pace = try values.decodeIfPresent(Int.self, forKey: .pace) ?? 0
        describe = try values.decodeIfPresent(String.self, forKey: .describe) ?? ""
        variant = try values.decodeIfPresent(Int.self, forKey: .variant) ?? 1
        strength = try values.decodeIfPresent(Double.self, forKey: .strength) ?? 2
        steps = try values.decodeIfPresent(Int.self, forKey: .steps) ?? 10
    }

    /// Traits the tool applies as a filter to the recording; alone they give the model nothing to read.
    private static let filters: Set<String> = ["brightness", "fullness", "edge"]

    /// Every trait by its option name, in the order of `symsound voice design --help`.
    private var traits: [(name: String, value: Int)] {
        [
            ("pitch", pitch), ("warmth", warmth), ("texture", texture), ("brightness", brightness),
            ("fullness", fullness), ("edge", edge), ("presence", presence), ("energy", energy), ("pace", pace),
        ]
    }

    /// Something the model reads describes the voice; the tool refuses a design without.
    public var describesAnything: Bool {
        gender != nil || age != nil || traits.contains { $0.value != 0 && !Self.filters.contains($0.name) }
            || !describe.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Options of `symsound voice design`. The description comes last, after `--`, so a text
    /// that starts with a dash stays a description.
    public var arguments: [String] {
        var arguments = [String]()
        if let gender { arguments += ["--gender", gender] }
        if let age { arguments += ["--age", age] }
        for (name, value) in traits where value != 0 {
            arguments.append("--\(name)=\(value)")
        }
        arguments += [
            "--variant", String(variant),
            "--strength", String(format: "%.2f", strength),
            "--steps", String(steps),
        ]
        let text = describe.trimmingCharacters(in: .whitespacesAndNewlines)
        if !text.isEmpty { arguments += ["--", text] }
        return arguments
    }
}

/// A voice made but not yet in the library, from `symsound voice design` or `voice clone`.
public struct VoiceDraft: Decodable, Sendable, Equatable {
    /// The voice folder: `voice.toml` and the reference recording.
    public var dir: String
    /// The reference recording; for a designed voice, the preview to listen to.
    public var reference: String
    public var seconds: Double
    public var refText: String?
    /// The description the model read, for a designed voice.
    public var description: String?
    public var seed: UInt64?
    public var notes: [String]

    public var folder: URL { URL(fileURLWithPath: dir) }
    public var recording: URL { URL(fileURLWithPath: reference) }
}

public struct DoctorFinding: Decodable, Sendable, Equatable, Identifiable {
    public var name: String
    public var state: String
    public var detail: String
    public var hint: String?
    /// Whether speaking and rendering work without it; a `warn` that is not optional needs
    /// attention. Older tools leave it out.
    public var optional: Bool?

    public var id: String { name + detail }
}

public struct DoctorReport: Decodable, Sendable, Equatable {
    /// Nothing failed.
    public var ok: Bool
    /// Nothing failed and every warning is about something optional. Absent from older tools.
    public var ready: Bool?
    public var findings: [DoctorFinding]
}

/// The part of `symsound check` the app reads: what the tool leaves out of the script or does
/// differently, with the line it is about.
struct Checked: Decodable {
    var warnings: [PlanWarning]
}

/// One line of `symsound --json render`.
public enum RenderEvent: Decodable, Sendable, Equatable {
    case start(segments: Int, toSynthesise: Int, soundsToMake: Int)
    case clip(index: Int, done: Int, of: Int, status: Status)
    case failed(index: Int, message: String)
    /// A clip of music or an effect was made; they are made after the speech.
    case sound(index: Int, done: Int, of: Int)
    case soundFailed(index: Int, message: String)
    case chapter(index: Int)
    case finished(RenderInfo)
    case exported
    case error(String)

    private enum Keys: String, CodingKey {
        case event, result, segments, toSynthesise, soundsToMake, index, done, of, status, message, render, error
    }

    public init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: Keys.self)
        if let event = try values.decodeIfPresent(String.self, forKey: .event) {
            switch event {
            case "start":
                self = .start(
                    segments: try values.decode(Int.self, forKey: .segments),
                    toSynthesise: try values.decode(Int.self, forKey: .toSynthesise),
                    soundsToMake: try values.decodeIfPresent(Int.self, forKey: .soundsToMake) ?? 0)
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
            case "sound":
                self = .sound(
                    index: try values.decode(Int.self, forKey: .index),
                    done: try values.decode(Int.self, forKey: .done),
                    of: try values.decode(Int.self, forKey: .of))
            case "soundfailed":
                self = .soundFailed(
                    index: try values.decode(Int.self, forKey: .index),
                    message: try values.decode(String.self, forKey: .message))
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

/// One take of `symsound sfx` or `symsound music`.
public struct ComposedTake: Decodable, Sendable, Equatable, Identifiable {
    public var path: String
    public var take: Int
    public var seconds: Double

    public var id: Int { take }
    public var url: URL { URL(fileURLWithPath: path) }
}

extension JSONDecoder {
    /// Decoder for everything `symsound` writes.
    public static var symsound: JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }
}

/// What `prepare --cast` found: the speakers it marked and the lines of paragraphs with speech it
/// left with the narrator.
public struct CastOutcome: Sendable, Equatable {
    public var names: [String]
    public var unattributed: [Int]

    public init(names: [String], unattributed: [Int]) {
        self.names = names
        self.unattributed = unattributed
    }
}
