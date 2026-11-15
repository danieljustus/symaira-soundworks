import Foundation
import Testing

@testable import VoiceKit

@Test func aRangeIsOrderedAndStaysInsideTheChapter() {
    let range = TimeRange(8, 3)
    #expect(range.start == 3 && range.end == 8 && range.length == 5)
    #expect(range.contains(5) && !range.contains(9))
    #expect(TimeRange(-2, 12).clamped(to: 10) == TimeRange(0, 10))
}

@Test func zoomFitsAChapterAndKeepsWhatIsUnderThePointer() {
    // A 16:46 chapter in 900 points: just under one point per second.
    #expect(abs(Zoom.fit(seconds: 1006, width: 900) - 0.8946) < 0.001)
    // Never below or above what the track can draw.
    #expect(Zoom.fit(seconds: 100_000, width: 900) == Zoom.limits.lowerBound)
    #expect(Zoom.clamped(5000) == Zoom.limits.upperBound)
    // The moment 60 s sits 200 points from the left; at 100 pt/s the track starts at 58 s.
    #expect(Zoom.leftEdge(keeping: 60, at: 200, zoom: 100) == 58)
    #expect(Zoom.leftEdge(keeping: 1, at: 200, zoom: 100) == 0)
}

@Test func levelsArePlacedOnAMeterFromSixtyDecibelsToZero() {
    #expect(Level.fraction(db: 0) == 1)
    #expect(Level.fraction(db: -30) == 0.5)
    #expect(Level.fraction(db: -90) == 0)
    #expect(Level.fraction(db: -.infinity) == 0)
    #expect(Level.text(db: -12.4) == "−12 dB")
    #expect(Level.text(db: -160) == "−∞ dB")
    #expect(Level.clips(db: -0.1) && !Level.clips(db: -3))
}

@Test func exportOptionsBecomeTheArgumentsOfTheTool() {
    let script = URL(fileURLWithPath: "/b/buch.voice.md")
    let output = URL(fileURLWithPath: "/b/buch.m4b")
    var options = ExportOptions()
    #expect(
        options.arguments(script: script, output: output)
            == ["export", "/b/buch.voice.md", "--output", "/b/buch.m4b", "--format", "m4b", "--bitrate", "96"])
    options.format = .wav
    options.lufs = -19
    options.split = true
    options.chapter = 2
    #expect(
        options.arguments(script: script, output: URL(fileURLWithPath: "/b/out"))
            == [
                "export", "/b/buch.voice.md", "--output", "/b/out", "--format", "wav", "--lufs", "-19", "--split",
                "--chapters", "3",
            ])
    // ACX fixes what Audible asks for; the tool adds the peak ceiling and sample rate.
    var acx = ExportOptions()
    acx.acx = true
    #expect(
        acx.arguments(script: script, output: URL(fileURLWithPath: "/b/out"))
            == [
                "export", "/b/buch.voice.md", "--output", "/b/out", "--format", "mp3", "--bitrate", "192", "--lufs",
                "-20", "--split", "--acx",
            ])
}
