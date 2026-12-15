import Foundation
import Testing

@testable import VoiceKit

// The fixtures are the first chapter of examples/demo.voice.md exactly as `symsound render`
// wrote it: timeline.json and mix.pk. They pin what the app reads to what the tool writes.

private func fixture(_ name: String) throws -> Data {
    let url = try #require(Bundle.module.url(forResource: name, withExtension: nil, subdirectory: "Fixtures"))
    return try Data(contentsOf: url)
}

private func timeline() throws -> Timeline {
    try JSONDecoder.symsound.decode(Timeline.self, from: fixture("timeline.json"))
}

@Test func timelineDecodesWhatTheToolWrote() throws {
    let timeline = try timeline()
    #expect(timeline.title == "Prolog")
    #expect(timeline.sampleRate == 48000)
    #expect(timeline.counts.segments == 8)
    #expect(timeline.items.count == 17)

    // Items lie end to end and fill the mix exactly.
    var position = 0
    for item in timeline.items {
        #expect(item.start == position)
        position += item.samples
    }
    #expect(position == timeline.samples)

    guard case .segment(let stressed) = timeline.items[13] else {
        Issue.record("item 13 is not a segment")
        return
    }
    #expect(stressed.text == "„Und zwar heute.“")
    #expect(stressed.style == "leise, besorgt")
    #expect(stressed.voice == "anna")
    #expect(stressed.tokens.map(\.emphasis) == [.none, .none, .strong])
    #expect(stressed.check?.differs == false)
}

@Test func onlyPausesAfterASentenceCanBeChanged() throws {
    let timeline = try timeline()
    // The silence at the start of the chapter follows nothing.
    #expect(timeline.segmentBeforePause(at: 0) == nil)
    // The pause written as [700ms] follows sentence 6.
    guard case .pause(let pause) = timeline.items[12] else {
        Issue.record("item 12 is not a pause")
        return
    }
    #expect(pause.isExplicit)
    #expect(pause.ms == 700)
    #expect(timeline.segmentBeforePause(at: 12)?.index == 6)
    // The silence at the end belongs to the chapter, not to the last sentence.
    #expect(timeline.segmentBeforePause(at: timeline.items.count - 1) == nil)
    // A segment is not a pause.
    #expect(timeline.segmentBeforePause(at: 1) == nil)
}

@Test func aPauseIsDraggedByItsEnd() throws {
    let timeline = try timeline()
    guard case .pause(let set) = timeline.items[12] else { return }
    let end = Double(set.start + set.samples)
    // Within reach of the end of the pause written as [700ms], from either side.
    #expect(timeline.pauseHandle(near: end - 1500, reach: 1700)?.item == 12)
    #expect(timeline.pauseHandle(near: end + 1500, reach: 1700)?.segment == 6)
    #expect(timeline.pauseHandle(near: end, reach: 1700)?.ms == 700)
    // Out of reach, in the middle of a sentence, and at the two ends of the chapter.
    #expect(timeline.pauseHandle(near: end + 20_000, reach: 1700) == nil)
    #expect(timeline.pauseHandle(near: 14_400, reach: 1700) == nil)
    #expect(timeline.pauseHandle(near: Double(timeline.samples), reach: 1700) == nil)

    // 40 points to the right at 140 points per second are 286 ms more.
    #expect(PauseLength.dragged(from: 700, by: 40, pointsPerSecond: 140) == 1000)
    #expect(PauseLength.dragged(from: 700, by: -40, pointsPerSecond: 140) == 400)
    #expect(PauseLength.dragged(from: 200, by: -500, pointsPerSecond: 140) == 0)
}

@Test func findingAndStepping() throws {
    let timeline = try timeline()
    #expect(timeline.item(at: 0) == 0)
    #expect(timeline.item(at: 14_400) == 1)
    #expect(timeline.item(at: 14_399) == 0)
    #expect(timeline.item(at: timeline.samples + 10) == timeline.items.count - 1)
    #expect(timeline.index(ofSegment: 7) == 13)

    #expect(timeline.step(from: nil, forward: true, finder: .pauses) == 12)
    #expect(timeline.step(from: 12, forward: true, finder: .pauses) == nil)
    #expect(timeline.step(from: nil, forward: true, finder: .emphasis) == 13)
    #expect(timeline.step(from: 13, forward: false, finder: .emphasis) == nil)
    #expect(timeline.step(from: nil, forward: true, finder: .review) == nil)
    #expect(timeline.step(from: 3, forward: true, finder: .everything) == 4)
    #expect(timeline.step(from: 0, forward: false, finder: .everything) == nil)
}

@Test func wordsStayInsideTheSpeechOfTheirSentence() throws {
    let timeline = try timeline()
    for case .segment(let segment) in timeline.items {
        let frames = segment.wordFrames()
        #expect(frames.count == segment.tokens.count)
        #expect(frames.first?.start == segment.start + segment.lead)
        #expect(frames.last?.end == segment.start + segment.samples - segment.trail)
        for (a, b) in zip(frames, frames.dropFirst()) {
            // A measured pause can lie between two words.
            #expect(a.end <= b.start)
            #expect(a.start < a.end)
        }
    }
}

@Test func peaksMatchTheMix() throws {
    let timeline = try timeline()
    let peaks = try Peaks(data: fixture("mix.pk"))
    #expect(peaks.sampleRate == timeline.sampleRate)
    #expect(peaks.bucket == timeline.peakBucket)
    #expect(peaks.low.count == (timeline.samples + peaks.bucket - 1) / peaks.bucket)

    // The silence at the start is silent, the first sentence is not.
    let silence = peaks.columns(from: 0, samplesPerColumn: 480, count: 30)
    #expect(silence.allSatisfy { $0 == 0...0 })
    guard case .segment(let first) = timeline.items[1] else { return }
    let speech = peaks.columns(
        from: Double(first.start + first.lead), samplesPerColumn: 480,
        count: (first.samples - first.lead - first.trail) / 480)
    #expect(speech.contains { $0.upperBound > 0.05 })
    #expect(speech.allSatisfy { $0.lowerBound >= -1 && $0.upperBound <= 1 })

    // Columns beyond the end are silent instead of out of range.
    #expect(peaks.columns(from: Double(timeline.samples) + 48_000, samplesPerColumn: 800, count: 3) == [0...0, 0...0, 0...0])
    #expect(throws: Peaks.Failure.notAPeaksFile) { try Peaks(data: Data("RIFF....".utf8)) }
    #expect(throws: Peaks.Failure.self) { try Peaks(data: fixture("mix.pk").prefix(400)) }
}

@Test func renderEventsAsTheToolPrintsThem() throws {
    func event(_ line: String) throws -> RenderEvent {
        try JSONDecoder.symsound.decode(RenderEvent.self, from: Data(line.utf8))
    }
    #expect(
        try event(#"{"chapters":2,"event":"start","segments":13,"to_synthesise":1}"#)
            == .start(segments: 13, toSynthesise: 1, soundsToMake: 0))
    #expect(
        try event(#"{"chapters":1,"event":"start","segments":6,"sounds_to_make":4,"to_synthesise":0}"#)
            == .start(segments: 6, toSynthesise: 0, soundsToMake: 4))
    #expect(
        try event(#"{"description":"door","done":2,"event":"sound","index":2,"of":4,"seconds":4.0,"synth_ms":1000}"#)
            == .sound(index: 2, done: 2, of: 4))
    #expect(try event(#"{"event":"soundfailed","index":1,"message":"engine: gone"}"#) == .soundFailed(index: 1, message: "engine: gone"))
    #expect(
        try event(#"{"attempts":1,"done":1,"event":"clip","index":7,"of":1,"seconds":1.92,"status":"ok","synth_ms":5100,"text":"x"}"#)
            == .clip(index: 7, done: 1, of: 1, status: .ok))
    #expect(try event(#"{"event":"failed","index":3,"message":"engine: gone"}"#) == .failed(index: 3, message: "engine: gone"))
    #expect(try event(#"{"event":"chapter","index":0,"mix":"a/mix.wav","seconds":27.1,"title":"Prolog"}"#) == .chapter(index: 0))
    #expect(try event(#"{"result":"error","error":"voice 'x' is not in the library"}"#) == .error("voice 'x' is not in the library"))

    let failure = SymsoundClient.failure(
        stdout: Data(#"{"error":"there is no segment 99 (the script has 13)","result":"error"}"#.utf8), stderr: "", code: 1)
    #expect(failure == .failed("there is no segment 99 (the script has 13)"))
    #expect(SymsoundClient.failure(stdout: Data(), stderr: "", code: 2) == .failed("symsound stopped with exit code 2"))
}

@Test func lengthsAndTimes() {
    #expect(PauseLength.text(ms: 200) == "200 ms")
    #expect(PauseLength.text(ms: 1000) == "1 s")
    #expect(PauseLength.text(ms: 1500) == "1.5 s")
    #expect(PauseLength.argument(ms: 650) == "650ms")
    #expect(PauseLength.snapped(ms: 224) == 200)
    #expect(PauseLength.snapped(ms: 1149) == 1100)
    #expect(PauseLength.snapped(ms: -80) == 0)
    #expect(Clock.text(seconds: 65) == "1:05")
    #expect(Clock.text(seconds: 65.34, tenths: true) == "1:05.3")
    #expect(Clock.text(seconds: 3725) == "1:02:05")
}

// sounds-timeline.json: a chapter with music, an effect the speech waits for, ambience, an effect
// under the next sentence and the end of the music, exactly as `symsound render` wrote it for a
// script with `[music: …]`, `[sfx: …]`, `[ambience: …]`, `[sfx: … ~]` and `[music: stop]`.

private func soundTimeline() throws -> Timeline {
    try JSONDecoder.symsound.decode(Timeline.self, from: fixture("sounds-timeline.json"))
}

@Test func soundMarksDecodeWhatTheToolWrote() throws {
    let timeline = try soundTimeline()
    #expect(timeline.soundMix == "full.wav")
    #expect(timeline.counts.sounds == 4)
    #expect(timeline.counts.soundsMissing == nil)
    let sounds = timeline.sounds.map(\.sound)
    #expect(sounds.map(\.layer) == [.music, .sfx, .ambience, .sfx, .music])
    #expect(sounds.map(\.stop) == [false, false, false, false, true])
    #expect(sounds[3].under)
    #expect(sounds[0].description.hasPrefix("calm medieval lute"))

    // A bed is heard until the mark that ends it; the ambience runs to the end of the chapter.
    #expect(sounds[0].start + sounds[0].heard(sampleRate: 48000) == sounds[4].start)
    #expect(sounds[2].start + sounds[2].heard(sampleRate: 48000) == timeline.samples)
    // An effect under speech takes no time of the speech, but is heard.
    #expect(sounds[3].samples == 0)
    #expect(sounds[3].heard(sampleRate: 48000) > 48000)
    #expect(sounds[4].heard(sampleRate: 48000) == 0)

    // Sentences, pauses and effects the speech waits for lie end to end and fill the speech mix.
    var position = 0
    for item in timeline.items {
        #expect(item.start == position)
        if case .sound(let sound) = item, sound.layer.isBed || sound.under { continue }
        position += item.samples
    }
    #expect(position == timeline.samples)
}

@Test func soundLaneFindsMarksAndTheTrackDoesNot() throws {
    let timeline = try soundTimeline()
    let sounds = timeline.sounds
    let effect = sounds[1]
    // A click in the track lands on a sentence or a pause, never on a mark sharing its start.
    for sample in [0, effect.sound.start, sounds[2].sound.start, timeline.samples] {
        let index = try #require(timeline.item(at: sample))
        if case .sound = timeline.items[index] { Issue.record("track found a sound mark at \(sample)") }
    }
    // In the lane, each row finds its own mark.
    let middleOfEffect = effect.sound.start + effect.sound.samples / 2
    #expect(timeline.sound(at: middleOfEffect, layer: .sfx, reach: 100) == effect.index)
    #expect(timeline.sound(at: middleOfEffect, layer: .music, reach: 100) == sounds[0].index)
    #expect(timeline.sound(at: middleOfEffect, layer: .ambience, reach: 100) == nil)
    // Where the music is still heard, the bed is meant; just after it ends, the mark that ends it.
    #expect(timeline.sound(at: sounds[4].sound.start - 50, layer: .music, reach: 100) == sounds[0].index)
    #expect(timeline.sound(at: sounds[4].sound.start + 50, layer: .music, reach: 100) == sounds[4].index)
    #expect(Finder.review.matches(.sound(effect.sound)) == false)
    #expect(Finder.everything.matches(.sound(effect.sound)))
}

@Test func soundChangesBecomeArguments() {
    #expect(SoundChange(description: "rain", take: 3).arguments == ["--description", "rain", "--take", "3"])
    #expect(SoundChange(seconds: 4, gainDb: -6).arguments == ["--seconds", "4s", "--level", "-6dB"])
    #expect(SoundChange(seconds: 2.5, gainDb: 6).arguments == ["--seconds", "2.5s", "--level", "+6dB"])
    #expect(SoundChange(seconds: 0, gainDb: 0, take: 1).arguments == ["--seconds", "default", "--level", "default", "--take", "default"])
    #expect(SoundChange(under: true).arguments == ["--under"])
    #expect(SoundChange(under: false).arguments == ["--wait"])
    #expect(SoundChange(description: "x", remove: true).arguments == ["--remove"])
}

// voices.json, voices-cloned.json, voice-design-draft.json and voice-clone-draft.json are what
// `symsound voice list`, `voice design` and `voice clone` printed on 24 November 2026 and
// 15 December 2026 with VoxCPM2.

private struct VoiceList: Decodable { var voices: [VoiceEntry] }

@Test func aClonedVoiceComesBackWithItsKind() throws {
    let voices = try JSONDecoder.symsound.decode(VoiceList.self, from: fixture("voices-cloned.json")).voices
    let voice = try #require(voices.first { $0.name == "anna" })
    #expect(voice.kind == "cloned")
    #expect(voice.description == "voxcpm2, reference with transcript")
    #expect(voice.about == "Teststimme")
    #expect(voice.language == "de")
    #expect(voice.design == nil)
}

@Test func aDesignedVoiceComesBackWithItsTraits() throws {
    let voices = try JSONDecoder.symsound.decode(VoiceList.self, from: fixture("voices.json")).voices
    let voice = try #require(voices.first { $0.name == "erzaehlerin" })
    #expect(voice.kind == "designed")
    #expect(voice.about == "Gute-Nacht-Geschichten")
    #expect(voice.refText?.hasPrefix("Der Morgen begann still.") == true)
    let design = try #require(voice.designed)
    #expect(design.gender == "female")
    #expect(design.age == "middle")
    #expect(design.pitch == -1)
    #expect(design.warmth == 2)
    #expect(design.texture == 0)
    #expect(design.variant == 2)
    #expect(design.strength == 2)
    #expect(design.describe == "Reads like a bedtime story.")
}

@Test func theTraitsGoBackToTheToolAsTheyCame() throws {
    var design = VoiceDesign()
    #expect(!design.describesAnything)
    design.gender = "male"
    design.pitch = -2
    design.pace = 1
    design.describe = " -rauchig "
    design.variant = 3
    #expect(design.describesAnything)
    #expect(design.arguments == [
        "--gender", "male", "--pitch=-2", "--pace=1",
        "--variant", "3", "--strength", "2.00", "--steps", "10", "--", "-rauchig",
    ])
}

@Test func filterTraitsNeedSomethingToReadAndGoBackInOrder() throws {
    var design = VoiceDesign()
    design.brightness = -1
    #expect(!design.describesAnything)
    design.presence = 2
    #expect(design.describesAnything)
    #expect(design.arguments == [
        "--brightness=-1", "--presence=2", "--variant", "1", "--strength", "2.00", "--steps", "10",
    ])
    let stored = try JSONDecoder.symsound.decode(
        VoiceDesign.self, from: Data(#"{"fullness": 2, "edge": -2, "variant": 1}"#.utf8))
    #expect(stored.fullness == 2)
    #expect(stored.edge == -2)
    #expect(stored.brightness == 0)
}

@Test func draftsOfBothKindsAreRead() throws {
    let designed = try JSONDecoder.symsound.decode(VoiceDraft.self, from: fixture("voice-design-draft.json"))
    #expect(designed.description?.hasPrefix("A middle-aged woman, deep voice") == true)
    #expect(designed.seed == 20_261_113)
    #expect(designed.seconds == 12.16)
    #expect(designed.notes.isEmpty)

    let cloned = try JSONDecoder.symsound.decode(VoiceDraft.self, from: fixture("voice-clone-draft.json"))
    #expect(cloned.description == nil)
    #expect(cloned.seed == nil)
    #expect(cloned.refText == "Guten Abend, heute erzähle ich dir eine Geschichte.")
    #expect(cloned.notes.count == 1)
}
