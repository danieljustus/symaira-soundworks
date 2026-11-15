import Foundation
import Testing

@testable import VoiceKit

// The fixtures are the first chapter of examples/demo.voice.md exactly as `symvoice render`
// wrote it: timeline.json and mix.pk. They pin what the app reads to what the tool writes.

private func fixture(_ name: String) throws -> Data {
    let url = try #require(Bundle.module.url(forResource: name, withExtension: nil, subdirectory: "Fixtures"))
    return try Data(contentsOf: url)
}

private func timeline() throws -> Timeline {
    try JSONDecoder.symvoice.decode(Timeline.self, from: fixture("timeline.json"))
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
        try JSONDecoder.symvoice.decode(RenderEvent.self, from: Data(line.utf8))
    }
    #expect(try event(#"{"chapters":2,"event":"start","segments":13,"to_synthesise":1}"#) == .start(segments: 13, toSynthesise: 1))
    #expect(
        try event(#"{"attempts":1,"done":1,"event":"clip","index":7,"of":1,"seconds":1.92,"status":"ok","synth_ms":5100,"text":"x"}"#)
            == .clip(index: 7, done: 1, of: 1, status: .ok))
    #expect(try event(#"{"event":"failed","index":3,"message":"engine: gone"}"#) == .failed(index: 3, message: "engine: gone"))
    #expect(try event(#"{"event":"chapter","index":0,"mix":"a/mix.wav","seconds":27.1,"title":"Prolog"}"#) == .chapter(index: 0))
    #expect(try event(#"{"result":"error","error":"voice 'x' is not in the library"}"#) == .error("voice 'x' is not in the library"))

    let failure = SymvoiceClient.failure(
        stdout: Data(#"{"error":"there is no segment 99 (the script has 13)","result":"error"}"#.utf8), stderr: "", code: 1)
    #expect(failure == .failed("there is no segment 99 (the script has 13)"))
    #expect(SymvoiceClient.failure(stdout: Data(), stderr: "", code: 2) == .failed("symvoice stopped with exit code 2"))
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
