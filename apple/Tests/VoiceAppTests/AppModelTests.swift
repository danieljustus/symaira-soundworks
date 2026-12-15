import Foundation
import Testing

@testable import VoiceApp
@testable import VoiceKit

/// A stand-in for `symsound` that answers the commands the app sends: `layout` with a prepared
/// answer, `edit pause` by writing the length into the script, `write` by copying the text
/// (refusing text with BAD in it), `cast` with one speaker who has no voice yet, `edit head` by noting its arguments, `import`
/// with the script, `prepare` with what a cast pass found, `voice add` by noting its arguments and `voice import` by
/// refusing the file. It lets the state of the app be
/// tested without a voice model.
private struct Stage {
    let dir: URL
    let script: URL
    let scratch = ScratchDefaults("symaira-soundworks-tests")
    var defaults: UserDefaults { scratch.defaults }
    let original = "Eins. Zwei.\n"

    init() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("symaira-soundworks-\(UUID().uuidString)")
        script = dir.appendingPathComponent("book.voice.md")
        let chapter = dir.appendingPathComponent("book.symsound/chapters/001")
        let second = dir.appendingPathComponent("book.symsound/chapters/002")
        try FileManager.default.createDirectory(at: chapter, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: second, withIntermediateDirectories: true)
        try original.write(to: script, atomically: true, encoding: .utf8)

        let counts = #"{"segments":1,"ok":1,"review":0,"bad":0,"missing":0}"#
        try """
        {"schema":1,"sample_rate":48000,"chapter":0,"title":"Eins","samples":57600,"seconds":1.2,
         "mix":"mix.wav","peaks":"mix.pk","peak_bucket":480,"counts":\(counts),"items":[
          {"type":"segment","start":0,"samples":48000,"status":"ok","index":1,"kind":"text","key":"a",
           "base_key":"a","take":0,"voice":"yan","language":"de","text":"Eins.","spoken":"Eins.",
           "tokens":[{"text":"Eins.","word":{"start":0,"end":4},"emphasis":"none"}],
           "span":{"start":0,"end":5},"paragraph":1,"lead":0,"trail":0},
          {"type":"pause","start":48000,"samples":9600,"ms":200,"kind":"sentence","anchor":5}]}
        """.write(to: chapter.appendingPathComponent("timeline.json"), atomically: true, encoding: .utf8)
        var peaks = Data("SVPK".utf8)
        for value in [UInt32(1), 48000, 480, 0] { withUnsafeBytes(of: value.littleEndian) { peaks.append(contentsOf: $0) } }
        try peaks.write(to: chapter.appendingPathComponent("mix.pk"))
        try peaks.write(to: second.appendingPathComponent("mix.pk"))
        try """
        {"schema":1,"sample_rate":48000,"chapter":1,"title":"Zwei","samples":48000,"seconds":1.0,
         "mix":"mix.wav","peaks":"mix.pk","peak_bucket":480,"counts":\(counts),"items":[
          {"type":"segment","start":0,"samples":48000,"status":"ok","index":2,"kind":"text","key":"b",
           "base_key":"b","take":0,"voice":"yan","language":"de","text":"Zwei.","spoken":"Zwei.",
           "tokens":[{"text":"Zwei.","word":{"start":6,"end":10},"emphasis":"none"}],
           "span":{"start":6,"end":11},"paragraph":2,"lead":0,"trail":0}]}
        """.write(to: second.appendingPathComponent("timeline.json"), atomically: true, encoding: .utf8)

        try """
        {"result":"layout","render":{"script":"\(script.path)","workspace":"\(dir.path)/book.symsound",
         "project":{"schema":1,"title":"Buch","language":"de","seconds":1.2,"counts":\(counts),
          "chapters":[{"index":0,"title":"Eins","dir":"chapters/001","samples":57600,"seconds":1.2,"counts":\(counts)},
           {"index":1,"title":"Zwei","dir":"chapters/002","samples":48000,"seconds":1.0,"counts":\(counts)}],
          "voices":[{"key":"yan","description":"test"}],"warnings":[]}}}
        """.replacingOccurrences(of: "\n", with: " ")
            .write(to: dir.appendingPathComponent("layout.json"), atomically: true, encoding: .utf8)

        let tool = dir.appendingPathComponent("symsound")
        try """
        #!/bin/bash
        here="$(cd "$(dirname "$0")" && pwd)"
        shift
        case "$1" in
          layout) cat "$here/layout.json" ;;
          edit) if [ "$2" = head ]; then echo "$@" > "$here/edit-head.txt"; fi
                printf '[%s]' "$7" >> "$3"; echo '{"result":"edited","changed":true,"script":"x"}' ;;
          import) echo '{"result":"imported","script":"'"$here"'/book.voice.md"}' ;;
          prepare) echo '{"result":"prepared","script":"x","passes":[{"pass":"cast","paragraphs":3,"changed":2,"rejected":[],"names":["anna","holmes"],"unattributed":[7]}]}' ;;
          write) if grep -q BAD "$4"; then echo '{"result":"error","error":"not a script"}'; exit 1; fi
                 cp "$4" "$2"; echo '{"result":"edited","changed":true,"script":"x"}' ;;
          cast) echo '{"result":"cast","script":"x","default":"yan","library":["mira","yan"],"speakers":[{"name":"anna","voice":null,"source":"missing","ready":false}]}' ;;
          doctor) cat "$here/doctor.json" 2>/dev/null || echo '{"result":"doctor","ok":true,"findings":[]}' ;;
          check) cat "$here/check.json" 2>/dev/null || echo '{"result":"check","warnings":[]}' ;;
          voice) case "$2" in
                   add) echo "$@" > "$here/voice-add.txt"
                        echo '{"result":"voice_added","name":"anna","dir":"x","seconds":1,"ref_text":"x","notes":[]}' ;;
                   import) echo '{"result":"error","error":"voice file: the recording does not match its checksum"}'; exit 1 ;;
                   *) echo '{"result":"voices","dir":"x","voices":[]}' ;;
                 esac ;;
          *) echo "{\\"result\\":\\"error\\",\\"error\\":\\"unexpected $1\\"}"; exit 1 ;;
        esac
        """.write(to: tool, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)

        defaults.set(tool.path, forKey: Preference.toolPath)
        defaults.set(script.path, forKey: Preference.lastScript)
    }

    var text: String { (try? String(contentsOf: script, encoding: .utf8)) ?? "" }

    func remove() {
        try? FileManager.default.removeItem(at: dir)
        scratch.remove()
    }
}

/// Defaults of one test in a file of the temporary folder. A suite with a plain name leaves a plist
/// in ~/Library/Preferences for every test, and `removePersistentDomain` only empties that file;
/// a suite named by an absolute path keeps its plist at that path.
struct ScratchDefaults {
    let defaults: UserDefaults
    private let file: URL

    init(_ name: String) {
        let path = FileManager.default.temporaryDirectory.appendingPathComponent("\(name)-\(UUID().uuidString)").path
        defaults = UserDefaults(suiteName: path)!
        file = URL(fileURLWithPath: path + ".plist")
    }

    func remove() {
        try? FileManager.default.removeItem(at: file)
    }
}

/// Waits until something the app does in the background has happened.
@MainActor
private func eventually(_ what: String, _ condition: () -> Bool) async throws {
    for _ in 0..<400 {
        if condition() { return }
        try await Task.sleep(for: .milliseconds(25))
    }
    Issue.record("never happened: \(what)")
    throw CancellationError()
}

@MainActor
@Test func anEditReachesTheScriptAndCanBeUndoneAndRedone() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    let undo = UndoManager()
    undo.groupsByEvent = false
    model.undoManager = undo

    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }
    #expect(model.info?.project.title == "Buch")
    #expect(model.chapter?.timeline.items.count == 2)

    model.select(1)
    guard case .pause(let pause) = model.selectedItem else {
        Issue.record("the second item is the pause")
        return
    }
    #expect(pause.ms == 200)

    model.setPause(afterSegment: 1, ms: 900)
    try await eventually("the edit is written") { !model.isApplying && stage.text != stage.original }
    #expect(stage.text == stage.original + "[900ms]")
    #expect(model.notice == nil)
    #expect(undo.canUndo)

    undo.undo()
    #expect(stage.text == stage.original)
    #expect(undo.canRedo)
    #expect(!undo.canUndo)

    undo.redo()
    #expect(stage.text == stage.original + "[900ms]")
    #expect(undo.canUndo)
}

@MainActor
@Test func anotherChapterIsReadFromItsOwnFiles() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }
    #expect(model.chapter?.timeline.title == "Eins")
    model.select(1)

    model.selectChapter(1)
    #expect(model.chapterIndex == 1)
    #expect(model.chapter?.timeline.title == "Zwei")
    #expect(model.chapter?.timeline.items.count == 1)
    // A selection belongs to its chapter.
    #expect(model.selection == nil)

    // A chapter that does not exist changes nothing.
    model.selectChapter(7)
    #expect(model.chapterIndex == 1)
    #expect(model.chapter?.timeline.title == "Zwei")
}

@MainActor
@Test func aToolThatRefusesIsReportedInWords() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }

    // The stand-in knows no `retake`.
    model.retake(segment: 1)
    try await eventually("the refusal is shown") { model.notice != nil }
    #expect(model.notice == Notice(message: "unexpected retake", tone: .critical))
    #expect(stage.text == stage.original)
}

@MainActor
@Test func withoutTheToolNothingPretendsToWork() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-tests")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    defaults.set("/nonexistent/symsound", forKey: Preference.toolPath)
    let model = AppModel(defaults: defaults)
    model.start()
    await model.loadVoices()
    if model.client == nil {
        // No tool on this machine either: the page says so instead of showing an empty list.
        guard case .failed = model.voices else {
            Issue.record("voices should have failed")
            return
        }
    } else {
        // An installed symsound was found in the usual places; the bad path was passed over.
        #expect(model.client?.executable.path != "/nonexistent/symsound")
    }
}

@MainActor
@Test func aRangeIsSelectedZoomedToAndForgottenWithItsChapter() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }

    // A range is kept inside the chapter (1.2 s) and is never empty.
    model.selectRange(TimeRange(0.9, 5))
    #expect(model.range == TimeRange(0.9, 1.2))
    model.selectRange(TimeRange(0.5, 0.5))
    #expect(model.range == nil)

    // The track reports 300 points; the whole chapter then takes 250 points per second.
    model.trackDidScroll(left: 0, width: 300)
    model.zoomToFit()
    #expect(model.zoom == 250)
    #expect(model.scrollRequest?.left == 0)

    // Zoom to a range: 0.4 s with 0.1 s of room on each side fill the track.
    model.selectRange(TimeRange(0.2, 0.6))
    model.zoomToSelection()
    #expect(abs(model.zoom - 500) < 0.001)
    #expect(abs((model.scrollRequest?.left ?? -1) - 0.1) < 0.001)
    // The zoom is remembered for the next start.
    #expect(abs(stage.defaults.double(forKey: Preference.zoom) - 500) < 0.001)

    // Looping without a range takes the selected sentence.
    model.selectRange(nil)
    model.select(0)
    model.toggleLoop()
    #expect(model.loops)
    #expect(model.range == TimeRange(0, 1))

    model.selectChapter(1)
    #expect(model.range == nil)
}

@MainActor
@Test func theTextViewSavesThroughTheToolAndKeepsWhatItRefuses() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }

    await model.setMode(.text)
    #expect(model.studioMode == .text)
    #expect(model.editorText == stage.original)
    #expect(!model.hasUnsavedText)

    model.editorText = "@anna: Hallo.\n"
    #expect(model.hasUnsavedText)
    #expect(await model.saveText())
    #expect(stage.text == "@anna: Hallo.\n")
    #expect(!model.hasUnsavedText)
    #expect(model.cast?.speakers.first?.name == "anna")
    #expect(model.cast?.speakers.first?.ready == false)

    // Text the tool refuses stays in the editor, the file keeps the last good text, and the
    // editor does not close over it.
    model.editorText = "BAD"
    #expect(await model.saveText() == false)
    #expect(model.textProblem == "not a script")
    #expect(stage.text == "@anna: Hallo.\n")
    await model.setMode(.audio)
    #expect(model.studioMode == .text)
    #expect(model.editorText == "BAD")

    model.editorText = "Gut.\n"
    await model.setMode(.audio)
    #expect(model.studioMode == .audio)
    #expect(stage.text == "Gut.\n")
    #expect(model.textProblem == nil)

    // Giving a speaker a voice goes through `edit cast` (the stand-in appends the voice), and the
    // editor shows the changed file.
    await model.setMode(.text)
    model.setCast(speaker: "anna", voice: "mira")
    try await eventually("the voice is written") { !model.isApplying && stage.text == "Gut.\n[mira]" }
    #expect(model.editorText == "Gut.\n[mira]")
    #expect(!model.hasUnsavedText)
}

@MainActor
@Test func aSoundMarkIsChangedThroughTheToolAndTheLabKnowsWhereANewOneGoes() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }

    // A new sound goes before the selected sentence.
    model.select(0)
    model.openSoundLab()
    #expect(model.soundLab?.mark == nil)
    #expect(model.soundLab?.before == 1)
    model.soundLab = nil

    // `edit sound <script> --sound 1 --take 2`: the stand-in appends the take.
    model.changeSound(1, SoundChange(take: 2))
    try await eventually("the change is written") { !model.isApplying && stage.text != stage.original }
    #expect(stage.text == stage.original + "[2]")
    #expect(model.notice == nil)
}

@MainActor
@Test func aChosenDraftGoesIntoTheLibraryAndARefusedFileIsSaidInWords() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }

    // Designing a voice again replaces it; the purpose goes along without its blanks.
    let draft = stage.dir.appendingPathComponent("draft")
    #expect(await model.saveVoice(name: "anna", draft: draft, about: "  Erzählerin ", replace: true) == nil)
    let noted = try String(contentsOf: stage.dir.appendingPathComponent("voice-add.txt"), encoding: .utf8)
    #expect(noted == "voice add anna --from \(draft.path) --about Erzählerin --force\n")
    guard case .loaded = model.voices else {
        Issue.record("the library is read again after saving")
        return
    }

    let refused = await model.importVoice(stage.dir.appendingPathComponent("x.symvoice"), name: "anna", replace: false)
    #expect(refused == "voice file: the recording does not match its checksum")
}

@MainActor
@Test func coverAndNarratorGoIntoTheHeadAndCastingSaysWhatItFound() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }
    let noted = stage.dir.appendingPathComponent("edit-head.txt")
    func sent() -> String? { try? String(contentsOf: noted, encoding: .utf8) }

    // An image in the folder of the script is named relative to it, so the folder can move.
    let image = stage.dir.appendingPathComponent("bilder/umschlag.png")
    try FileManager.default.createDirectory(at: image.deletingLastPathComponent(), withIntermediateDirectories: true)
    try Data([0x89, 0x50]).write(to: image)
    await model.setCover(image)
    #expect(sent() == "edit head \(stage.script.path) --cover bilder/umschlag.png\n")
    // One elsewhere keeps its full path; removing sends an empty value.
    await model.setCover(URL(fileURLWithPath: "/Users/someone/cover.jpg"))
    #expect(sent() == "edit head \(stage.script.path) --cover /Users/someone/cover.jpg\n")
    await model.setCover(nil)
    #expect(sent() == "edit head \(stage.script.path) --cover \n")

    await model.setNarrator("  Daniel Justus ")
    #expect(sent() == "edit head \(stage.script.path) --narrator Daniel Justus\n")
    // A narrator the script already has is not written again.
    try FileManager.default.removeItem(at: noted)
    await model.setNarrator("")
    #expect(sent() == nil)
    #expect(model.notice == nil)

    let problem = await model.importDocument(
        stage.dir.appendingPathComponent("buch.txt"), voice: nil, expand: false, direct: false, cast: true)
    #expect(problem == nil)
    #expect(
        model.notice
            == Notice(
                message: L("Speakers marked: %@. %d paragraphs with speech stay with the narrator.", "anna, holmes", 1),
                tone: .neutral))
}

@MainActor
@Test func setupCheckFailureIsReportedAndCanBeRetried() async throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("symaira-soundworks-doctor-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }

    let flag = dir.appendingPathComponent("ok")
    let tool = dir.appendingPathComponent("symsound")
    try """
    #!/bin/bash
    shift
    case "$1" in
      doctor)
        if [ -f "\(flag.path)" ]; then
          echo '{"result":"doctor","ok":true,"findings":[{"name":"config","state":"ok","detail":"ok"}]}'
        else
          echo 'not-json'
          exit 1
        fi ;;
      voice) echo '{"result":"voices","dir":"x","voices":[]}' ;;
      *) echo '{"result":"error","error":"unexpected"}'; exit 1 ;;
    esac
    """.write(to: tool, atomically: true, encoding: .utf8)
    try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)

    let scratch = ScratchDefaults("symaira-soundworks-tests")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    defaults.set(tool.path, forKey: Preference.toolPath)
    let model = AppModel(defaults: defaults)
    model.start()
    try await eventually("doctor failure is surfaced instead of hanging") {
        if case .failed = model.doctorState { true } else { false }
    }
    #expect(model.doctor == nil)

    try Data().write(to: flag)
    await model.refreshDoctor()
    #expect(model.doctor?.ok == true)
    #expect(model.doctor?.findings.count == 1)
}

@MainActor
@Test func renderSummaryAndSubtitleReportUnmadeSoundsAndErrorsTruthfully() {
    let both = Counts(segments: 4, ok: 2, review: 0, bad: 0, missing: 2, sounds: 2, soundsMissing: 1)
    #expect(
        AppModel.summary(both, failures: 0)
            == Notice(
                message: L(
                    "Sentences without audio: %d, sounds without audio: %d. Check Setup in Settings, then render again.",
                    2, 1),
                tone: .warning))

    let onlyFailures = Counts(segments: 4, ok: 4, review: 0, bad: 0, missing: 0, sounds: 1, soundsMissing: 0)
    #expect(
        AppModel.summary(onlyFailures, failures: 2)
            == Notice(
                message: L("Rendering finished with %d error(s). Check Setup in Settings, then render again.", 2),
                tone: .warning))

    let project = Project(
        title: "Test", author: nil, cover: nil, narrator: nil, language: "de", seconds: 12,
        counts: Counts(segments: 3, ok: 3, review: 0, bad: 0, missing: 0, sounds: 2, soundsMissing: 2),
        chapters: [
            ChapterInfo(
                index: 0, title: "Eins", dir: "chapters/001", samples: 576_000, seconds: 12,
                counts: Counts(segments: 3, ok: 3, review: 0, bad: 0, missing: 0, sounds: 2, soundsMissing: 2))
        ],
        voices: [], warnings: [])
    #expect(StudioPage.subtitle(for: project).contains(L("%d sounds not made", 2)))
}

@Test func inspectorValidationEnforcesRealBoundsAndLabCleanupRemovesTempDirs() throws {
    #expect(PauseValidation.parse("0") == 0)
    #expect(PauseValidation.parse(" 600 ") == 600)
    #expect(PauseValidation.parse("60000") == 60_000)
    #expect(PauseValidation.parse("-1") == nil)
    #expect(PauseValidation.parse("60001") == nil)
    #expect(PauseValidation.parse("abc") == nil)

    #expect(SoundLengthValidation.parse("0.5", isBed: false) == 0.5)
    #expect(SoundLengthValidation.parse("2,5", isBed: false) == 2.5)
    #expect(SoundLengthValidation.parse("384", isBed: false) == 384)
    #expect(SoundLengthValidation.parse("385", isBed: false) == nil)
    #expect(SoundLengthValidation.parse("382", isBed: true) == 382)
    #expect(SoundLengthValidation.parse("383", isBed: true) == nil)
    #expect(SoundLengthValidation.parse("0.4", isBed: false) == nil)
    #expect(SoundLengthValidation.parse("-2", isBed: false) == nil)

    let labDir = FileManager.default.temporaryDirectory
        .appendingPathComponent("symaira-soundworks-lab-test-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: labDir, withIntermediateDirectories: true)
    let wav = labDir.appendingPathComponent("take-1.wav")
    try Data([0, 1]).write(to: wav)
    SoundLengthValidation.removeLabFolders(for: [ComposedTake(path: wav.path, take: 1, seconds: 3)])
    #expect(!FileManager.default.fileExists(atPath: labDir.path))
}

@MainActor
@Test func notesOnTheScriptReachTheModelAfterOpeningAndAfterASave() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let layout = stage.dir.appendingPathComponent("layout.json")
    let warnings = #"[{"line":10,"message":"a sound mark goes on a line of its own; this one is left out"},{"line":0,"message":"voice 'yan' does not understand audio tags: 1 tag(s) are left out"}]"#
    try String(contentsOf: layout, encoding: .utf8)
        .replacingOccurrences(of: #""warnings":[]"#, with: #""warnings":\#(warnings)"#)
        .write(to: layout, atomically: true, encoding: .utf8)
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }
    #expect(model.scriptWarnings.map(\.line) == [10, 0])
    #expect(ScriptNotes.title(count: model.scriptWarnings.count) == L("%d notes on this script", 2))
    #expect(ScriptNotes.text(model.scriptWarnings[0]) == L("Line %d: %@", 10, "a sound mark goes on a line of its own; this one is left out"))
    #expect(ScriptNotes.text(model.scriptWarnings[1]).hasPrefix("voice 'yan'"))

    // A save in the text view asks `check` again; the note about the speaker comes from there.
    try #"{"result":"check","warnings":[{"line":3,"message":"speaker @anna without text"}]}"#
        .write(to: stage.dir.appendingPathComponent("check.json"), atomically: true, encoding: .utf8)
    await model.setMode(.text)
    model.editorText = "@anna:\n\nGut.\n"
    #expect(await model.saveText())
    #expect(model.scriptWarnings.map(\.message) == ["speaker @anna without text"])
}

@MainActor
@Test func anEmptyVoiceLibraryIsNotReady() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    try #"""
    {"result":"doctor","ok":true,"ready":false,"findings":[{"name":"voices","state":"warn","detail":"the voice library is empty","optional":false},{"name":"llm","state":"warn","detail":"ollama, model: none","optional":true}]}
    """#.write(to: stage.dir.appendingPathComponent("doctor.json"), atomically: true, encoding: .utf8)
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("setup and voices are read") {
        if case .loaded = model.voices, model.doctor != nil { true } else { false }
    }
    // The stand-in's library is empty.
    #expect(model.hasNoVoices)
    #expect(model.setupStatus.text == L("No voices yet"))
    #expect(model.setupStatus.tone == .warning)
    let findings = model.doctor?.findings ?? []
    #expect(findings.map(SettingsView.label) == [L("Needs Attention"), L("Optional")])
    #expect(findings.map(SettingsView.tone) == [.warning, .neutral])
    // An older tool does not say what is optional: its warnings stay "Optional".
    let old = DoctorFinding(name: "voices", state: "warn", detail: "x", hint: nil, optional: nil)
    #expect(SettingsView.label(old) == L("Optional"))
}

@Test func setupRowsUseLocalisedTitlesAndOfferAppActions() {
    #expect(SettingsView.title("config") == L("Configuration"))
    #expect(SettingsView.title("engine") == L("Voice Worker"))
    #expect(SettingsView.title("model: voice") == L("Voice Model"))
    #expect(SettingsView.title("model: listener") == L("Listener"))
    #expect(SettingsView.title("model: aligner") == L("Aligner"))
    #expect(SettingsView.title("model: sound") == L("Sound Model"))
    #expect(SettingsView.title("tool") == L("Audio Tool"))
    #expect(SettingsView.title("voices") == L("Voices"))
    #expect(SettingsView.title("provider") == L("Provider"))
    #expect(SettingsView.title("llm") == L("Language Model"))
    // A name the app does not know stays as the tool wrote it.
    #expect(SettingsView.title("mystery") == "mystery")

    let empty = DoctorFinding(
        name: "voices", state: "warn", detail: "the voice library is empty",
        hint: "symsound voice add <name> --ref recording.wav", optional: false)
    #expect(SettingsView.showsOpenVoices(empty))
    #expect(SettingsView.hint(empty) == nil)
    let ready = DoctorFinding(name: "voices", state: "ok", detail: "1 (anna), default: anna", hint: nil, optional: false)
    #expect(!SettingsView.showsOpenVoices(ready))
    let noDefault = DoctorFinding(
        name: "voices", state: "warn", detail: "2 (anna, lukas), default: none",
        hint: "set [defaults] voice in the configuration to speak without --voice", optional: false)
    #expect(!SettingsView.showsOpenVoices(noDefault))
    #expect(SettingsView.hint(noDefault) == noDefault.hint)
    let config = DoctorFinding(name: "config", state: "fail", detail: "bad", hint: "fix or remove the file", optional: false)
    #expect(!SettingsView.showsOpenVoices(config))
    #expect(SettingsView.hint(config) == "fix or remove the file")
}

@Test func voiceCardsNameHowTheVoiceWasMade() {
    #expect(VoiceText.line("designed") == L("Generated from a description"))
    #expect(VoiceText.line("cloned") == L("Cloned from a recording"))
    #expect(VoiceText.line("cloud") == L("Provided by a cloud service"))
    #expect(VoiceText.line("other") == nil)
    #expect(VoiceText.line(nil) == nil)
}

@MainActor
@Test func typingIsSavedOnItsOwnWithoutReportingAFailure() async throws {
    let stage = try Stage()
    defer { stage.remove() }
    let model = AppModel(defaults: stage.defaults)
    model.start()
    try await eventually("the chapter is shown") { model.chapter != nil }
    await model.setMode(.text)

    // No button: the editor saves 1.5 s after typing stops, through the same `write`.
    model.editorText = "Getippt.\n"
    try await eventually("the typed text is saved") { !model.hasUnsavedText || model.textProblem != nil }
    #expect(model.textProblem == nil)
    #expect(stage.text == "Getippt.\n")
}
