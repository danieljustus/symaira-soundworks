# Voice file (`.symvoice`), format 1

A voice file carries one library voice from one Mac to another: the recording the voice
is made of, what is said in it, and how the voice was made. `symsound voice export` writes
it, `symsound voice import` reads it; the app does the same through those commands.

## Why a file of its own

A library voice is a folder (`~/.config/symsound/voices/<name>/`): `voice.toml` and the
reference recording it names. A folder is awkward to send, and a recording alone loses its
transcript, which the model needs to continue the recording word for word. A voice file is
that folder as one ZIP archive, with a small manifest so a reader knows what it holds.

The imported voice is the same voice: its fingerprint (a hash of the recording and its
transcript, part of every clip key) does not change, so scripts render with the clips they
already have.

## Contents

A ZIP archive with exactly these entries, all at the top level:

| Entry | Content |
| --- | --- |
| `symvoice.toml` | the manifest |
| `voice.toml` | the voice, as in the library, with the transcript written into it (`ref_text`) |
| the recording | the file `voice.toml` names in `ref`, e.g. `reference.wav`: 48 kHz mono 16 bit for local voices |

A cloud voice (`provider = …`) has no recording; its file has only the first two entries.
A key is never in a voice file: `voice.toml` names a provider, the key stays in the
configuration of each Mac.

### `symvoice.toml`

```toml
format = 1
name = "erzaehlerin"
created_by = "symsound 0.1.0"
reference_sha256 = "3029ef445453ea0745bbf3e7ef3982cf589326622b663c9eeb2186474752a6db"
```

| Key | Meaning |
| --- | --- |
| `format` | `1`. A reader refuses a higher number and asks for a newer symsound. |
| `name` | library name when it was exported; `voice import --name` gives another |
| `created_by` | program and version that wrote the file, informational |
| `reference_sha256` | SHA-256 of the recording; a reader refuses a recording that does not match |

### `voice.toml`

The same keys as a library voice. Those that describe rather than decide the sound:

```toml
ref = "reference.wav"
ref_text = "Der Morgen begann still. …"
design = "A middle-aged woman, deep voice, very warm, gentle tone, speaks slowly. Reads like a bedtime story."
about = "Gute-Nacht-Geschichten"
language = "de"

[designed]
gender = "female"
age = "middle"
pitch = -1
warmth = 2
pace = -1
describe = "Reads like a bedtime story."
variant = 2
strength = 2.0
steps = 10
```

| Key | Meaning |
| --- | --- |
| `about` | what the voice is for, in a person's words |
| `design` | the description the model read when the voice was designed |
| `[designed]` | traits and model settings it was designed from (`symsound voice design --help`); the same values give the same recording again, so the voice can be designed again and changed. The timbre traits `brightness`, `fullness`, `edge` and `presence` came after 0.4.0: a symsound up to 0.4.0 refuses a voice that sets one of them, since it knows no such key |

`ref_text_file` is not allowed in a voice file; the transcript is in `ref_text`.

## What a reader checks

A voice file comes from elsewhere. `voice import` trusts nothing before the voice is in place:

- entries are plain file names: no folders, no `..`, no hidden names, no links;
- `symvoice.toml` and `voice.toml` are there, and at most one more entry, the recording `ref` names;
- the archive unpacks to at most 64 MB;
- `format` is one this version reads;
- `voice.toml` has only known keys and resolves to a usable voice;
- the recording matches `reference_sha256`.

Only then is the voice copied into a hidden folder of the library and renamed into place, so a
voice is complete or absent. A name that is taken is refused unless `--force` replaces it.

## Commands

```sh
symsound voice export erzaehlerin                         # writes erzaehlerin.symvoice
symsound voice import erzaehlerin.symvoice --name lina    # adds it as lina
```
