# What was looked at before building

November 2026. Raw material (fetched pages, search results, the list of repositories) is kept
outside the repository under `Dev/evidence/symaira-voice/research-2026-11-13/`.

## Starting point

An audiobook script (`hoerbuch.py`) called the `speech` command once per sentence. The model
was loaded again for every call: the prologue of the book, 232 sentences and 16.9 minutes of
audio, took 82 minutes (its log, 13 November 2026), which makes days for the 7,400 sentences
of the whole book. The settings that sounded right (one call per sentence, 0.2 s after a
sentence, 0.5 s after a paragraph) are the defaults here.

## Existing tools

| Project | What it is (own description, shortened) | Why not as it is |
| --- | --- | --- |
| DrewThomasson/ebook2audiobook, denizsafak/abogen, santinic/audiblez, aedocw/epub2tts, zeropointnine/tts-audiobook-tool, lukaszliniewicz/Pandrator | generate audiobooks from e-books, PDFs and text | Python pipelines; the result is a file, not something to edit sentence by sentence |
| prakharsr/audiobook-creator, souzatharsis/podcastfy | language models assign voices or write dialogue | a model in the render path changes the text unseen; here that is a separate, checked step (`prepare`) |
| bugbakery/audapolis | editor for spoken-word audio with automatic transcription | edits recordings; does not synthesise |
| audacity/audacity | audio editor | no script, no synthesis; the track view is the model for the app |
| OpenBMB/VoxCPM, soniqo/speech-swift | the voice model, and a Swift speech toolkit for Apple silicon on MLX | used: the worker in `engine/` is built on speech-swift |

None of them is a native Mac tool with an editable script next to the track, and all pipelines
are Python. The decision was to reuse the model library and build the rest.

## Reverse engineering dossiers (Dev/Reverse Engineering)

Clean-room notes only, no code.

| Dossier | Pattern | Where it is here |
| --- | --- | --- |
| Audacity | summaries stored next to the samples, so a waveform is drawn without reading audio | `mix.pk`: minimum and maximum per 10 ms, written with the mix |
| Audacity | data blocks that are only added or removed, never changed | clips named by a hash of their inputs; an edit makes a new clip, undo finds the old one |
| Audacity | every menu command is a registered command that scripts can call too | the command line is the command set; the app calls the same commands |
| Audacity | optional codecs found at run time instead of shipped | FFmpeg as a separate program; without it M4A and WAV still work |
| Audiobook Builder | times as exact units, not sums of floating point seconds | the timeline counts samples at 48 kHz |
| Audiobook Builder | project, import and export are separate; a failed export leaves no broken file | workspace next to the script, export on demand, files written under another name and renamed |

## Marks for speakers, emotion, stress and pauses

Question: can a script carry such marks in its formatting, and does it make sense? Yes, with
limits that depend on the voice model.

| Source | Finding |
| --- | --- |
| Speech Markdown, SSMD | Markdown-like marks for breaks, emphasis and voices exist and read well; they compile to SSML |
| SSML (Cartesia and others) | precise, but unreadable in prose, and local models do not take it |
| ElevenLabs v3, Fish, Mistral | emotion and delivery as tags in brackets inside the text |
| OpenAI speech, Gemini, VoxCPM2 | delivery as a free-text instruction next to the text |
| Fountain | a speaker named at the start of a block is enough for dialogue |
| Podcasting 2.0 | chapters as a JSON file next to the audio |

So the script format ([script-format.md](script-format.md)) uses a speaker at the start of a
paragraph, a direction in braces, Markdown emphasis and bracketed pauses, and each engine gets
them in its own way. Pauses are never left to the model: they are silence in the mix.

### Does a stressed word arrive?

Measured with VoxCPM2, one sentence, three takes per variant: the loudness of the marked word
against its sentence, and its share of the duration.

| Variant | Word against sentence | Share of the duration |
| --- | --- | --- |
| word in capitals | 6.3 dB quieter | 0.09 |
| stress asked for in the instruction | 0.7 dB louder | 0.23 |

Small sample, one sentence, one voice. It was enough to choose the instruction over capitals
for local voices and to say in the app that the result depends on the model.

## Speed

| Measurement | Result |
| --- | --- |
| `speech` command, model loaded per sentence (starting point): prologue, 232 sentences | 82 min, 21 s per sentence |
| Worker with the model kept loaded, demo script, 13 sentences, 41 s of audio | 2.7 to 15.7 s per sentence, median 5.1 s; 104 s in all with listening back |
| Worker with the model kept loaded: the prologue, 232 sentences, 16.7 min of audio | 41 min with listening back, 10.6 s per sentence; 52 sentences were spoken two or three times |
| The same after changing one sentence | 8.6 s |
| Changing one pause in the demo chapter (edit and layout, no synthesis) | 0.5 s |
| `prepare` with a local model through Ollama, one paragraph | 1.4 to 3.5 s |
| Speaking and listening models in one process | 188 s for a sentence, instead of 5 to 16 s; hence two processes |

MacBook Pro M4 Pro, other work running at the same time. At the pace of the prologue a book of
7,400 sentences would take about 22 hours; that is a projection, not a measurement. When the
machine ran out of memory (swap nearly full), single sentences took minutes: 205 s for 8.8 s of
audio, where the usual is about 1.7 s per second of audio.

## Does the prologue sound like the approved sample?

The sample ("B2": four sentences, spoken through the `speech` command) and the same four
sentences from the prologue, compared with a speaker model (WeSpeaker, cosine similarity) and
by length:

| Compared with the sample | Similarity, sentence by sentence | Length of the four sentences |
| --- | --- | --- |
| the sample itself | 1.0 | 28.0 s |
| the prologue from the `speech` command (the same way the sample was made) | 0.89, 0.95, 0.96, 0.83 | 26.9 s |
| the prologue from the worker | 0.85, 0.96, 0.96, 0.82 | 28.3 s |
| different sentences inside the sample | 0.78 to 0.93 | |
| another voice | about 0 | |

The worker is as close to the sample as the old way of making it. A model can say that it is
the same voice at the same pace; whether it sounds right is for a listener to say.

## Checking by listening

Every clip is transcribed and compared with its text. What the first run of the prologue
marked, and what was behind it:

| | Sentences of 232 |
| --- | --- |
| marked in the first run (one listener, spelling compared, pace per word) | 35 |
| of these: the listener wrote a spoken word its own way ("Aylin" as "Eileen", "Lohmar" as "Loma", "bezugsfertige" as "bezugsfähige") | 25 |
| of these: long words, not slow speech ("Digitalisierungsexpertin oder Digitalisierungsexperte") | 7 |
| of these: really wrong (words in round brackets skipped; "Rudi ist ..." spoken as something else) | 2 |
| of these: unusually slow, for a listener to decide | 1 |

What changed because of it:

- Words are compared by how they sound in German, not by how they are spelled.
- A second, different listener (Parakeet) is asked about every clip the first one (Qwen3-ASR)
  does not hear as written. On the 232 clips the first marked 10 and the second 23 for wrong
  words, and only 2 were marked by both: the two that were really wrong. The second listener
  took 22 s for all 232 clips.
- The pace is measured per letter instead of per word. The spread around the usual pace of
  the voice fell from 20 % to 12 %.
- Round brackets go to the local engine as commas.

After that, and with the two wrong sentences spoken again, 3 of 232 sentences are marked, all
for their pace; two of them are short sentences the old rule did not judge at all. One
accepted sentence stays uncertain: "Rot hieß: Problem." was heard as "Hottis Problem" by
three listeners, which sounds alike and passes.

The script made with the `speech` command had no such check: in its prologue "Rudi ist ..."
is followed by words that are not in the text, and the bracketed words are missing as well.

## Music and sound effects (November 2026)

Which model, compared how, and the public rankings: [proposals/0001](proposals/0001-music-and-sound-effects.md),
section 4. Raw clips and scripts: `Dev/evidence/symaira-voice/research-2026-11-23/`. Through
`symsound` itself (worker 0.4.0, M4 Pro, other work running):

| Measurement | Result |
| --- | --- |
| first `compose` after loading, 3 s | 3.9 to 5.8 s |
| further takes of the same length, 3 to 4 s | 1.2 to 1.7 s |
| 30 s of music, looped | 5.4 s, 8.1 s for the whole command |
| loudness of the files, by `symsound` and by FFmpeg's `ebur128` | -16.0 and -16.0, -19.2 and -19.2 LUFS (WAV, M4A); MP3 0.3 LU apart after encoding |
| jump at the seam of a 30 s loop, against the 99th percentile of steps between samples | 0.013 against 0.039 |

The port builds its transformer for one length, so a new length costs a new load (about 2.5 s).

## Shared Symaira code

- `symaira-corekit` (Rust): version output, secret references, language model access.
- `symaira-corekit` (Swift): design system, command line runner, tool finder.
- `symaira-media`: layout of `apple/` (Swift package, generated Xcode project, text lookup).
