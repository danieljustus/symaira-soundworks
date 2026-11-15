# Symaira Voice

Audiobooks, podcasts and speech from text, on this Mac.

`symvoice` turns a text into audio sentence by sentence, with a voice model that runs locally
(VoxCPM2 on MLX). The app shows the result like an audio editor does, with the script under the
track: every pause and every stressed word can be found, heard and changed.

- **Local first.** Speaking, listening back and alignment run on the Mac. A cloud voice
  (OpenAI-compatible or ElevenLabs) or a language model is used only where a voice or the
  configuration names one, with your own key.
- **German first, English second.**
- **macOS on Apple silicon** for now.

## Install

```sh
make install     # symvoice to ~/.local/bin, the model worker to ~/.local/libexec/symvoice
symvoice doctor  # says what is in place and what is missing
```

Needs Rust (see `rust-toolchain.toml`), Xcode and, for chapter marks, MP3 and M4B, FFmpeg.
The models are downloaded on first use (about 7 GB: voice 4.6, two listeners 0.7 and 0.6,
aligner 0.9).

## Quick start

```sh
# A voice: clone one from 5 to 30 seconds of clean speech, or describe a new one.
symvoice voice add anna --ref anna.wav
symvoice voice add erzaehler --design "älterer Mann, warm, ruhig, etwas rau"

# One sentence.
symvoice speak "Guten Morgen. Das ist ein Test." --voice anna -o test.m4a

# A document becomes a script, the script becomes an audiobook with chapter marks.
symvoice import buch.docx --voice erzaehler      # writes buch.voice.md
symvoice render buch.voice.md                     # writes buch.m4a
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
| `# Heading` | chapter, spoken and marked in the file |
| `***` | scene break |

## Commands

| Command | What it does |
| --- | --- |
| `speak` | speaks a text right away |
| `import` | turns txt, md, html, docx, rtf, odt, epub or pdf into a script |
| `prepare` | lets a language model write out numbers and abbreviations (`--expand`) or add directions, stress and pauses (`--direct`); the result is checked against the original |
| `check` | shows what a script will become and what an earlier render left to review |
| `render` | synthesises what is missing, listens to every new clip, exports |
| `layout` | lays out what is rendered, without synthesising |
| `edit` | changes one pause, stress, direction, sentence or speaker in the script |
| `retake` | records one sentence again |
| `export` | writes m4a, m4b, mp3 or wav, as one file with chapters or one file per chapter |
| `voice` | manages the voice library |
| `align` | finds where each word of a sentence is spoken |
| `doctor` | checks the setup |

Every command prints JSON with `--json`. The app uses exactly these commands.

## The app

```sh
make apple-install   # builds Symaira Voice.app and copies it to /Applications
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
Find steps through set pauses, stressed words or sentences that the listener heard
differently. Every change is one `symvoice edit` on the script and can be undone. Export writes
M4B, M4A, MP3 or WAV, all chapters or one, in one file or one per chapter, optionally to a
loudness target.

| Key | In the studio, while no text field is edited |
| --- | --- |
| Space | play or pause; with a selected range, play the range |
| Shift-Space | play the selected range (or sentence) in a loop |
| Home, End | go to the start or end (of the range, if one is selected) |
| Left, Right | previous or next match of Find |
| Option-Left, Option-Right | five seconds back or forward |
| Esc | clear the selected range |

**Voices** lists the library, plays a sample and adds voices. **Import** turns a document into
a script.

## How it is built

| Part | Language | Job |
| --- | --- | --- |
| `crates/symvoice-core` | Rust | script, plan, clips, timeline, check, export, edits |
| `crates/symvoice` | Rust | the command line |
| `engine/` | Swift | worker that keeps the models loaded (MLX), spoken to over JSON lines |
| `apple/` | Swift | the app (SwiftUI, Symaira design system), a client of the command line |

Decisions are recorded in [docs/adr](docs/adr), what was looked at before building in
[docs/research.md](docs/research.md).

## Limits

- Word positions in the track are estimated from the length of the words. `symvoice align`
  measures them; the app does not use that yet.
- How clearly a stressed word is heard depends on the voice model. With VoxCPM2 the stress is
  asked for in the instruction to the model, which worked in a small measurement
  ([docs/research.md](docs/research.md)) and is not guaranteed for every sentence.
- A direction switches a cloned voice from continuing its reference recording to cloning its
  timbre only, which can sound slightly different (`symvoice check` says where).
- Cloud voices (OpenAI-compatible, ElevenLabs) are written against the published interfaces and
  tested for the requests they send, not against the services themselves.
- Dragging a pause in the track is tested as logic, not yet by hand in the running app.
- The app has no icon yet and is not sandboxed ([ADR 0003](docs/adr/0003-app-drives-the-command-line.md)).

## Development

```sh
make check         # format, clippy, tests of the Rust workspace
make engine        # the Swift model worker
make apple-check   # Swift tests, app build, texts, interface review
```

Build output goes outside the repository (see the `Makefile`).
