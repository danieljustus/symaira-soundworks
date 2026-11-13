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
| The same after changing one sentence | 8.6 s |
| Changing one pause in the demo chapter (edit and layout, no synthesis) | 0.5 s |
| `prepare` with a local model through Ollama, one paragraph | 1.4 to 3.5 s |
| Speaking and listening models in one process | 188 s for a sentence, instead of 5 to 16 s; hence two processes |

MacBook Pro M4 Pro, other work running at the same time. At the median a book of 7,400
sentences would take about ten and a half hours; that is a projection, not a measurement.

## Shared Symaira code

- `symaira-corekit` (Rust): version output, secret references, language model access.
- `symaira-corekit` (Swift): design system, command line runner, tool finder.
- `symaira-media`: layout of `apple/` (Swift package, generated Xcode project, text lookup).
