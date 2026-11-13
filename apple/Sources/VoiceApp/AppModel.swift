import AppKit
import Observation
import SwiftUI
import SymairaTheme
import VoiceKit

/// Where the sidebar leads.
public enum Destination: String, CaseIterable, Hashable, Sendable {
    case studio, voices, importer

    var label: String {
        switch self {
        case .studio: L("Studio")
        case .voices: L("Voices")
        case .importer: L("Import")
        }
    }

    var icon: SymairaIcon {
        switch self {
        case .studio: .audio
        case .voices: .microphone
        case .importer: .documentAdd
        }
    }
}

struct Notice: Equatable {
    var message: String
    var tone: SymairaTone
}

struct RenderProgress: Equatable {
    var done = 0
    var of = 0
}

/// Preference keys of the app.
enum Preference {
    static let appearance = "voice_appearance"
    static let toolPath = "voice_cli_path"
    static let lastScript = "voice_last_script"
    static let zoom = "voice_zoom"
}

/// State of the app. It keeps no audio logic of its own: every change goes to `symvoice`, and
/// what the window shows is what the tool wrote into the workspace.
@MainActor
@Observable
public final class AppModel {
    var destination: Destination = .studio

    /// Absent when the command line tool was not found.
    private(set) var client: SymvoiceClient?
    private(set) var doctor: DoctorReport?

    private(set) var script: URL?
    private(set) var project: SymairaPageLoadState<RenderInfo> = .idle
    private(set) var chapterIndex = 0
    private(set) var chapter: LoadedChapter?
    /// Index of the selected item in the timeline of the chapter.
    private(set) var selection: Int?
    var finder: Finder = .everything
    var notice: Notice?
    /// An edit is on its way to the script.
    private(set) var isApplying = false
    private(set) var progress: RenderProgress?
    private(set) var voices: SymairaPageLoadState<[VoiceEntry]> = .idle

    let player = Player()
    @ObservationIgnored weak var undoManager: UndoManager?
    @ObservationIgnored private var renderTask: Task<Void, Never>?
    @ObservationIgnored private var started = false
    @ObservationIgnored private let defaults: UserDefaults

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
    }

    var info: RenderInfo? {
        if case .loaded(let info) = project { info } else { nil }
    }

    var isRendering: Bool { progress != nil }

    var selectedItem: TimelineItem? {
        guard let chapter, let selection, chapter.timeline.items.indices.contains(selection) else { return nil }
        return chapter.timeline.items[selection]
    }

    // MARK: Start

    func start() {
        guard !started else { return }
        started = true
        locateTool()
        if let path = defaults.string(forKey: Preference.lastScript), FileManager.default.fileExists(atPath: path) {
            Task { await open(URL(fileURLWithPath: path)) }
        }
    }

    /// Looks for `symvoice` again, e.g. after the path in the settings changed.
    func locateTool() {
        client = SymvoiceClient.locate(override: defaults.string(forKey: Preference.toolPath))
            .map { SymvoiceClient(executable: $0) }
        doctor = nil
        guard let client else { return }
        Task {
            doctor = try? await client.doctor()
            await loadVoices()
        }
    }

    func loadVoices() async {
        guard let client else {
            voices = .failed(L("The symvoice command line tool was not found. Set its path in Settings."))
            return
        }
        if case .loaded = voices {} else { voices = .loading }
        do {
            voices = .loaded(try await client.voices())
        } catch {
            voices = .failed(describe(error))
        }
    }

    // MARK: Script

    func chooseScript() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.plainText, .init(filenameExtension: "md") ?? .plainText]
        panel.message = L("Choose a script (.voice.md, .md or .txt).")
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task { await open(url) }
    }

    func open(_ url: URL) async {
        stopRendering()
        script = url
        defaults.set(url.path, forKey: Preference.lastScript)
        chapterIndex = 0
        chapter = nil
        selection = nil
        notice = nil
        project = .loading
        player.load(nil, keepPosition: false)
        destination = .studio
        await reload()
    }

    /// Reads the script again and lays out every chapter.
    func reload() async {
        await refresh(wholeScript: true)
    }

    private func refresh(wholeScript: Bool) async {
        guard let client, let script else { return }
        do {
            let info = try await client.layout(script: script, chapter: wholeScript ? nil : chapterIndex)
            show(info)
        } catch {
            if info == nil {
                project = .failed(describe(error))
            } else {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    /// Takes over what a layout or render answered and reads the open chapter from disk.
    private func show(_ info: RenderInfo) {
        let sameChapter = chapter?.timeline.chapter == chapterIndex
        project = .loaded(info)
        chapterIndex = min(chapterIndex, max(0, info.project.chapters.count - 1))
        guard info.project.chapters.indices.contains(chapterIndex) else {
            chapter = nil
            return
        }
        do {
            let loaded = try client?.chapter(info.project.chapters[chapterIndex], in: info)
            chapter = loaded
            if let selection, !(loaded?.timeline.items.indices.contains(selection) ?? false) {
                self.selection = nil
            }
            player.load(loaded?.mix, keepPosition: sameChapter)
        } catch {
            chapter = nil
            notice = Notice(message: describe(error), tone: .critical)
        }
    }

    func selectChapter(_ index: Int) {
        guard index != chapterIndex, let info, info.project.chapters.indices.contains(index) else { return }
        chapterIndex = index
        selection = nil
        show(info)
    }

    // MARK: Selection and playback

    func select(_ index: Int?, seek: Bool = true) {
        selection = index
        guard seek, let chapter, let index, chapter.timeline.items.indices.contains(index) else { return }
        player.seek(to: Double(chapter.timeline.items[index].start) / Double(chapter.timeline.sampleRate))
    }

    /// Jumps to the next or previous item the finder matches.
    func step(forward: Bool) {
        guard let chapter,
            let next = chapter.timeline.step(from: selection, forward: forward, finder: finder)
        else { return }
        select(next)
    }

    /// Plays one item, with a short run-up when it is a pause.
    func play(item index: Int) {
        guard let chapter, chapter.timeline.items.indices.contains(index) else { return }
        let item = chapter.timeline.items[index]
        let rate = Double(chapter.timeline.sampleRate)
        var (from, to) = (Double(item.start) / rate, Double(item.start + item.samples) / rate)
        if case .pause = item {
            from = max(0, from - 1.5)
            to = min(chapter.timeline.seconds, to + 1.5)
        }
        selection = index
        player.play(from: from, to: to)
    }

    // MARK: Edits

    func setPause(afterSegment segment: Int, ms: Int?) {
        edit { client, script in try await client.setPause(script: script, afterSegment: segment, ms: ms) }
    }

    func setEmphasis(segment: Int, word: Int, level: Emphasis) {
        edit { client, script in
            try await client.setEmphasis(script: script, segment: segment, word: word, level: level)
        }
    }

    func setStyle(segment: Int, style: String) {
        let style = style.trimmingCharacters(in: .whitespacesAndNewlines)
        edit { client, script in
            try await client.setStyle(script: script, segment: segment, style: style.isEmpty ? nil : style)
        }
    }

    func setSpeaker(segment: Int, speaker: String?) {
        edit { client, script in try await client.setSpeaker(script: script, segment: segment, speaker: speaker) }
    }

    func setText(segment: Int, text: String) {
        edit { client, script in try await client.setText(script: script, segment: segment, text: text) }
    }

    func retake(segment: Int) {
        guard let client, let script, !isApplying else { return }
        isApplying = true
        Task {
            defer { isApplying = false }
            do {
                try await client.retake(script: script, segment: segment)
                await refresh(wholeScript: false)
                notice = Notice(
                    message: L("Sentence %d is recorded again with the next render.", segment), tone: .informative)
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    /// Sends one change to the script and shows the result. The script as it was goes onto the
    /// undo stack, so ⌘Z takes any edit back.
    private func edit(_ change: @escaping @Sendable (SymvoiceClient, URL) async throws -> Void) {
        guard let client, let script, !isApplying, !isRendering else { return }
        isApplying = true
        Task {
            defer { isApplying = false }
            let before = try? Data(contentsOf: script)
            do {
                try await change(client, script)
                if let before, (try? Data(contentsOf: script)) != before {
                    registerUndo(restoring: before)
                }
                await refresh(wholeScript: false)
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    private func registerUndo(restoring data: Data) {
        guard let undoManager else { return }
        undoManager.beginUndoGrouping()
        undoManager.registerUndo(withTarget: self) { model in
            MainActor.assumeIsolated { model.restore(data) }
        }
        undoManager.setActionName(L("Script Change"))
        undoManager.endUndoGrouping()
    }

    /// Puts an earlier text of the script back. The text it replaces is registered right away,
    /// while the undo manager is still undoing, so that it lands on the redo stack.
    private func restore(_ data: Data) {
        guard let script else { return }
        do {
            let current = try Data(contentsOf: script)
            try data.write(to: script, options: .atomic)
            registerUndo(restoring: current)
            Task { await refresh(wholeScript: true) }
        } catch {
            notice = Notice(message: describe(error), tone: .critical)
        }
    }

    // MARK: Render and export

    func render(wholeScript: Bool = true) {
        guard let client, let script, !isRendering else { return }
        progress = RenderProgress()
        notice = nil
        player.pause()
        let chapter = wholeScript ? nil : chapterIndex
        renderTask = Task {
            var failures = 0
            do {
                for try await event in client.render(script: script, chapter: chapter) {
                    switch event {
                    case .start(_, let toSynthesise): progress = RenderProgress(done: 0, of: toSynthesise)
                    case .clip(_, let done, let of, _): progress = RenderProgress(done: done, of: of)
                    case .failed: failures += 1
                    case .finished(let info): show(info)
                    case .chapter, .exported, .error: break
                    }
                }
                if !Task.isCancelled, let counts = info?.project.counts {
                    notice = Self.summary(counts, failures: failures)
                }
            } catch is CancellationError {
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
            progress = nil
            if Task.isCancelled { await refresh(wholeScript: true) }
        }
    }

    func stopRendering() {
        renderTask?.cancel()
        renderTask = nil
    }

    private static func summary(_ counts: Counts, failures: Int) -> Notice {
        if counts.missing > 0 || failures > 0 {
            return Notice(
                message: L("Sentences without audio: %d. Check Setup in Settings, then render again.", counts.missing),
                tone: .warning)
        }
        if counts.review + counts.bad > 0 {
            return Notice(
                message: L(
                    "Rendered. Sentences worth a second listen: %d. Choose Review to step through them.",
                    counts.review + counts.bad),
                tone: .warning)
        }
        return Notice(message: L("Rendered. Every sentence matches its text."), tone: .positive)
    }

    func export(format: String) {
        guard let client, let script, let info else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.init(filenameExtension: format) ?? .audio]
        panel.nameFieldStringValue =
            (info.project.title ?? script.deletingPathExtension().lastPathComponent) + "." + format
        panel.directoryURL = script.deletingLastPathComponent()
        guard panel.runModal() == .OK, let output = panel.url else { return }
        isApplying = true
        Task {
            defer { isApplying = false }
            do {
                try await client.export(script: script, to: output, format: format)
                notice = Notice(message: L("Exported %@.", output.lastPathComponent), tone: .positive)
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    // MARK: Import and voices

    /// Makes a script from a document and opens it. Returns what went wrong, if anything.
    func importDocument(_ document: URL, voice: String?, expand: Bool, direct: Bool) async -> String? {
        guard let client else { return L("The symvoice command line tool was not found. Set its path in Settings.") }
        do {
            let script = try await client.importDocument(document, voice: voice, replace: true)
            if expand || direct {
                try await client.prepare(script: script, expand: expand, direct: direct)
            }
            await open(script)
            return nil
        } catch {
            return describe(error)
        }
    }

    func addVoice(name: String, recording: URL?, design: String?, language: String) async -> String? {
        guard let client else { return L("The symvoice command line tool was not found. Set its path in Settings.") }
        do {
            try await client.addVoice(name: name, recording: recording, design: design, language: language)
            await loadVoices()
            return nil
        } catch {
            return describe(error)
        }
    }

    /// Speaks a sample with a voice and returns the file.
    func sample(of voice: VoiceEntry) async throws -> URL {
        guard let client else { throw SymvoiceError.failed(L("The symvoice command line tool was not found. Set its path in Settings.")) }
        let english = voice.language == "en"
        let output = FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-voice-sample-\(voice.name).wav")
        try await client.speak(
            english
                ? "Good morning. This is how this voice sounds, calm and clear."
                : "Guten Morgen. So klingt diese Stimme, ruhig und deutlich.",
            voice: voice.name, language: english ? "en" : "de", to: output)
        return output
    }

    private func describe(_ error: Error) -> String {
        (error as? LocalizedError)?.errorDescription ?? error.localizedDescription
    }
}
