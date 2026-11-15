import AVFoundation
import Observation
import VoiceKit

/// Plays the mix of the open chapter, says where it is and how loud it is.
@MainActor
@Observable
final class Player {
    private(set) var isPlaying = false
    /// Seconds from the start of the chapter.
    private(set) var position: Double = 0
    private(set) var duration: Double = 0
    /// Playback speed for listening; the audio itself is not changed.
    private(set) var rate: Double = 1
    /// The stretch that plays over and over, while it plays.
    private(set) var loop: TimeRange?
    /// Peak and average level of the last moment, in dBFS. `-infinity` while silent or stopped.
    private(set) var peak = -Double.infinity
    private(set) var average = -Double.infinity

    @ObservationIgnored private var player: AVAudioPlayer?
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var stopAt: Double?
    /// Where the current playback started; Stop goes back there.
    @ObservationIgnored private var startedAt: Double?

    /// Loads a mix. The position survives when the same chapter was laid out again.
    func load(_ url: URL?, keepPosition: Bool) {
        let wasAt = keepPosition ? position : 0
        pause()
        player = url.flatMap { try? AVAudioPlayer(contentsOf: $0) }
        player?.enableRate = true
        player?.isMeteringEnabled = true
        player?.prepareToPlay()
        player?.rate = Float(rate)
        duration = player?.duration ?? 0
        position = min(wasAt, duration)
        player?.currentTime = position
    }

    func toggle() {
        if isPlaying { pause() } else { play(from: position >= duration - 0.05 ? 0 : position) }
    }

    /// Plays from a position, to the end of the chapter or to `end`. With `loop` the range plays
    /// until playback is paused or stopped.
    func play(from start: Double, to end: Double? = nil, loop: Bool = false) {
        guard let player else { return }
        let from = max(0, min(start, duration))
        player.currentTime = from
        player.rate = Float(rate)
        stopAt = end
        self.loop = loop ? end.map { TimeRange(from, $0) } : nil
        guard player.play() else { return }
        startedAt = from
        position = from
        isPlaying = true
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
    }

    func pause() {
        player?.pause()
        timer?.invalidate()
        timer = nil
        isPlaying = false
        stopAt = nil
        loop = nil
        peak = -.infinity
        average = -.infinity
        if let player { position = player.currentTime }
    }

    /// Ends playback and goes back to where it started, as audio editors do.
    func stop() {
        let back = startedAt
        pause()
        if let back { seek(to: back) }
        startedAt = nil
    }

    func seek(to seconds: Double) {
        position = max(0, min(seconds, duration))
        player?.currentTime = position
    }

    func setRate(_ value: Double) {
        rate = min(2, max(0.5, value))
        player?.rate = Float(rate)
    }

    private func tick() {
        guard let player else { return }
        if let stopAt, player.currentTime >= stopAt {
            if let loop {
                player.currentTime = loop.start
                position = loop.start
                return
            }
            pause()
            return
        }
        if !player.isPlaying {
            // Ran to the end.
            pause()
            position = duration
            return
        }
        position = player.currentTime
        player.updateMeters()
        peak = Double(player.peakPower(forChannel: 0))
        average = Double(player.averagePower(forChannel: 0))
    }
}
