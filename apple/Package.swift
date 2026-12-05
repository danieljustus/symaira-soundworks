// swift-tools-version: 6.0
import PackageDescription

// Swift packages of the Symaira Soundworks app. The app target in project.yml stays thin: what the
// command line tells the app (VoiceKit) is tested without a window, the screens live in VoiceApp.
let package = Package(
    name: "SymairaSoundworksPackages",
    defaultLocalization: "en",
    platforms: [.macOS(.v15)],
    products: [
        .library(name: "VoiceKit", targets: ["VoiceKit"]),
        .library(name: "VoiceApp", targets: ["VoiceApp"]),
    ],
    dependencies: [
        .package(url: "https://github.com/danieljustus/symaira-corekit.git", exact: "0.29.0")
    ],
    targets: [
        .target(
            name: "VoiceKit",
            dependencies: [
                .product(name: "SymairaCLIRunner", package: "symaira-corekit"),
                .product(name: "SymairaToolKit", package: "symaira-corekit"),
            ]
        ),
        .target(
            name: "VoiceApp",
            dependencies: [
                "VoiceKit",
                .product(name: "SymairaTheme", package: "symaira-corekit"),
                .product(name: "SymairaUpdateCheck", package: "symaira-corekit"),
            ],
            resources: [.process("Resources")]
        ),
        // The state of the app against a stand-in for the tool: no model, no audio.
        .testTarget(name: "VoiceAppTests", dependencies: ["VoiceApp", "VoiceKit"]),
        .testTarget(
            name: "VoiceKitTests",
            dependencies: ["VoiceKit"],
            // A timeline and its peaks as `symsound render` wrote them for examples/demo.voice.md.
            resources: [.copy("Fixtures")]
        ),
    ]
)
