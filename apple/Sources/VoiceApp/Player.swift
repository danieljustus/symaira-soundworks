import AVFoundation
import Observation

/// Plays the mix of the open chapter and says where it is.
@MainActor
@Observable
final class Player {
    private(set) var isPlaying = false
    /// Seconds from the start of the chapter.
    private(set) var position: Double = 0
    private(set) var duration: Double = 0

    @ObservationIgnored private var player: AVAudioPlayer?
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var stopAt: Double?

    /// Loads a mix. The position survives when the same chapter was laid out again.
    func load(_ url: URL?, keepPosition: Bool) {
        let wasAt = keepPosition ? position : 0
        pause()
        player = url.flatMap { try? AVAudioPlayer(contentsOf: $0) }
        player?.prepareToPlay()
        duration = player?.duration ?? 0
        position = min(wasAt, duration)
        player?.currentTime = position
    }

    func toggle() {
        if isPlaying { pause() } else { play(from: position >= duration - 0.05 ? 0 : position) }
    }

    /// Plays from a position, to the end of the chapter or to `end`.
    func play(from start: Double, to end: Double? = nil) {
        guard let player else { return }
        player.currentTime = max(0, min(start, duration))
        stopAt = end
        guard player.play() else { return }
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
        if let player { position = player.currentTime }
    }

    func seek(to seconds: Double) {
        position = max(0, min(seconds, duration))
        player?.currentTime = position
    }

    private func tick() {
        guard let player else { return }
        if let stopAt, player.currentTime >= stopAt {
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
    }
}
