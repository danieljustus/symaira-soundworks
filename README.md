# Symaira Soundworks

> [!IMPORTANT]
> **Archived on 21 December 2026.** Development moved into the Symaira monorepo (folder `soundworks/`). This repository stays readable for its history, tags and releases. Open issues were transferred.

[![CI](https://github.com/danieljustus/symaira-soundworks/actions/workflows/ci.yml/badge.svg)](https://github.com/danieljustus/symaira-soundworks/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/danieljustus/symaira-soundworks)](https://github.com/danieljustus/symaira-soundworks/releases/latest)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](LICENSE)
[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/danieljustus/symaira-soundworks/badge)](https://scorecard.dev/viewer/?uri=github.com/danieljustus/symaira-soundworks)
[![Downloads](https://img.shields.io/github/downloads/danieljustus/symaira-soundworks/total)](https://github.com/danieljustus/symaira-soundworks/releases)

![Symaira Soundworks](docs/assets/social-preview.png)

Makes audio from text, on this Mac: audiobooks, podcasts and speech, and the music and sound
effects around them. It makes sound; it does not play or collect it (that is Symaira Media).
Formerly Symaira Voice (`symvoice`).

`symsound` turns a text into audio sentence by sentence, with a voice model that runs locally
(VoxCPM2 on MLX), and makes music and sound effects from a description with a second local model
(Stable Audio 3). The app shows speech like an audio editor does, with the script under the
track: every pause and every stressed word can be found, heard and changed.

- **Local first.** Speaking, listening back, alignment and composing run on the Mac. A cloud voice
  (OpenAI-compatible, ElevenLabs or BytePlus Seed TTS 3.0) or a language model is used only where
  a voice or the configuration names one, with your own key.
- **German first, English second.**
- **macOS on Apple silicon** for now.

**Status:** early development. Versions are git tags (`v0.6.0`, …). A release carries a signed and
notarized disk image with the app, `symsound` and the model worker, and the same `symsound` and
worker as an archive for Homebrew.

## Install

With [Homebrew](https://brew.sh), from the tap `danieljustus/tap`:

```sh
brew install --cask danieljustus/tap/symsoundworks   # the app, and `symsound` linked from it
brew install danieljustus/tap/symsound               # or the command line alone
symsound doctor  # says what is in place and what is missing
```

Install one of the two: both link `symsound`. The app sees that Homebrew installed it and leaves
updates to `brew upgrade`.

From a release without Homebrew: open `Symaira-Soundworks-X.Y.Z.dmg` and drag the app into
Applications. To use its `symsound` in a terminal as well:

```sh
ln -s "/Applications/Symaira Soundworks.app/Contents/Resources/symsound" ~/.local/bin/symsound
```

FFmpeg is needed for chapter marks, MP3 and M4B (`brew install ffmpeg`).

From source:

```sh
make install     # symsound to ~/.local/bin, the model worker to ~/.local/libexec/symsound
symsound doctor
```

Needs Rust (see `rust-toolchain.toml`), Xcode and, for chapter marks, MP3 and M4B, FFmpeg.
The models are downloaded on first use (about 7 GB for speech: voice 4.6, two listeners 0.7 and
0.6, aligner 0.9; about 5 GB for music and sound effects, on the first `sfx` or `music`).

## Quick start

```sh
# A voice: clone one from 5 to 30 seconds of clean speech, or describe a new one.
symsound voice add anna --ref anna.wav
symsound voice add erzaehler --design "älterer Mann, warm, ruhig, etwas rau"

# Or design one from traits as a draft first, listen, change, then keep it.
symsound voice design --gender female --age middle --pitch=-1 --warmth 2 --draft lina-draft
symsound voice design --gender female --age middle --pitch=-1 --warmth 2 --variant 2 --draft lina-draft
symsound voice add lina --from lina-draft --about "Gute-Nacht-Geschichten"

# Pass a voice on as one file, and take it in on another Mac.
symsound voice export lina                     # writes lina.symvoice
symsound voice import lina.symvoice

# One sentence.
symsound speak "Guten Morgen. Das ist ein Test." --voice anna -o test.m4a

# A document becomes a script, the script becomes an audiobook with chapter marks.
symsound import buch.docx --voice erzaehler      # writes buch.voice.md
symsound render buch.voice.md                     # writes buch.m4a

# A sound effect, three versions to choose from, and music that loops.
symsound sfx "heavy wooden castle door creaks open slowly" --seconds 4 --takes 3 -o door.wav
symsound music "calm piano and warm strings, slow, unobtrusive" --seconds 60 --loop -o bed.m4a
```

Rendering can be stopped and started again at any time: every sentence is a clip named by a
hash of everything that decides its sound, so only what is new or changed is spoken again.
A changed pause costs no synthesis at all.

## The script

A script is Markdown prose. Plain text without any mark is a valid script; four kinds of marks
change how it is spoken. The full reference is in [docs/script-format.md](docs/script-format.md).

```markdown
---
title: Bezugsfertig um drei
voice: erzaehler
voices:
  anna: mira
---

# Prolog

Am Montagmorgen stand das Projekt bereits auf der Kippe.

@anna {leise, besorgt}: „Wir brauchen einen Plan.“ [700ms] „Und zwar **heute**.“
```

| Mark | Meaning |
| --- | --- |
| `@anna:` | who speaks the paragraph |
| `{leise, besorgt}` | direction for the delivery, to the end of the paragraph |
| `**heute**`, `*heute*` | strong and light stress |
| `[700ms]`, `[1.5s]` | pause |
| `[laughs]`, `[whispering]` | audio tag in English (German names such as `[lacht]` work too) for voices that perform tags |
| `# Heading` | chapter, spoken and marked in the file |
| `***` | scene break |
| `[music: …]`, `[ambience: …]` | a bed under the speech until the next mark of its kind or `[music: stop]` |
| `[sfx: …]` | a sound effect the speech waits for; `[sfx: … ~]` lays it under the next sentence |

## Commands

| Command | What it does |
| --- | --- |
| `speak` | speaks a text right away; `--voice-dir` speaks with a voice folder outside the library, e.g. a draft |
| `sfx` | makes a sound effect from a description (`--seconds`, `--takes`, `--seed`, `--loop`); wav, m4a or mp3, set to -16 LUFS with peaks below -1 dBFS |
| `music` | the same for music, 30 s unless `--seconds` says otherwise; `--loop` closes it into a seamless loop |
| `sfx --list`, `music --list` | makes every sound of a list file into a folder with `manifest.json`; only new or changed entries are made again, `--prune` removes what the list no longer has |
| `new` | starts a script, empty or with text from a file or standard input (`--from`) |
| `import` | turns txt, md, html, docx, rtf, odt, epub or pdf into a script |
| `prepare` | lets a language model write out numbers and abbreviations (`--expand`), add directions, stress and pauses (`--direct`) or mark pure dialogue with `@name:` (`--cast`); every paragraph is checked against the original, `--json` lists the speakers and unmarked paragraphs |
| `check` | shows what a script will become and what an earlier render left to review |
| `render` | synthesises what is missing, listens to every new clip, exports |
| `layout` | lays out what is rendered, without synthesising |
| `edit` | changes one pause, stress, direction, sentence or speaker in the script; `edit cast` gives a speaker a library voice; `edit sound` and `edit add-sound` change or add a sound mark |
| `cast` | lists the speakers of a script and the voice of each, even before every speaker has one |
| `write` | replaces the whole text of a script, refusing text that is not a script (the app's text view saves through it) |
| `retake` | records one sentence again |
| `export` | writes m4a, m4b, mp3 or wav, as one file with chapters or one file per chapter; `--acx` for Audible |
| `voice` | manages the voice library: `design` makes a draft of a new voice from traits and a description, `clone` a draft from a recording with its transcript to check, `add` keeps a voice (`--from` a draft, or `--ref` and `--design` in one step), `export` and `import` pass it on as a `.symvoice` file ([format](docs/voice-file.md)), `list`, `show`, `remove` |
| `align` | asks the forced aligner where each word of a sentence is spoken (see Limits) |
| `clean` | lists clips and sound clips the script no longer uses; `--yes` removes them |
| `doctor` | checks the setup |

Every command prints JSON with `--json`. The app uses exactly these commands.

## The app

```sh
make apple-install   # builds Symaira Soundworks.app and copies it to /Applications
```

**Studio** works like an audio editor on one chapter at a time. The track shows the waveform
with an amplitude scale, every pause with its length and the words under the audio; an overview
of the whole chapter below it marks the sentences to review and moves the track with a click.
Click to place the cursor, drag to select a range, double-click to select a sentence,
shift-click to extend, pinch or ⌘+ and ⌘- to zoom, ⌘0 for the whole chapter, ⌘E for the
selection. Transport: play and pause, stop (back to where playback started), loop the
selection, playback speed for listening, and a level meter. Below the track the script as a
list and an inspector for the selected range, sentence or pause: stress a word, drag the right
edge of a pause to change its length, set a direction or a speaker, record a sentence again.
Under the words, a sound lane shows music and ambience as bars for as long as they are heard
and each effect as a marker; select one to change its description, length, level, place or
version, or remove it. **Sound…** opens a window that makes up to four versions of a
description side by side, plays them, and puts the chosen one into the script (version n there is
version n in the script) or saves it as a file.
Find steps through set pauses, stressed words or sentences that the listener heard
differently. Every change is one `symsound edit` on the script and can be undone. Export writes
M4B, M4A, MP3 or WAV, all chapters or one, in one file or one per chapter, optionally to a
loudness target, or everything at once as Audible (ACX) asks for it.

**Create Script** (⌘N) starts a script from nothing: empty, as a first audiobook chapter, as
a podcast with two speakers, or from pasted text. The Studio's **Text** view is the script as
text, saved through `symsound write` shortly after typing stops: buttons put a speaker at the
start of a line, a direction, stress around the selection, a pause or a chapter title where the
cursor is. Beside the text every speaker of the script gets a voice from the library
(`symsound edit cast`). **Save and Render** (⌘Return) switches to the audio and renders what is
missing; the clips of unchanged sentences stay.

## Audible (ACX)

`symsound export buch.voice.md --acx` writes one MP3 per chapter at 192 kbit/s and 44.1 kHz,
normalised to -20 LUFS with peaks below -3.5 dBTP. Measured on a 17-minute chapter: -20.3 LUFS,
RMS -20.8 dB, peak -4.1 dB, so within ACX's -23 to -18 dB RMS and -3 dB peak. ACX also asks
for 0.5 to 1 s of room tone at the start of a file and 1 to 5 s at the end, and at most 120
minutes per file; the export says when the script does not meet that (`pause: start:` and
`end:` in its head).

| Key | In the studio, while no text field is edited |
| --- | --- |
| Space | play or pause; with a selected range, play the range |
| Shift-Space | play the selected range (or sentence) in a loop |
| Home, End | go to the start or end (of the range, if one is selected) |
| Left, Right | previous or next match of Find |
| Option-Left, Option-Right | five seconds back or forward |
| Esc | clear the selected range |

**Voices** lists the library and plays a sample of each voice. **Generate Voice…** (⌥⌘N)
designs a new one: gender and age, five sliders (pitch, warmth, roughness, energy, pace), four
more folded away under Timbre (clarity, fullness, edge, presence), a free description, the
variant and, folded away, how strictly the model follows the description and how many steps it
takes. Each preview takes about 20 seconds; previews stay in a list to
compare, and choosing one sets the controls back to how it was made. **Save Voice** keeps the
chosen preview exactly as it was heard. **Clone Voice…** transcribes a recording on the Mac, lets
the transcript be corrected, speaks a sentence of your own with the clone, and saves it.
**Import Voice…** takes a `.symvoice` file; a card's menu designs a generated voice again,
exports it or removes it. **Import** turns a document into a script.

## Voices

The voice library is a folder on this Mac, `~/.config/symsound/voices` (`SYMSOUND_CONFIG_DIR`
moves it). `voice design` and `voice clone` make a draft: a voice folder outside the library, to
listen to before it is kept. A designed voice is made from traits that become the description the
model reads (VoxCPM2 takes a description, not a pitch or an age; English words, because it follows
English best): `--gender female|male`, `--age child|young|adult|middle|old`, and from -2 to 2
`--pitch` (deep to high), `--warmth`, `--texture` (clear to rough), `--energy` (calm to lively)
and `--pace`, plus free text. The timbre traits follow the 18 descriptors speech experts used most
for how voices differ, from the VCTK-RVA dataset ([arXiv:2404.08857](https://arxiv.org/abs/2404.08857));
low is what `--pitch` says, and pure, transparent, coarse, husky and hoarse are what `--texture`
says. `--brightness` (muffled to clear, a high shelf at 3 kHz, -12 to +8 dB), `--fullness` (thin
to full, a low shelf at 250 Hz, -12 to +6 dB) and `--edge` (soft to sharp, a peak at 2.5 kHz, -8
to +8 dB) filter the recording the model made, at the same loudness; `--presence` (flat to
magnetic) is a word the model reads. Filters, because words did not work: on 11 December 2026
"muffled" against "bright", and two longer phrases, moved neither the spectral centroid nor the
energy above 3 kHz in one direction over three variants, and "dark" lowered the pitch instead. A
clone keeps a filter on its reference: the energy above 3 kHz was -34.7, -19.9 and -13.7 dB in a
muffled, plain and brightened reference, and -37.9, -21.7 and -17.2 dB in a new sentence each
clone spoke. A filter alone gives the model nothing to read, so it needs another trait or a
description. `--variant` picks another voice for the same description,
`--strength` (1 to 3) how strictly the model follows it, `--steps` (4 to 30) how long it works.
The same settings give the same recording, bit for bit: measured twice on 24 November 2026. The
recording is the voice from then on; the traits are kept in `voice.toml` under `[designed]` to
design it again, and change no clip. A preview took 21 s on an M4 Pro with `--no-check` (what the
app uses) and 40 s by default, when it also listens back to whether the recording says its text.

A voice file (`.symvoice`) is a library voice as one ZIP archive: `voice.toml` with the
transcript, the recording and a manifest with its checksum. Importing checks every entry before
anything goes into the library. The format: [docs/voice-file.md](docs/voice-file.md).

## Music and sound effects

`sfx` and `music` describe the sound in English and get 44.1 kHz stereo back. The same
description gives the same sound (the seed comes from the description unless `--seed` is given),
so an agent can reproduce a take it chose. Measured on a MacBook Pro M4 Pro: 3 to 4 s of sound in
1.2 to 3.9 s, 30 s of music in 5.4 s, plus about 2.5 s to load the model per length; the model needs
about 7 GB of memory while it runs. `--loop` makes a little more than asked for and crossfades the
end into the start.

The model is Stable Audio 3 Medium (int8, through speech-swift), under the Stability AI Community
License: free, also commercially, below USD 1 million of yearly revenue; what it makes belongs to
you. Why this model, and what was compared: [docs/proposals/0001](docs/proposals/0001-music-and-sound-effects.md).

**Lists.** All sounds of a game or a series in one file, one entry per line:

```markdown
---
lufs: -16
---
# Burgdonner

- cannon: medieval cannon fires, heavy boom, close {3s}
- wall-hit: stone wall hit by a cannonball, crumbling masonry {3s, takes 2}
- siege-theme.m4a: epic medieval orchestral battle music, war drums, instrumental {music, 20s, loop}
```

`symsound sfx --list burgdonner.sounds.md` writes `burgdonner/cannon.wav`, `wall-hit-1.wav`,
`wall-hit-2.wav`, `siege-theme.m4a` and `manifest.json` (description, seed, length, loudness and
key of every file). The clips of the model stay in `burgdonner.sounds.symsound/sounds/`, named by
a hash, so a second run makes nothing and a changed line makes one sound. Measured: the four
files above in 12.5 s, the second run in 0.02 s.

**In a script.** Sound marks on a line of their own:

```markdown
[music: calm medieval lute and soft strings, slow, unobtrusive, instrumental {20s}]

Am Morgen lag Nebel über der Burg.

[sfx: heavy wooden castle door creaks open slowly {4s}]
[ambience: light rain on stone, distant thunder {15s}]
[sfx: distant cannon fires, deep boom {3s, take 2} ~]

„Sie kommen“, sagte er leise.

[music: stop]
```

`render` makes the speech first, then the sounds, and mixes each chapter in stereo: music 8 dB
and ambience 12 dB below the speech, effects 3 dB below, beds turned down by another 10 dB while
someone speaks, each bed looped to where it ends. `{-6dB}` moves a mark against that usual
level, `{take 2}` takes another version. A script without marks renders and exports exactly as
before, in mono. `check` lists the marks, `edit sound --sound 3 --take 2` changes one, and the
app shows them in a lane of their own under the track.

## How it is built

| Part | Language | Job |
| --- | --- | --- |
| `crates/symsound-core` | Rust | script, plan, clips, timeline, check, export, edits |
| `crates/symsound` | Rust | the command line |
| `engine/` | Swift | worker that keeps a model loaded (MLX), spoken to over JSON lines; one process each for speaking, listening and composing |
| `apple/` | Swift | the app (SwiftUI, Symaira design system), a client of the command line |

Decisions are recorded in [docs/adr](docs/adr), what was looked at before building in
[docs/research.md](docs/research.md).

## Limits

- Word positions in the track are estimated: the speech of a sentence is shared out by the
  length of its words, anchored at the pauses measured in the clip. The forced aligner behind
  `symsound align` (Qwen3-ForcedAligner 0.6B, 4 bit) was 0.3 to 0.6 s off at those pauses in
  real clips, the estimate about 0.1 s, so the track does not use the aligner.
- How clearly a stressed word is heard depends on the voice model. With VoxCPM2 the stress is
  asked for in the instruction to the model, which worked in a small measurement
  ([docs/research.md](docs/research.md)) and is not guaranteed for every sentence.
- A direction switches a cloned voice from continuing its reference recording to cloning its
  timbre only, which can sound slightly different (`symsound check` says where).
- Cloud voices (OpenAI-compatible, ElevenLabs, Seed TTS 3.0) are written against the published
  interfaces and tested for the requests they send, not against the services themselves.
- Descriptions for `sfx` and `music` are read by an English text encoder; German descriptions
  are not understood reliably. No sung lyrics.
- The -1 dBFS ceiling is a sample peak, not a true peak: oversampled peaks can be higher.
  Short hits are limited instead of holding the whole sound down; loudness is measured again
  after limiting and corrected in up to four passes, to within 0.5 LU of the target.
- The app is not sandboxed ([ADR 0003](docs/adr/0003-app-drives-the-command-line.md)).

## Development

```sh
make check         # format, clippy, tests of the Rust workspace
make engine        # the Swift model worker
make apple-check   # Swift tests, app build, texts, interface review
make dmg           # app with symsound and the worker inside, signed and notarized disk image
```

The app needs [XcodeGen](https://github.com/yonaskolb/XcodeGen) as well. Build output goes to
`build/`; `make BUILDS=/some/dir …` puts it elsewhere. GitHub Actions runs the Rust workspace checks
on Linux and the Swift model worker build and app checks (`make engine`, `make apple-check`) on
Apple silicon macOS runners for every push to `main` and pull request.

### Versions

The version lives in `Cargo.toml` (workspace) and, for the app, in `MARKETING_VERSION` in
`apple/project.yml`; a test fails when the two differ. A version is a tag `vX.Y.Z` on `main`:

```sh
git checkout v0.1.0
make install apple-install   # CLI, worker and app of that version
symsound version             # symsound 0.1.0 (v0.1.0); after the tag e.g. (v0.1.0-3-gabc1234-dirty)
```

The worker keeps its own version, which `symsound doctor` shows.

## Contributing

Issues and pull requests are welcome; [CONTRIBUTING.md](CONTRIBUTING.md) says how to build and
what to check. Report security problems privately, see [SECURITY.md](.github/SECURITY.md).

## License

Apache-2.0, see [LICENSE](LICENSE). The models are not part of this repository and come under
their own licenses (see [Music and sound effects](#music-and-sound-effects) for Stable Audio).
