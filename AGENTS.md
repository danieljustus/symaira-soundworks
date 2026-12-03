# Symaira Soundworks: notes for agents

Read `README.md` first. This file only adds what is easy to get wrong.

## Rules

- The command line is the product. The app (`apple/`) holds no audio logic and no script
  logic: a feature is built in `symsound-core`, shown by `symsound --json`, then used by the
  app. Do not parse or rewrite scripts in Swift.
- Clips are named by a hash of everything that decides their sound (`plan.rs`). A change to
  what is hashed makes every existing clip unused; say so in the commit message.
- The Rust workspace forbids `unsafe`. The models live in the Swift worker (`engine/`),
  spoken to over the protocol in `contracts/engine-protocol.md`; change both sides together.
- Speaking and listening run in two worker processes on purpose (ADR 0001); composing music and
  sound effects (`sfx`, `music`) runs in a third (ADR 0004). Never load two models in one.
- Sound is stereo and lives in `sound.rs`: files of `sfx`, `music` and lists keep the model's
  44.1 kHz; sound clips of a script are 48 kHz stereo, placed in `render.rs` and mixed in
  `soundmix.rs` into `full.wav` next to the mono speech mix, which stays what the waveform shows.
  A script without sound marks must render and export exactly as before.
- No key in a file: `api_key` in the configuration is a secret reference.
- Interface work follows the Symaira interface guidelines (`symaira-corekit/swift/GUIDELINES.md`,
  pin in `apple/Package.swift`). Every text goes through `L("...")` and gets a German entry in
  `Localizable.xcstrings`; `make apple-check` fails otherwise.

## Commands

```sh
make check         # cargo fmt --check, clippy -D warnings, cargo test
make engine        # Swift model worker (release)
make apple-check   # swift test, xcodegen + xcodebuild, texts, interface review
make install       # symsound and the worker under ~/.local
make dmg           # signed, notarized disk image: app with symsound and the worker inside
```

Build output goes to `$(BUILDS)` (`make BUILDS=…` overrides it). On the maintainer's Mac the
tools run through `dev-external` and write to `Symaira_Dev/builds/symaira-soundworks/`; without
it they run directly and write to `build/` in the repository.

## Trying it without touching the user's voices

`SYMSOUND_CONFIG_DIR` points the tool at another configuration and voice library,
`SYMSOUND_ENGINE` at a worker that is not installed. The app passes its environment on to the
tool and takes `-voice_cli_path <symsound>` and `-voice_last_script <script>` as launch
arguments, so a test copy never needs the settings of the installed one.

## Tests

- Rust: unit tests next to the code; fixtures are real output, not invented.
- `apple/Tests/VoiceKitTests`: what the app reads, against a timeline and peaks file that
  `symsound render` wrote for `examples/demo.voice.md`, and `sounds-timeline.json`, a rendered
  chapter with every kind of sound mark.
- `apple/Tests/VoiceAppTests`: the state of the app against a stand-in for the tool
  (open, edit, undo, redo, refusal).
