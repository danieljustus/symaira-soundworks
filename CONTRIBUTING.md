# Contributing

Symaira Soundworks is a small project in early development. Bug reports, measurements and pull
requests are welcome. For anything larger than a fix, please open an issue first so the approach
is agreed before the work is done.

## Setup

You need a Mac with Apple silicon, Xcode, Rust through `rustup` (the version pinned in
`rust-toolchain.toml`), FFmpeg and, for the app, [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```sh
make check         # cargo fmt --check, clippy -D warnings, cargo test
make engine        # the Swift model worker (release)
make apple-check   # Swift tests, app build, interface texts and review
make install       # symsound and the worker under ~/.local
```

Build output goes to `build/`; `make BUILDS=/some/dir …` puts it elsewhere. The models are
downloaded on first use (see the README for sizes).

## Releases

A release is built on a Mac with the Developer ID certificate and an App Store Connect API key:

1. Set the version in `Cargo.toml` (twice), `Cargo.lock` and `MARKETING_VERSION` in
   `apple/project.yml`; commit, tag `vX.Y.Z`, push both.
2. `make dmg` with `NOTARY_KEY`, `NOTARY_KEY_ID` and `NOTARY_ISSUER` set: it writes the notarized
   `Symaira-Soundworks-X.Y.Z.dmg` and `symsound-X.Y.Z-macos-arm64.tar.gz` to `$(BUILDS)/dmg`.
3. `gh release create vX.Y.Z` with both files. The `Release Checksums and Signature` workflow
   then writes and signs `checksums.txt`.
4. `scripts/homebrew-tap.sh X.Y.Z` opens the pull request for the formula `symsound` and the cask
   `symsoundworks` in `danieljustus/homebrew-tap`; it merges when the tap's check passes.

## Before you change code

Read [AGENTS.md](AGENTS.md). It is short and names the rules that are easy to get wrong, among
them:

- The command line is the product. The app holds no audio and no script logic: a feature is built
  in `symsound-core`, shown by `symsound --json`, and only then used by the app.
- Clips are named by a hash of everything that decides their sound. Changing what is hashed makes
  every existing clip unused, so say so in the commit message.
- Speaking, listening and composing run in separate worker processes; never load two models in
  one.
- Every text in the app goes through `L("...")` and gets a German entry in
  `Localizable.xcstrings`; `make apple-check` fails otherwise.

Decisions are recorded in [docs/adr](docs/adr). The worker protocol is
[contracts/engine-protocol.md](contracts/engine-protocol.md); change both sides together.

## Pull requests

- One topic per pull request, with tests next to the code. Test fixtures are real output of the
  tool, not written by hand.
- `make check`, `make engine` and `make apple-check` must pass. GitHub Actions runs the Rust
  workspace on Linux and the Swift model worker and app checks on macOS for every pull request.
- Do not commit voices, scripts or rendered audio; `.gitignore` keeps them out. Test material is
  synthetic.
- Contributions are licensed under the Apache License 2.0, like the rest of the repository.
