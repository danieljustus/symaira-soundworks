// swift-tools-version: 5.10
import PackageDescription

// Local model worker for Symaira Soundworks. It keeps the speech model (or the sound model) loaded and
// answers requests over newline-delimited JSON on stdin/stdout, so the Rust core
// never pays the model load per sentence. It also listens to finished clips
// (speech recognition) and finds word positions (forced alignment).
//
// speech-swift (Apache-2.0) carries the MLX ports of the models. The pin is exact
// on purpose: a newer port can change the sound of an already approved voice.
let package = Package(
    name: "symsound-engine",
    platforms: [.macOS("15.0")],
    dependencies: [
        .package(url: "https://github.com/soniqo/speech-swift", exact: "0.0.29"),
    ],
    targets: [
        .executableTarget(
            name: "symsound-engine",
            dependencies: [
                .product(name: "VoxCPM2TTS", package: "speech-swift"),
                .product(name: "StableAudio3MusicGen", package: "speech-swift"),
                .product(name: "Qwen3ASR", package: "speech-swift"),
                .product(name: "ParakeetASR", package: "speech-swift"),
                .product(name: "AudioCommon", package: "speech-swift"),
            ]
        ),
    ]
)
