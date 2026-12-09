import AppKit
import Observation
import SwiftUI
import SymairaTheme
import UniformTypeIdentifiers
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

/// The two ways the Studio shows a script: as audio to listen to and fine-tune, or as text to write.
enum StudioMode: Hashable {
    case audio, text
}

struct Notice: Equatable {
    var message: String
    var tone: SymairaTone
}

struct RenderProgress: Equatable {
    var done = 0
    var of = 0
    /// Music and effects are made after the speech.
    var sounds = false
}

/// What the window for trying a sound was opened for: a mark of the script, or a new sound.
struct SoundLabRequest: Identifiable, Equatable {
    /// The mark whose sound is tried; `nil` for a new mark or a file of its own.
    var mark: SoundItem?
    /// The sentence a new mark goes before; `nil` puts it at the end of the script.
    var before: Int?
    let id = UUID()
}

/// Which way of making a voice is open on the Voices page.
enum VoiceSheet: Identifiable, Equatable {
    /// Design a new voice, or design an existing one again.
    case design(VoiceEntry?)
    case clone
    /// Add the voice of a `.symvoice` file.
    case importing(URL)

    var id: String {
        switch self {
        case .design(let voice): "design-\(voice?.name ?? "")"
        case .clone: "clone"
        case .importing(let file): "import-\(file.path)"
        }
    }
}

/// Where the track should scroll to: its left edge in seconds. The serial makes two requests for
/// the same place two changes.
struct ScrollRequest: Equatable {
    var left: Double
    var serial: Int
}

/// Preference keys of the app.
enum Preference {
    static let appearance = "voice_appearance"
    static let toolPath = "voice_cli_path"
    static let lastScript = "voice_last_script"
    static let zoom = "voice_zoom"
}

/// State of the app. It keeps no audio logic of its own: every change goes to `symsound`, and
/// what the window shows is what the tool wrote into the workspace.
@MainActor
@Observable
public final class AppModel {
    var destination: Destination = .studio

    /// Absent when the command line tool was not found.
    private(set) var client: SymsoundClient?
    private(set) var doctorState: SymairaPageLoadState<DoctorReport> = .idle

    var doctor: DoctorReport? {
        if case .loaded(let report) = doctorState { report } else { nil }
    }

    /// The library has been read and holds no voice: nothing can be spoken yet.
    var hasNoVoices: Bool {
        if case .loaded(let list) = voices { list.isEmpty } else { false }
    }

    /// One line about whether the tool behind the app can work, for the sidebar.
    var setupStatus: (text: String, tone: SymairaTone) {
        guard client != nil else { return (L("Tool not found"), .critical) }
        if isRendering { return (L("Rendering…"), .neutral) }
        switch doctorState {
        case .idle, .loading:
            return (L("Checking setup…"), .neutral)
        case .loaded(let doctor):
            if !doctor.ok { return (L("Setup incomplete"), .warning) }
            if hasNoVoices { return (L("No voices yet"), .warning) }
            if doctor.ready == false { return (L("Setup needs attention"), .warning) }
            return (L("Ready"), .positive)
        case .failed:
            return (L("Setup check failed"), .critical)
        }
    }

    private(set) var script: URL?
    private(set) var project: SymairaPageLoadState<RenderInfo> = .idle
    /// What the tool leaves out of the script or does differently (a sound mark inside a
    /// sentence, an unknown setting or tag, a speaker without text), with its line: from the last
    /// layout, and after a save in the text view from `symsound check`.
    private(set) var scriptWarnings: [PlanWarning] = []
    private(set) var chapterIndex = 0
    private(set) var chapter: LoadedChapter?
    /// Index of the selected item in the timeline of the chapter.
    private(set) var selection: Int?
    var finder: Finder = .everything
    var notice: Notice?
    /// A stretch of time selected in the track, as in an audio editor. Independent of the
    /// selected item: a range can span many sentences.
    private(set) var range: TimeRange?
    /// Playing a range repeats it.
    private(set) var loops = false
    /// Horizontal zoom of the track in points per second.
    private(set) var zoom: Double
    /// The part of the chapter the track shows, reported by the track.
    private(set) var visible = TimeRange(0, 0)
    private(set) var scrollRequest: ScrollRequest?
    var showsExport = false
    var exportOptions = ExportOptions()
    /// The window for trying a sound, while it is open.
    var soundLab: SoundLabRequest?
    /// An edit is on its way to the script.
    private(set) var isApplying = false
    private(set) var progress: RenderProgress?
    private(set) var voices: SymairaPageLoadState<[VoiceEntry]> = .idle
    /// The sheet of the Voices page that is open, if any; menu commands open them too.
    var voiceSheet: VoiceSheet?
    var studioMode: StudioMode = .audio
    var showsNewScript = false
    /// Speakers of the open script and their voices; read from the script alone.
    private(set) var cast: CastInfo?
    /// The script as text in the editor of the Studio. Saved through the tool shortly after
    /// typing stops, so the speaker list follows what is written.
    var editorText = "" {
        didSet { if editorText != savedText { scheduleAutosave() } }
    }
    /// The text as it was last read from or written to the file.
    private(set) var savedText = ""
    /// Why the editor text could not be saved, e.g. a broken head.
    private(set) var textProblem: String?
    @ObservationIgnored private var autosaveTask: Task<Void, Never>?

    let player = Player()
    let updates: UpdateModel
    @ObservationIgnored weak var undoManager: UndoManager?
    @ObservationIgnored private var renderTask: Task<Void, Never>?
    @ObservationIgnored private var started = false
    @ObservationIgnored private let defaults: UserDefaults
    /// Width of the track in points, reported by the track.
    @ObservationIgnored private var trackWidth: Double = 0

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        self.updates = UpdateModel(defaults: defaults)
        let stored = defaults.double(forKey: Preference.zoom)
        zoom = Zoom.clamped(stored > 0 ? stored : 140)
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
        Task { await updates.checkOnLaunchIfEnabled() }
        if let path = defaults.string(forKey: Preference.lastScript), FileManager.default.fileExists(atPath: path) {
            Task { await open(URL(fileURLWithPath: path)) }
        }
    }

    /// Looks for `symsound` again, e.g. after the path in the settings changed.
    func locateTool() {
        client = SymsoundClient.locate(override: defaults.string(forKey: Preference.toolPath))
            .map { SymsoundClient(executable: $0) }
        doctorState = .idle
        guard client != nil else { return }
        Task {
            await refreshDoctor()
            await loadVoices()
        }
    }

    func refreshDoctor() async {
        guard let client else {
            doctorState = .failed(missingTool)
            return
        }
        doctorState = .loading
        do {
            doctorState = .loaded(try await client.doctor())
        } catch {
            doctorState = .failed(describe(error))
        }
    }

    func loadVoices() async {
        guard let client else {
            voices = .failed(L("The symsound command line tool was not found. Set its path in Settings."))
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
        saveTextNow()
        script = url
        defaults.set(url.path, forKey: Preference.lastScript)
        chapterIndex = 0
        chapter = nil
        selection = nil
        range = nil
        notice = nil
        project = .loading
        scriptWarnings = []
        player.load(nil, keepPosition: false)
        destination = .studio
        cast = nil
        studioMode = .audio
        reloadEditorText(force: true)
        await reload()
        await loadCast()
        // A script that cannot be laid out, or has nothing to say yet, is a script to write.
        if info == nil || info?.project.counts.segments == 0 { studioMode = .text }
    }

    /// Starts a script at a place the user chooses and opens it. Returns what went wrong, if anything.
    func createScript(at url: URL, title: String, voice: String?, text: String) async -> String? {
        guard let client else { return L("The symsound command line tool was not found. Set its path in Settings.") }
        do {
            // The save panel has already asked whether to replace an existing file.
            let script = try await client.newScript(
                at: url, title: title, voice: voice, text: text, replace: FileManager.default.fileExists(atPath: url.path))
            showsNewScript = false
            await open(script)
            return nil
        } catch {
            return describe(error)
        }
    }

    func loadCast() async {
        guard let client, let script else { return }
        cast = try? await client.cast(script: script)
    }

    var hasUnsavedText: Bool { editorText != savedText }

    /// Reads the script file into the editor, unless the editor holds text not saved yet.
    private func reloadEditorText(force: Bool = false) {
        guard force || !hasUnsavedText else { return }
        let text = script.flatMap { try? Data(contentsOf: $0) }.map { String(decoding: $0, as: UTF8.self) } ?? ""
        savedText = text
        editorText = text
        textProblem = nil
    }

    private func scheduleAutosave() {
        autosaveTask?.cancel()
        autosaveTask = Task {
            try? await Task.sleep(for: .seconds(1.5))
            guard !Task.isCancelled else { return }
            // From here on this task is the save. `saveText` cancels a save that is still
            // waiting; cancelling this one would stop the `write` it is running.
            autosaveTask = nil
            await saveText()
        }
    }

    /// Saves the editor text through the tool, which refuses text that is not a script. Typing
    /// is undone in the editor itself, so a save puts nothing on the undo stack of the window.
    @discardableResult
    func saveText() async -> Bool {
        autosaveTask?.cancel()
        guard let client, let script, hasUnsavedText else { return true }
        let text = editorText
        do {
            try await client.write(script: script, text: text)
            savedText = text
            textProblem = nil
            await loadCast()
            scriptWarnings = (try? await client.warnings(script: script)) ?? []
            return true
        } catch {
            textProblem = describe(error)
            return false
        }
    }

    /// Saves at once and waits for it; for quitting and for opening another script, where an
    /// asynchronous save would come too late.
    func saveTextNow() {
        autosaveTask?.cancel()
        guard let client, let script, hasUnsavedText else { return }
        do {
            try client.writeNow(script: script, text: editorText)
            savedText = editorText
        } catch {
            textProblem = describe(error)
        }
    }

    /// Switches between listening and writing. Leaving the editor saves the text first and lays
    /// the script out again; text the tool refuses keeps the editor open.
    func setMode(_ mode: StudioMode) async {
        guard mode != studioMode else { return }
        if mode == .audio {
            guard await saveText() else { return }
            await refresh(wholeScript: true)
        } else {
            reloadEditorText()
        }
        studioMode = mode
    }

    /// Writes the text, then renders what is missing.
    func saveAndRender() async {
        await setMode(.audio)
        if studioMode == .audio, info != nil { render() }
    }

    /// Gives a speaker a library voice, or with `nil` takes the entry out of the script.
    func setCast(speaker: String, voice: String?) {
        Task {
            guard await saveText() else { return }
            edit(wholeScript: true) { client, script in
                try await client.setCast(script: script, speaker: speaker, voice: voice)
            }
        }
    }

    /// The cover image named in the head of the script, resolved next to the script.
    var coverFile: URL? {
        guard let script, let cover = info?.project.cover else { return nil }
        return URL(fileURLWithPath: cover, relativeTo: script.deletingLastPathComponent()).standardizedFileURL
    }

    /// Names an image as the cover in the head of the script, or with `nil` removes it. An image
    /// in the folder of the script (or below it) is written relative to the script, so the folder
    /// can move.
    func setCover(_ image: URL?) async {
        guard let script, await saveText() else { return }
        let folder = script.deletingLastPathComponent().standardizedFileURL.path + "/"
        let value = image.map { image -> String in
            let path = image.standardizedFileURL.path
            return path.hasPrefix(folder) ? String(path.dropFirst(folder.count)) : path
        }
        await edit(wholeScript: true) { client, script in
            try await client.setHead(script: script, cover: value ?? "")
        }?.value
    }

    /// Sets the narrator in the head of the script; an empty name removes it.
    func setNarrator(_ name: String) async {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard name != (info?.project.narrator ?? ""), await saveText() else { return }
        await edit(wholeScript: true) { client, script in
            try await client.setHead(script: script, narrator: name)
        }?.value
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
        scriptWarnings = info.project.warnings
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
        range = nil
        show(info)
    }

    func previousChapter() { selectChapter(chapterIndex - 1) }
    func nextChapter() { selectChapter(chapterIndex + 1) }

    var hasPreviousChapter: Bool { chapterIndex > 0 }
    var hasNextChapter: Bool { (info?.project.chapters.count ?? 0) > chapterIndex + 1 }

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

    /// The time an item takes in the mix; for a sound mark, the time it is heard.
    func span(of index: Int) -> TimeRange? {
        guard let chapter, chapter.timeline.items.indices.contains(index) else { return nil }
        let item = chapter.timeline.items[index]
        let rate = Double(chapter.timeline.sampleRate)
        var samples = item.samples
        if case .sound(let sound) = item { samples = sound.heard(sampleRate: chapter.timeline.sampleRate) }
        let end = min(Double(item.start + samples) / rate, chapter.timeline.seconds)
        return TimeRange(Double(item.start) / rate, max(end, Double(item.start) / rate))
    }

    // MARK: Range and transport

    /// Selects a stretch of time, or clears the selection with `nil`.
    func selectRange(_ new: TimeRange?) {
        guard let new, let chapter else {
            range = nil
            return
        }
        let clamped = new.clamped(to: chapter.timeline.seconds)
        range = clamped.length > 0.01 ? clamped : nil
    }

    /// Space in an audio editor: pauses, or plays the selected range, or plays on from the cursor.
    func playPause() {
        if player.isPlaying {
            player.pause()
        } else if let range {
            player.play(from: range.start, to: range.end, loop: loops)
        } else {
            player.toggle()
        }
    }

    /// Plays the selected range, or the selected sentence, over and over.
    func playLooped() {
        if range == nil, let selection { range = span(of: selection) }
        guard let range else { return }
        loops = true
        player.play(from: range.start, to: range.end, loop: true)
    }

    func toggleLoop() {
        loops.toggle()
        if loops, range == nil, let selection { range = span(of: selection) }
        if player.isPlaying, let range {
            player.play(from: range.start, to: range.end, loop: loops)
        }
    }

    func stop() { player.stop() }

    func goToStart() {
        player.seek(to: range?.start ?? 0)
        reveal(player.position)
    }

    func goToEnd() {
        player.seek(to: range?.end ?? player.duration)
        reveal(player.position)
    }

    /// Moves the cursor by a number of seconds and keeps playing if it was.
    func nudge(by seconds: Double) {
        let target = max(0, min(player.duration, player.position + seconds))
        if player.isPlaying { player.play(from: target) } else { player.seek(to: target) }
        reveal(target)
    }

    // MARK: Zoom and scrolling

    /// The track tells the model what it shows.
    func trackDidScroll(left: Double, width: Double) {
        trackWidth = width
        let shown = TimeRange(left, left + width / zoom)
        if shown != visible { visible = shown }
    }

    /// Changes the zoom and keeps one moment where it is: the one under the pointer when the
    /// pointer zooms, else the cursor when it is in view, else the middle.
    func setZoom(_ value: Double, keeping anchor: Double? = nil, at x: Double? = nil) {
        let new = Zoom.clamped(value)
        let moment =
            anchor ?? (visible.contains(player.position) ? player.position : visible.start + visible.length / 2)
        let place = x ?? (moment - visible.start) * zoom
        zoom = new
        defaults.set(new, forKey: Preference.zoom)
        requestScroll(left: Zoom.leftEdge(keeping: moment, at: place, zoom: new))
    }

    func zoomIn() { setZoom(zoom * 1.5) }
    func zoomOut() { setZoom(zoom / 1.5) }

    /// Shows the whole chapter.
    func zoomToFit() {
        guard let chapter, trackWidth > 0 else { return }
        zoom = Zoom.fit(seconds: chapter.timeline.seconds, width: trackWidth)
        defaults.set(zoom, forKey: Preference.zoom)
        requestScroll(left: 0)
    }

    /// Shows the selected range, or the selected item, with a little room around it.
    func zoomToSelection() {
        guard let shown = range ?? selection.flatMap(span(of:)), trackWidth > 0 else { return }
        let room = max(0.1, shown.length * 0.05)
        zoom = Zoom.fit(seconds: shown.length + 2 * room, width: trackWidth)
        defaults.set(zoom, forKey: Preference.zoom)
        requestScroll(left: max(0, shown.start - room))
    }

    var canZoomToSelection: Bool { range != nil || selection != nil }

    /// Scrolls so that a moment is in the middle of the track, when it is not in view.
    func reveal(_ seconds: Double) {
        guard !visible.contains(seconds) || visible.length == 0 else { return }
        center(seconds)
    }

    func center(_ seconds: Double) {
        requestScroll(left: max(0, seconds - visible.length / 2))
    }

    private func requestScroll(left: Double) {
        scrollRequest = ScrollRequest(left: left, serial: (scrollRequest?.serial ?? 0) + 1)
    }

    /// Plays one item, with a short run-up when it is a pause.
    func play(item index: Int) {
        guard let chapter, chapter.timeline.items.indices.contains(index) else { return }
        let item = chapter.timeline.items[index]
        guard let span = span(of: index) else { return }
        var (from, to) = (span.start, span.end)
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

    /// Changes a sound mark, by its number as `symsound check` counts.
    func changeSound(_ number: Int, _ change: SoundChange) {
        edit { client, script in try await client.editSound(script: script, sound: number, change: change) }
    }

    /// Puts a new sound mark into the script.
    func addSound(layer: SoundLayer, description: String, before segment: Int?, seconds: Double?, take: Int?) {
        edit(wholeScript: true) { client, script in
            try await client.addSound(
                script: script, layer: layer, description: description, before: segment, seconds: seconds, take: take)
        }
    }

    /// Opens the window for trying a sound: for the selected mark, or for a new one before the
    /// selected sentence.
    func openSoundLab() {
        switch selectedItem {
        case .sound(let sound): soundLab = SoundLabRequest(mark: sound)
        case .segment(let segment): soundLab = SoundLabRequest(before: segment.index)
        default: soundLab = SoundLabRequest()
        }
    }

    /// Makes takes of a sound into a folder of their own and returns them.
    func compose(layer: SoundLayer, description: String, seconds: Double, takes: Int) async throws -> [ComposedTake] {
        guard let client else { throw SymsoundError.failed(L("The symsound command line tool was not found. Set its path in Settings.")) }
        let folder = FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-soundworks-lab-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        do {
            return try await client.compose(
                music: layer == .music, looped: layer.isBed, description: description, seconds: seconds, takes: takes,
                into: folder)
        } catch {
            try? FileManager.default.removeItem(at: folder)
            throw error
        }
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
                    message: L("Sentence %d is recorded again with the next render.", segment), tone: .neutral)
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    /// Sends one change to the script and shows the result. The script as it was goes onto the
    /// undo stack, so ⌘Z takes any edit back.
    @discardableResult
    private func edit(
        wholeScript: Bool = false, _ change: @escaping @Sendable (SymsoundClient, URL) async throws -> Void
    ) -> Task<Void, Never>? {
        guard let client, let script, !isApplying, !isRendering else { return nil }
        isApplying = true
        return Task {
            defer { isApplying = false }
            let before = try? Data(contentsOf: script)
            do {
                try await change(client, script)
                if let before, (try? Data(contentsOf: script)) != before {
                    registerUndo(restoring: before)
                    reloadEditorText()
                }
                await refresh(wholeScript: wholeScript)
                if wholeScript { await loadCast() }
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
            reloadEditorText()
            Task {
                await refresh(wholeScript: true)
                await loadCast()
            }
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
                    case .start(_, let toSynthesise, let sounds):
                        progress = RenderProgress(done: 0, of: toSynthesise, sounds: toSynthesise == 0 && sounds > 0)
                    case .clip(_, let done, let of, _): progress = RenderProgress(done: done, of: of)
                    case .sound(_, let done, let of): progress = RenderProgress(done: done, of: of, sounds: true)
                    case .failed, .soundFailed: failures += 1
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

    static func summary(_ counts: Counts, failures: Int) -> Notice {
        let missingSounds = counts.soundsMissing ?? 0
        if counts.missing > 0, missingSounds > 0 {
            return Notice(
                message: L(
                    "Sentences without audio: %d, sounds without audio: %d. Check Setup in Settings, then render again.",
                    counts.missing, missingSounds),
                tone: .warning)
        }
        if missingSounds > 0 {
            return Notice(
                message: L("Sounds without audio: %d. Check Setup in Settings, then render again.", missingSounds),
                tone: .warning)
        }
        if counts.missing > 0 {
            return Notice(
                message: L("Sentences without audio: %d. Check Setup in Settings, then render again.", counts.missing),
                tone: .warning)
        }
        if failures > 0 {
            return Notice(
                message: L("Rendering finished with %d error(s). Check Setup in Settings, then render again.", failures),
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

    /// Asks where the export goes and writes it with the options of the export sheet: a file,
    /// or a folder when every chapter gets its own file.
    func export() {
        guard let client, let script, let info else { return }
        let options = exportOptions
        let format = options.format.rawValue
        showsExport = false
        let output: URL
        if options.split {
            let panel = NSOpenPanel()
            panel.canChooseFiles = false
            panel.canChooseDirectories = true
            panel.canCreateDirectories = true
            panel.prompt = L("Export Here")
            panel.message = L("Choose a folder for one file per chapter.")
            panel.directoryURL = script.deletingLastPathComponent()
            guard panel.runModal() == .OK, let url = panel.url else { return }
            output = url
        } else {
            let panel = NSSavePanel()
            panel.allowedContentTypes = [.init(filenameExtension: format) ?? .audio]
            var name = info.project.title ?? script.deletingPathExtension().lastPathComponent
            if let chapter = options.chapter, info.project.chapters.indices.contains(chapter) {
                name += " – " + info.project.chapters[chapter].title
            }
            panel.nameFieldStringValue = name + "." + format
            panel.directoryURL = script.deletingLastPathComponent()
            guard panel.runModal() == .OK, let url = panel.url else { return }
            output = url
        }
        isApplying = true
        Task {
            defer { isApplying = false }
            do {
                let notes = try await client.export(script: script, to: output, options: options)
                let done = L("Exported %@.", output.lastPathComponent)
                notice =
                    notes.isEmpty
                    ? Notice(message: done, tone: .positive)
                    : Notice(message: ([done] + notes).joined(separator: " "), tone: .neutral)
            } catch {
                notice = Notice(message: describe(error), tone: .critical)
            }
        }
    }

    // MARK: Import and voices

    /// Makes a script from a document and opens it. Returns what went wrong, if anything.
    func importDocument(
        _ document: URL, voice: String?, expand: Bool, direct: Bool, cast: Bool = false
    ) async -> String? {
        guard let client else { return L("The symsound command line tool was not found. Set its path in Settings.") }
        do {
            let script = try await client.importDocument(document, voice: voice, replace: true)
            var found: CastOutcome?
            if expand || direct || cast {
                found = try await client.prepare(script: script, expand: expand, direct: direct, cast: cast)
            }
            await open(script)
            if let found { notice = Self.castNotice(found) }
            return nil
        } catch {
            return describe(error)
        }
    }

    private var missingTool: String { L("The symsound command line tool was not found. Set its path in Settings.") }

    /// Says which speakers were marked and how many paragraphs with speech stay with the narrator.
    static func castNotice(_ found: CastOutcome) -> Notice {
        let rest = found.unattributed.count
        if found.names.isEmpty {
            return Notice(message: L("No speakers were found in the dialogue."), tone: .neutral)
        }
        let names = found.names.joined(separator: ", ")
        return Notice(
            message: rest == 0
                ? L("Speakers marked: %@.", names)
                : L("Speakers marked: %@. %d paragraphs with speech stay with the narrator.", names, rest),
            tone: .neutral)
    }

    /// A new empty folder for a draft voice in the temporary directory.
    func newDraftFolder() -> URL {
        FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-soundworks-drafts", isDirectory: true)
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
    }

    /// A preview of a designed voice: the tool makes a draft and the app plays its recording.
    func designVoice(_ design: VoiceDesign, sampleText: String?, language: String) async throws -> VoiceDraft {
        guard let client else { throw SymsoundError.failed(missingTool) }
        // Listening back doubles the time of a preview (21 s against 40 s, measured); a voice that
        // does not say its text shows when its sentences are checked.
        return try await client.designVoice(
            design, sampleText: sampleText, language: language, draft: newDraftFolder(), check: false)
    }

    func cloneVoice(recording: URL, refText: String?, language: String) async throws -> VoiceDraft {
        guard let client else { throw SymsoundError.failed(missingTool) }
        return try await client.cloneVoice(recording: recording, refText: refText, language: language, draft: newDraftFolder())
    }

    /// Puts a draft into the library. Returns what went wrong, if anything.
    func saveVoice(name: String, draft: URL, about: String, replace: Bool) async -> String? {
        guard let client else { return missingTool }
        do {
            let about = about.trimmingCharacters(in: .whitespacesAndNewlines)
            try await client.addVoice(name: name, from: draft, about: about.isEmpty ? nil : about, replace: replace)
            await loadVoices()
            return nil
        } catch {
            return describe(error)
        }
    }

    /// Asks where to write a voice file and writes it. Returns the notice to show, or nil when cancelled.
    func exportVoice(_ voice: VoiceEntry) async -> Notice? {
        guard let client else { return Notice(message: missingTool, tone: .critical) }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.symairaVoice]
        panel.nameFieldStringValue = voice.name + ".symvoice"
        panel.message = L("A voice file holds the recording, its transcript and how the voice was made.")
        guard panel.runModal() == .OK, let url = panel.url else { return nil }
        do {
            try await client.exportVoice(name: voice.name, to: url)
            return Notice(message: L("Exported %@.", url.lastPathComponent), tone: .positive)
        } catch {
            return Notice(message: describe(error), tone: .critical)
        }
    }

    /// Asks for a voice file and opens the sheet that names it.
    func chooseVoiceFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.symairaVoice]
        panel.message = L("Choose a voice file (.symvoice).")
        guard panel.runModal() == .OK, let url = panel.url else { return }
        destination = .voices
        voiceSheet = .importing(url)
    }

    func importVoice(_ file: URL, name: String, replace: Bool) async -> String? {
        guard let client else { return missingTool }
        do {
            try await client.importVoice(file, name: name, replace: replace)
            await loadVoices()
            return nil
        } catch {
            return describe(error)
        }
    }

    func removeVoice(_ voice: VoiceEntry) async -> String? {
        guard let client else { return missingTool }
        do {
            try await client.removeVoice(name: voice.name)
            await loadVoices()
            return nil
        } catch {
            return describe(error)
        }
    }

    /// Speaks a text with a draft voice and returns the file.
    func sample(_ text: String, draft: URL, language: String) async throws -> URL {
        guard let client else { throw SymsoundError.failed(missingTool) }
        let output = draft.appendingPathComponent("sample-\(UUID().uuidString).wav")
        try await client.speak(text, voiceFolder: draft, language: language, to: output)
        return output
    }

    /// Speaks a sample with a voice and returns the file.
    func sample(of voice: VoiceEntry) async throws -> URL {
        guard let client else { throw SymsoundError.failed(L("The symsound command line tool was not found. Set its path in Settings.")) }
        let english = voice.language == "en"
        let output = FileManager.default.temporaryDirectory
            .appendingPathComponent("symaira-soundworks-sample-\(voice.name).wav")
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

extension UTType {
    /// A voice file of Symaira Soundworks: a ZIP archive (docs/voice-file.md).
    static let symairaVoice = UTType(filenameExtension: "symvoice", conformingTo: .zip) ?? .zip
}
