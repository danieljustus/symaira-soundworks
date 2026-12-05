# The speech script

A speech script is a Markdown file, usually named `<title>.voice.md`. Plain prose without any
mark is a valid script: headings become chapters, paragraphs are spoken sentence by sentence
with the usual pauses. Marks are added only where the delivery should differ.

`symsound check <script>` shows what a script will become, with warnings for marks that the
chosen voice cannot act on.

## Head

Optional, in YAML between two `---` lines. An unknown key is an error, so a typo does not
pass silently.

```yaml
---
title: Bezugsfertig um drei
author: Daniel Justus
cover: umschlag.png      # artwork, relative to this script
narrator: Erzählerin      # album artist and composer in the export
language: de            # de (default) or en
voice: erzaehler        # reads everything without a speaker mark
voices:                 # names used in this script -> voices in the library
  anna: mira
pause:                  # the usual pauses; all optional
  sentence: 200ms
  paragraph: 500ms
  heading: 1s           # after a heading
  chapter: 1.5s         # before a chapter heading
  scene: 1.5s           # at a scene break
  start: 300ms          # silence at the start of a chapter
  end: 800ms            # and at its end
lexicon:                # how to say a word, used for speaking only
  PMS: P M S
speak_headings: true    # false: headings mark chapters but are not spoken
---
```

The defaults for `sentence` (0.2 s) and `paragraph` (0.5 s) are the values approved by ear for
German narration.

`cover:` names an image next to the script (a path such as `bilder/umschlag.png` works too).
`export` crops it to a square, caps it at 1600 px and attaches it to M4B, M4A and MP3; WAV has no
place for it. `narrator:` is written as album artist and composer, so players show the credits.
Neither key changes how the script is spoken or names a clip. `check` warns when the cover is
missing or not an image, and `export` stops with that message before it encodes. `--acx` ignores
both: Audible takes artwork separately.

## Marks

### Speaker

```markdown
@anna: „Wir brauchen einen Plan.“
```

At the start of a paragraph. The name is a key of `voices` or a voice of the library. The
speaker reads the whole paragraph; the next paragraph without a mark is read by `voice` again.

`symsound prepare --cast` asks a language model to add `@name:` to paragraphs that are pure
dialogue. Code checks every paragraph against the original, so not one word may change. A
paragraph that mixes speech and narration stays with the narrator and is listed in the outcome,
as is any paragraph the model left without a mark. Names are mapped onto one roster: `Mr. Holmes`
and `HOLMES` both become `@holmes:`. With `--json`, the outcome lists the names found and the
unattributed lines. Running `--cast` again on its own output changes nothing.

### Direction

```markdown
@anna {leise, besorgt}: „Wir brauchen einen Plan.“
Er zögerte. {schneller, aufgeregt} Dann rannte er los.
```

Free text in the language of the script, in braces. It applies from where it stands to the end
of the paragraph. Local voices, OpenAI-compatible services and Seed TTS 3.0 take it as an
instruction to the model; ElevenLabs takes it as an audio tag (known German tag names are mapped
to their English equivalents).

A cloned voice normally continues its reference recording, which is closest to the original.
With a direction it clones the timbre only, so that the direction can take effect. That can
sound slightly different; `check` counts these sentences.

### Stress

```markdown
Und zwar **heute**.     strong
Und zwar *heute*.       light
```

Strong stress reaches the voice in the way that works for it: as a request in the instruction
for VoxCPM2, OpenAI-compatible services and Seed TTS 3.0, as capitals for ElevenLabs. Light stress is kept in
the script and shown in the app, but no current engine speaks it differently; `check` says so.

### Pause

```markdown
„Wir brauchen einen Plan.“ [700ms] „Und zwar heute.“

[2s]
```

`[700ms]`, `[1.5s]` or `[1,5 s]`. Between sentences it replaces the usual pause at that place.
On a line of its own it replaces the pause between two paragraphs. Pauses are exact: they are
silence in the mix, not something the model is asked for. Changing one costs no synthesis.

### Chapters and scenes

```markdown
# Erstes Kapitel

***
```

A heading starts a chapter: spoken (unless `speak_headings: false`), a chapter mark in M4A and
M4B, a file of its own with `--split`. `***` is a scene break with a longer pause.

### Music, ambience and sound effects

```markdown
[music: calm piano and warm strings, slow, unobtrusive]

Am Montagmorgen stand das Projekt bereits auf der Kippe.

[sfx: heavy wooden door creaks open {4s}]
[ambience: rain on a window, distant thunder {-6dB}]
[sfx: knock on a door ~ {take 2}]

[music: stop]
```

On a line of its own, a word and a colon in brackets, then a description in English (the model's
text encoder reads English).

| Mark | Meaning |
| --- | --- |
| `[music: …]` | a bed from here to the next `[music: …]`, `[music: stop]` or the end of the chapter |
| `[ambience: …]` | a second bed (rain, a hall, a crowd); music and ambience can run together |
| `[sfx: …]` | a sound at this place; the speech waits for it |
| `[sfx: … ~]` | the same sound under the next sentence instead |
| `[music: stop]`, `[ambience: stop]` | ends the bed with a fade |

Settings in braces after the description, separated by commas: a length (`{4s}`; 4 s for an
effect and 30 s for a bed unless set, the bed loops to its end), a level against the usual one
(`{-6dB}`, between -60 and +20) and a version (`{take 2}`; the same description, length and
version always give the same sound). Beds are turned down while someone speaks. A chapter with
marks is mixed in stereo; one without stays mono.

### Audio tags

```markdown
[laughs] Das war knapp. [sighs] Also gut.
[lacht] Das war knapp. [seufzt] Also gut.
```

Text in brackets that is not a length and does not start with `music:`, `ambience:` or `sfx:` is
an audio tag. Tags are English, whatever language is spoken, because every engine that performs
them reads English. A German name works as well and means the same tag: both lines above give
the same recording. The list is the one Seed TTS 3.0 documents, 82 tags, with German names in
`crates/symsound-core/src/tags.rs`:

| Kind | Holds | Examples (German name) |
| --- | --- | --- |
| Emotion | until the next tag | `[happy]` (`fröhlich`), `[worried]` (`besorgt`), `[sarcastic]` (`sarkastisch`) |
| Delivery | until the next tag | `[whispering]` (`flüsternd`), `[slow]` (`langsam`), `[panting]` (`keuchend`) |
| Vocal sound | once, where it stands | `[laughs]` (`lacht`), `[sighs]` (`seufzt`), `[clears throat]` (`räuspert sich`) |

Voices that understand tags (ElevenLabs v3, Seed TTS 3.0) get the English name. A tag in neither list is kept
and handed on as written, with a warning, since an engine with a fixed list leaves it out. Voices
without tags (VoxCPM2, OpenAI-compatible) leave every tag out, with a warning; for the delivery
of a whole paragraph use a direction in braces.

## Why this format

It had to be writable by hand, by a language model and by the app, and stay readable as a text.
SSML is none of the three for prose. Speech Markdown and Fountain were the closest relatives
([research.md](research.md)); this format keeps their best ideas (Markdown emphasis, bracketed
pauses, a speaker at the start of a paragraph) and adds positions: every mark remembers its
place in the file, so `symsound edit` and the app change one pause or one stress without
rewriting anything else.
