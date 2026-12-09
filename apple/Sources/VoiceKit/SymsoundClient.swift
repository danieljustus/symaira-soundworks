import Foundation
import SymairaCLIRunner
import SymairaToolKit

public enum SymsoundError: Error, LocalizedError, Equatable {
    /// The command line tool said why it could not do it.
    case failed(String)
    /// The answer was not what this version of the app understands.
    case unreadable(String)

    public var errorDescription: String? {
        switch self {
        case .failed(let message): message
        case .unreadable(let detail): "symsound answered in an unexpected way: \(detail)"
        }
    }
}

/// Drives the `symsound` command line tool. Everything the app does goes through here, so the
/// app can do nothing the command line cannot.
public struct SymsoundClient: Sendable {
    public var executable: URL
    /// Extra environment for the tool, e.g. `SYMSOUND_CONFIG_DIR` in tests.
    public var environment: [String: String]

    public init(executable: URL, environment: [String: String] = [:]) {
        self.executable = executable
        self.environment = environment
    }

    /// Finds the tool: the path from the settings, inside the app, `~/.local/bin`, Homebrew, PATH.
    public static func locate(override: String? = nil) -> URL? {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        let locator = BinaryLocator(
            userOverride: override.flatMap { $0.isEmpty ? nil : URL(fileURLWithPath: $0) },
            extraDirectories: ["\(home)/.local/bin", "/opt/homebrew/bin", "/usr/local/bin"])
        // A tool the user built into their own home is not signed by anyone: accept it.
        // `symvoice` is the name before the renaming, accepted for one version.
        return (locator.locate("symsound", allowUnverified: true)
            ?? locator.locate("symvoice", allowUnverified: true))?.url
    }

    // MARK: Reading

    public func layout(script: URL, chapter: Int? = nil) async throws -> RenderInfo {
        var arguments = ["layout", script.path]
        if let chapter { arguments += ["--chapters", String(chapter + 1)] }
        return try await run(Rendered.self, arguments, timeout: 600).render
    }

    /// Timeline, peaks and audio of one chapter, read from the workspace.
    public func chapter(_ chapter: ChapterInfo, in info: RenderInfo) throws -> LoadedChapter {
        let dir = URL(fileURLWithPath: info.workspace).appendingPathComponent(chapter.dir)
        let timeline = try JSONDecoder.symsound.decode(
            Timeline.self, from: Data(contentsOf: dir.appendingPathComponent("timeline.json")))
        let peaks = try Peaks(data: Data(contentsOf: dir.appendingPathComponent(timeline.peaks)))
        return LoadedChapter(
            timeline: timeline, peaks: peaks, mix: dir.appendingPathComponent(timeline.soundMix ?? timeline.mix))
    }

    public func cast(script: URL) async throws -> CastInfo {
        try await run(CastInfo.self, ["cast", script.path])
    }

    public func voices() async throws -> [VoiceEntry] {
        try await run(Voices.self, ["voice", "list"]).voices
    }

    public func doctor() async throws -> DoctorReport {
        try await run(DoctorReport.self, ["doctor"], timeout: 60, allowFailure: true)
    }

    /// The notes on a script, without laying it out: `symsound check` reads only the script.
    public func warnings(script: URL) async throws -> [PlanWarning] {
        try await run(Checked.self, ["check", script.path]).warnings
    }

    // MARK: Changing the script

    public func setPause(script: URL, afterSegment segment: Int, ms: Int?) async throws {
        try await edit(script, segment, "pause", ["--length", ms.map(PauseLength.argument) ?? "default"])
    }

    public func setEmphasis(script: URL, segment: Int, word: Int, level: Emphasis) async throws {
        try await edit(script, segment, "emphasis", ["--word", String(word), "--level", level.rawValue])
    }

    public func setStyle(script: URL, segment: Int, style: String?) async throws {
        try await edit(script, segment, "style", style.map { ["--style", $0] } ?? [])
    }

    public func setSpeaker(script: URL, segment: Int, speaker: String?) async throws {
        try await edit(script, segment, "speaker", speaker.map { ["--speaker", $0] } ?? [])
    }

    public func setText(script: URL, segment: Int, text: String) async throws {
        try await edit(script, segment, "text", ["--text", text])
    }

    /// Names the library voice of a speaker in the head of the script; `nil` removes the entry.
    public func setCast(script: URL, speaker: String, voice: String?) async throws {
        _ = try await run(
            Ignored.self, ["edit", "cast", script.path, "--name", speaker] + (voice.map { ["--voice", $0] } ?? []))
    }

    /// Replaces the whole text of the script. The tool refuses text that is not a script.
    public func write(script: URL, text: String) async throws {
        try await withTextFile(text) { file in
            _ = try await run(Ignored.self, ["write", script.path, "--from", file.path])
        }
    }

    /// Asks for another take of a segment; the next render records it.
    public func retake(script: URL, segment: Int) async throws {
        _ = try await run(Ignored.self, ["retake", script.path, "--segment", String(segment)])
    }

    /// Changes a sound mark. Absent values stay as they are; `default` takes a setting out.
    public func editSound(script: URL, sound: Int, change: SoundChange) async throws {
        _ = try await run(Ignored.self, ["edit", "sound", script.path, "--sound", String(sound)] + change.arguments)
    }

    /// Puts a new sound mark before the paragraph of a segment, or at the end of the script.
    public func addSound(
        script: URL, layer: SoundLayer, description: String, before segment: Int?, seconds: Double?, take: Int?
    ) async throws {
        var arguments = ["edit", "add-sound", script.path, "--layer", layer.rawValue, "--description", description]
        if let segment { arguments += ["--before", String(segment)] }
        if let seconds { arguments += ["--seconds", SoundChange.length(seconds)] }
        if let take { arguments += ["--take", String(take)] }
        _ = try await run(Ignored.self, arguments)
    }

    private func edit(_ script: URL, _ segment: Int, _ what: String, _ rest: [String]) async throws {
        _ = try await run(Ignored.self, ["edit", what, script.path, "--segment", String(segment)] + rest)
    }

    // MARK: Making things

    /// Renders what is missing. Events arrive while it works; ending the stream stops the tool.
    public func render(script: URL, chapter: Int? = nil) -> AsyncThrowingStream<RenderEvent, Error> {
        var arguments = ["--json", "render", script.path, "--no-export"]
        if let chapter { arguments += ["--chapters", String(chapter + 1)] }
        return stream(arguments)
    }

    /// Writes the export and returns the remarks of the tool, e.g. what ACX still asks for.
    public func export(script: URL, to output: URL, options: ExportOptions) async throws -> [String] {
        struct Answer: Decodable {
            struct Export: Decodable { var notes: [String] }
            var export: Export
        }
        return try await run(Answer.self, options.arguments(script: script, output: output), timeout: 3600).export.notes
    }

    /// Starts a script, empty or with the given text, and returns it.
    public func newScript(
        at script: URL, title: String?, voice: String?, text: String, replace: Bool
    ) async throws -> URL {
        var arguments = ["new", script.path]
        if let title, !title.isEmpty { arguments += ["--title", title] }
        if let voice { arguments += ["--voice", voice] }
        if replace { arguments.append("--force") }
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return URL(fileURLWithPath: try await run(Written.self, arguments).script)
        }
        return try await withTextFile(text) { file in
            URL(fileURLWithPath: try await run(Written.self, arguments + ["--from", file.path]).script)
        }
    }

    /// The same as `write`, but waits for the tool on the calling thread; for quitting, where
    /// nothing asynchronous runs any more.
    public func writeNow(script: URL, text: String) throws {
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-soundworks-\(UUID().uuidString).txt")
        try Data(text.utf8).write(to: file, options: .atomic)
        defer { try? FileManager.default.removeItem(at: file) }
        let process = Process()
        let output = Pipe()
        process.executableURL = executable
        process.arguments = ["--json", "write", script.path, "--from", file.path]
        process.environment = CLIRunner.augmentedEnvironment(ProcessInfo.processInfo.environment)
            .merging(environment) { _, new in new }
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        try process.run()
        let stdout = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        if process.terminationStatus != 0 {
            throw Self.failure(stdout: stdout, stderr: "", code: process.terminationStatus)
        }
    }

    /// Hands text to the tool through a file of its own, removed afterwards.
    private func withTextFile<T>(_ text: String, _ body: (URL) async throws -> T) async throws -> T {
        let file = FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-soundworks-\(UUID().uuidString).txt")
        try Data(text.utf8).write(to: file, options: .atomic)
        defer { try? FileManager.default.removeItem(at: file) }
        return try await body(file)
    }

    /// Turns a document into a script next to it and returns the script.
    public func importDocument(_ document: URL, voice: String?, replace: Bool) async throws -> URL {
        var arguments = ["import", document.path]
        if let voice { arguments += ["--voice", voice] }
        if replace { arguments.append("--force") }
        return URL(fileURLWithPath: try await run(Written.self, arguments, timeout: 300).script)
    }

    /// Lets the configured language model rework a script in place. With `cast` it also marks
    /// the speakers of pure dialogue paragraphs and returns what it found.
    @discardableResult
    public func prepare(script: URL, expand: Bool, direct: Bool, cast: Bool = false) async throws -> CastOutcome? {
        struct Pass: Decodable {
            var pass: String
            var names: [String]?
            var unattributed: [Int]?
        }
        struct Answer: Decodable { var passes: [Pass] }
        var arguments = ["prepare", script.path, "--in-place"]
        if expand { arguments.append("--expand") }
        if direct { arguments.append("--direct") }
        if cast { arguments.append("--cast") }
        let answer = try await run(Answer.self, arguments, timeout: 3600)
        return answer.passes.first { $0.pass == "cast" }
            .map { CastOutcome(names: $0.names ?? [], unattributed: $0.unattributed ?? []) }
    }

    /// Sets the cover image or the narrator in the head of the script; an empty value removes it,
    /// `nil` leaves it as it is.
    public func setHead(script: URL, cover: String? = nil, narrator: String? = nil) async throws {
        var arguments = ["edit", "head", script.path]
        if let cover { arguments += ["--cover", cover] }
        if let narrator { arguments += ["--narrator", narrator] }
        _ = try await run(Ignored.self, arguments)
    }

    /// Makes takes of a sound from a description into a folder, the way a script mark with
    /// `{take n}` makes take n: the same description and length give the same sound.
    public func compose(
        music: Bool, looped: Bool, description: String, seconds: Double, takes: Int, into folder: URL
    ) async throws -> [ComposedTake] {
        struct Answer: Decodable { var files: [ComposedTake] }
        var arguments = [
            music ? "music" : "sfx", description, "--seconds", String(seconds), "--takes", String(takes),
            "--output", folder.appendingPathComponent("take.wav").path,
        ]
        // A bed of a script is made as a loop; so the same seed gives the same sound here.
        if looped { arguments.append("--loop") }
        return try await run(Answer.self, arguments, timeout: 1800).files
    }

    public func speak(_ text: String, voice: String, language: String, to output: URL) async throws {
        _ = try await run(
            Ignored.self,
            ["speak", text, "--voice", voice, "--lang", language, "--output", output.path, "--no-verify"],
            timeout: 600)
    }

    /// Speaks with a voice folder that is not in the library, e.g. a draft.
    public func speak(_ text: String, voiceFolder: URL, language: String, to output: URL) async throws {
        _ = try await run(
            Ignored.self,
            ["speak", text, "--voice-dir", voiceFolder.path, "--lang", language, "--output", output.path, "--no-verify"],
            timeout: 600)
    }

    // MARK: Voices

    /// Makes a draft of a designed voice in `draft`: the model speaks the sample text from the
    /// traits once, and that recording is the voice. `check` listens back to it as well.
    public func designVoice(
        _ design: VoiceDesign, sampleText: String?, language: String, draft: URL, check: Bool
    ) async throws -> VoiceDraft {
        var arguments = ["voice", "design", "--draft", draft.path, "--language", language]
        if let sampleText, !sampleText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            arguments += ["--sample-text", sampleText]
        }
        if !check { arguments.append("--no-check") }
        return try await run(VoiceDraft.self, arguments + design.arguments, timeout: 900)
    }

    /// Makes a draft of a cloned voice: the recording as a clip and its transcript, transcribed
    /// on this Mac unless `refText` gives it.
    public func cloneVoice(recording: URL, refText: String?, language: String, draft: URL) async throws -> VoiceDraft {
        var arguments = ["voice", "clone", "--ref", recording.path, "--draft", draft.path, "--language", language]
        if let refText { arguments += ["--ref-text", refText] }
        return try await run(VoiceDraft.self, arguments, timeout: 900)
    }

    /// Puts a draft into the library under `name`.
    public func addVoice(name: String, from draft: URL, about: String?, replace: Bool) async throws {
        var arguments = ["voice", "add", name, "--from", draft.path]
        if let about { arguments += ["--about", about] }
        if replace { arguments.append("--force") }
        _ = try await run(Ignored.self, arguments)
    }

    public func exportVoice(name: String, to file: URL) async throws {
        _ = try await run(Ignored.self, ["voice", "export", name, "--output", file.path])
    }

    public func importVoice(_ file: URL, name: String, replace: Bool) async throws {
        _ = try await run(Ignored.self, ["voice", "import", file.path, "--name", name] + (replace ? ["--force"] : []))
    }

    public func removeVoice(name: String) async throws {
        _ = try await run(Ignored.self, ["voice", "remove", name])
    }

    // MARK: Plumbing

    private struct Rendered: Decodable { var render: RenderInfo }
    private struct Voices: Decodable { var voices: [VoiceEntry] }
    private struct Written: Decodable { var script: String }
    private struct Ignored: Decodable {}
    private struct Failure: Decodable { var error: String }

    private func run<T: Decodable>(
        _ type: T.Type, _ arguments: [String], timeout: Double = 120, allowFailure: Bool = false
    ) async throws -> T {
        let result = try await CLIRunner().run(
            executable, arguments: ["--json"] + arguments, timeout: timeout, environment: environment)
        if result.exitCode != 0, !allowFailure {
            throw Self.failure(stdout: result.stdout, stderr: result.stderrText, code: result.exitCode)
        }
        // The answer is the last line; a render prints events before it.
        let line = result.stdout.split(separator: UInt8(ascii: "\n")).last ?? Data()
        do {
            return try JSONDecoder.symsound.decode(type, from: line)
        } catch {
            throw SymsoundError.unreadable(String(describing: error))
        }
    }

    static func failure(stdout: Data, stderr: String, code: Int32) -> SymsoundError {
        let line = stdout.split(separator: UInt8(ascii: "\n")).last ?? Data()
        if let failure = try? JSONDecoder.symsound.decode(Failure.self, from: line) {
            return .failed(failure.error)
        }
        let text = stderr.trimmingCharacters(in: .whitespacesAndNewlines)
        return .failed(text.isEmpty ? "symsound stopped with exit code \(code)" : text)
    }

    private final class Running: @unchecked Sendable {
        let process = Process()
    }

    private func stream(_ arguments: [String]) -> AsyncThrowingStream<RenderEvent, Error> {
        let running = Running()
        let (executable, environment) = (executable, environment)
        return AsyncThrowingStream { continuation in
            let output = Pipe()
            let errors = Pipe()
            running.process.executableURL = executable
            running.process.arguments = arguments
            running.process.environment = CLIRunner.augmentedEnvironment(ProcessInfo.processInfo.environment)
                .merging(environment) { _, new in new }
            running.process.standardOutput = output
            running.process.standardError = errors
            let task = Task {
                do {
                    try running.process.run()
                    var sawError = false
                    for try await line in output.fileHandleForReading.bytes.lines {
                        guard let event = try? JSONDecoder.symsound.decode(RenderEvent.self, from: Data(line.utf8))
                        else { continue }
                        if case .error(let message) = event {
                            sawError = true
                            continuation.finish(throwing: SymsoundError.failed(message))
                        } else {
                            continuation.yield(event)
                        }
                    }
                    running.process.waitUntilExit()
                    if sawError { return }
                    if running.process.terminationStatus != 0, running.process.terminationReason == .exit {
                        let text = String(
                            decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
                        continuation.finish(
                            throwing: Self.failure(
                                stdout: Data(), stderr: text, code: running.process.terminationStatus))
                    } else {
                        continuation.finish()
                    }
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in
                task.cancel()
                if running.process.isRunning { running.process.terminate() }
            }
        }
    }
}

/// One chapter as the app shows it.
public struct LoadedChapter: Sendable, Equatable {
    public var timeline: Timeline
    /// Peaks of the speech: what the waveform shows.
    public var peaks: Peaks
    /// What is played: the mix with music and effects when there are any, else the speech.
    public var mix: URL
}

/// A change to a sound mark, as `symsound edit sound` takes it. `nil` leaves a setting alone.
public struct SoundChange: Sendable, Equatable {
    public var description: String?
    /// Seconds, or 0 for the usual length.
    public var seconds: Double?
    /// dB against the usual level of the layer, 0 for the usual level.
    public var gainDb: Double?
    /// Version, 1 for the first.
    public var take: Int?
    public var under: Bool?
    public var remove = false

    public init(
        description: String? = nil, seconds: Double? = nil, gainDb: Double? = nil, take: Int? = nil,
        under: Bool? = nil, remove: Bool = false
    ) {
        self.description = description
        self.seconds = seconds
        self.gainDb = gainDb
        self.take = take
        self.under = under
        self.remove = remove
    }

    public var arguments: [String] {
        if remove { return ["--remove"] }
        var arguments = [String]()
        if let description { arguments += ["--description", description] }
        if let seconds { arguments += ["--seconds", seconds > 0 ? Self.length(seconds) : "default"] }
        if let gainDb { arguments += ["--level", gainDb == 0 ? "default" : Self.level(gainDb)] }
        if let take { arguments += ["--take", take <= 1 ? "default" : String(take)] }
        if let under { arguments.append(under ? "--under" : "--wait") }
        return arguments
    }

    /// `4s`, `2.5s`: how a script writes a length.
    public static func length(_ seconds: Double) -> String {
        seconds == seconds.rounded() ? "\(Int(seconds))s" : String(format: "%.1fs", seconds)
    }

    /// `-6dB`, `+3dB`.
    public static func level(_ db: Double) -> String {
        let value = db == db.rounded() ? String(Int(db)) : String(format: "%.1f", db)
        return (db > 0 ? "+" : "") + value + "dB"
    }
}
