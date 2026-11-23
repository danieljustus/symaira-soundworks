# Music and sound effects

> **Status:** accepted 23 November 2026 (Daniel): name Symaira Soundworks, command `symsound`.
> All stages are built: single sounds (`symsound sfx`, `symsound music`), lists (`--list`),
> sound marks in scripts with ducking and a stereo mix, and the sound lane, inspector and
> trial window of the app.
> **Depends on:** nothing outside this repository.
> **Produces:** code in stages; every stage is useful on its own.

## 1. Why

A script can only be spoken today. An agent that produces an audiobook or a podcast with
`symvoice` has to fetch music and sound effects somewhere else, cut them in by hand and lose
the property that makes this tool worth using: a changed sentence costs one clip, not a new
production. The same agent working on a game (Burgdonner: cannons, walls, siege music) needs
single sound files, not a script.

So the tool should make music and sound effects from a description, locally, the same way it
makes speech: named by a hash, made again only when what decides their sound changes, and
usable by an agent through the command line with `--json`.

## 2. What it does

### Must support

| Capability | Why |
| --- | --- |
| One sound from a description: `symsound sfx "heavy wooden door creaks open" --seconds 4` | game assets, quick tests, the smallest useful step |
| Several takes of one sound (`--takes 4`) and a seed | the first result is often not the best; a chosen take must be reproducible |
| A list of sounds in one file, rendered into a folder with a manifest | an agent sets up all sounds of a game level in one call; only changed entries are made again |
| Music that loops without a click (`--loop`) | background music in games |
| Sound marks in a script: a music or ambience bed, and a sound effect at a place | audiobook and podcast production |
| Music under speech is turned down while someone speaks (ducking) | a bed that does not fight the voice |
| Loudness of every generated clip set to a target, peaks limited | the model returns anything from -19 to -11 LUFS with peaks at 0 dBFS (measured, section 4) |

### Stays out of scope (with reasons)

| Capability | Reason |
| --- | --- |
| Songs with sung lyrics | needs another model (ACE-Step 1.5: MIT, Python only, no Swift port); ranks below the chosen model for instrumental music (section 4); a proposal of its own if wanted |
| Sound for a video (video to audio) | another kind of model (MMAudio, HunyuanVideo-Foley); no video anywhere in this tool |
| Image and video generation | another domain: other models, an interface without a waveform, another worker. Not a reason to build it into this tool |
| Cloud music and sound services (ElevenLabs, Suno) | possible later as another engine behind the same trait, as with cloud voices; not needed to be useful |
| Editing recorded music, stems | speech-swift has separation (Open-Unmix); nobody asked for it |

### Explicitly not: a media player

This makes sound. Playing, collecting or streaming music and audiobooks is Symaira Media.
Whatever the product is called (section 8), its description starts with "make".

## 3. Delivery model

Everything is a command of `symsound` first, as the rules in `AGENTS.md` ask; the app uses the
same commands later. Two verbs, because an agent should not have to guess a flag: `sfx` (short,
default 5 s) and `music` (default 30 s, can loop). Both use the same model.

```sh
symsound sfx "medieval cannon fires, heavy boom, stone wall crumbles" --seconds 5 -o cannon.wav
symsound music "calm piano and warm strings, slow" --seconds 60 --loop -o bed.m4a
symsound sfx --list burgdonner.sounds.md --out assets/sounds/   # stage 2: manifest.json beside the files
```

In a script, three new marks. Brackets already hold pauses (`[700ms]`) and audio tags
(`[lacht]`); a word and a colon at the start keep the new marks apart from both.

```markdown
[music: calm piano and warm strings, slow, unobtrusive]

Am Montagmorgen stand das Projekt bereits auf der Kippe.

[sfx: heavy wooden door creaks open]

@anna: „Wir brauchen einen Plan.“

[ambience: rain on a window, distant thunder]
[music: stop]
```

| Mark | Meaning |
| --- | --- |
| `[music: …]` on a line of its own | a bed from here to the next `[music: …]`, `[music: stop]` or the end of the chapter, under the speech, ducked |
| `[ambience: …]` | the same for a second bed (rain, a hall, a crowd); music and ambience can run together |
| `[sfx: …]` | a sound at this place; the speech waits for it. `[sfx: … ~]` lays it under the next sentence instead |
| `{…}` after the description | settings: `{-6dB}`, `{4s}`, `{take 2}` |

A text in brackets that starts with `music:`, `ambience:` or `sfx:` was an audio tag until now
and is a sound mark from then on. No example or test script uses such a tag.

## 4. Models and the evidence for them

### One model for speech, one for music and sound effects

| Option | For | Against | Verdict |
| --- | --- | --- | --- |
| Keep VoxCPM2 for speech, add a second model for music and sound effects | each is the best fit at hand; no approved voice changes | two models, two processes | **chosen** |
| One model for speech, music and sound (MiDashengLM-Gen, UniMoE-Audio, UniSonate, AudioCALM) | one download | research models from 2026, none with a Swift port or voice cloning in German close to VoxCPM2; changing the speech model makes every clip and every approved voice unused | rejected |
| A separate model for music and another for sound effects | each the best of its kind | three models; the measured music-and-sound model is good at both (below) | rejected for now; a second sound-effect engine stays possible behind the same op |

Speaking and listening already run in two processes because MLX in one process slowed a
sentence from 5 to 16 s to 188 s (ADR 0001). The sound model gets a third process of the same
worker binary, started only when something is to be made, and a render makes all speech
before any sound, so the voice model can be gone before the sound model loads.

### The chosen model: Stable Audio 3 Medium

It is already in the pinned dependency: speech-swift 0.0.29 carries `StableAudio3MusicGen`
(MLX, int8 by default), the same library the worker uses for VoxCPM2. No new dependency, no
Python. The Small SFX variant is named in speech-swift but not yet wired; Medium does both.

Measured on 23 November 2026, MacBook Pro M4 Pro, through the `speech compose` command of the
same library (seed 7, 8 steps, other work running):

| Clip | Length | Generation | Loudness | Peak |
| --- | --- | --- | --- | --- |
| cannon, wall crumbles | 5 s | 12.2 s (first run, after download) | -18.8 LUFS | -0.3 dBFS |
| sword clash | 3 s | 2.6 s | -19.0 LUFS | -0.7 dBFS |
| castle door creaks | 4 s | 2.5 s | -17.0 LUFS | -4.6 dBFS |
| medieval battle music | 30 s | 5.7 s | -10.6 LUFS | 0.0 dBFS |
| calm audiobook bed | 30 s | 5.8 s | -19.4 LUFS | -1.8 dBFS |

44.1 kHz stereo, peak memory 6.7 GB, 5.2 GB on disk, no Hugging Face login (the MLX
bundle `aufklarer/Stable-Audio-3-DiT-Medium-MLX-8bit` is not gated). The spectra show what was
asked for (an attack and decay for the cannon, a ringing partial for the sword, rhythmic hits
in the battle music); whether they sound right is for a listener to say. The loudness spread is
why every clip is normalised (section 2).

Licence: Stability AI Community License. Free, also commercially, for a person or company
below 1 million US dollars of yearly revenue; the outputs belong to the user. The text encoder
(T5Gemma) comes under the Gemma terms. Trained on licensed (AudioSparx) and Creative Commons
(Freesound) recordings. Whether commercial use needs a registration with Stability AI is to be
checked before a release that advertises it.

### Compared: MOSS-SoundEffect v2.0 for sound effects

Apache 2.0, 1.3B, 48 kHz mono, up to 30 s, sound effects only. There is no port in
speech-swift; the community MLX port (xocialize/moss-soundeffect-mlx, Python, one star, last
change June 2026, a Swift port in a separate repository) was run with its published 4-bit
weights (`mlx-community/MOSS-SoundEffect-v2.0-4bit`, 6.4 GB) and its defaults (100 steps,
guidance 4.0, seed 7). It needed two packages its manifest does not name (`mlx-lm`, `ftfy`).
The CLAP column is the similarity of the clip to its own description
(`laion/larger_clap_general`), a rough measure of whether the clip is what was asked for, not of
how good it sounds; every clip of both models was closest to its own description.

| Clip | Stable Audio 3: time, CLAP | MOSS v2 (4 bit): time, CLAP, loudness, peak |
| --- | --- | --- |
| cannon, wall crumbles, 5 s | 12.2 s, 0.31 | 319 s, 0.21, -9.2 LUFS, 0.0 dBFS |
| sword clash, 3 s | 2.6 s, 0.48 | 358 s, 0.47, -11.7 LUFS, +0.5 dBFS (clipped) |
| castle door creaks, 4 s | 2.5 s, 0.47 | 389 s, 0.30, -17.0 LUFS, 0.0 dBFS |

MOSS peaked at 18.8 GB of memory on a Mac with 24 GB and other work running, so part of its
time is memory pressure; its own report gives 45 s per clip on an M5 Max with 128 GB. Either
way it is slower by one to two orders of magnitude here, not closer to what was asked for on
these three prompts, mono, and would add Python or an unproven Swift port. Three prompts are
too few to say which model sounds better; they are enough not to add MOSS now. It stays the
candidate for a second sound-effect engine if listening to Stable Audio 3 shows a gap, or when
speech-swift ports it.

### Public rankings

There is no public arena for sound effects (AI LIVE, November 2026, says so as well). For music
and speech:

| Board | What it measures | What it says here |
| --- | --- | --- |
| Artificial Analysis, AA-Music-Instrumental v1.1 | blind votes of chosen listeners | Stable Audio 3 Medium 996 (rank 14 of 19), next to MiniMax Music 3.0 (1000, anchor) and Eleven Music v2.5 (1001); Suno v6 leads with 1148 |
| Music Arena (CMU), instrumental, to 31 July 2026 | open blind votes | Stable Audio 3 Medium second with 1333, behind Lyria 3 Pro (1394); ACE-Step 1.5 Turbo 894, MusicGen Medium 838 |
| Artificial Analysis, AA-Music-Vocal v1.1 | songs with singing | only closed models (ACE Music v1, Suno v6, Mureka) |
| Artificial Analysis Speech Arena | blind votes, English | open-weights board led by Fish Audio Drama 3; VoxCPM2 is not listed |
| TTS Arena V2 (Hugging Face) | open blind votes, own boards per language including German | for checking a voice model in German |
| Open TTS Leaderboard (Hugging Face), German | word error rate, speed, speaker similarity, no listening | VoxCPM2 rank 9 with 2.27 % WER; it measures intelligibility, not how a voice sounds |

Measures used in papers: for sound, FAD, KL and CLAP score on AudioCaps, FoleyBench (video to
audio) and AudioScape-TTA; for music, FAD and CLAP on MusicCaps and SongEval; for speech, WER and
speaker similarity on Seed-TTS-eval.

## 5. Dependencies

- None outside the repository. speech-swift stays at 0.0.29; Stable Audio 3 is in that version.
- Engine protocol version 2: a new op `compose` (`text`, `out`, `engine: "sa3"`, `variant`,
  `seconds`, `steps`, `cfg`, `seed`, `model_id`, `offline`; reply `out`, `sample_rate`,
  `channels`, `samples`, `audio_seconds`, `synth_ms`). The client already stops on another
  protocol number, so an old worker fails loudly. Both sides change together.
- The workspace is mono, 16 bit, 48 kHz (`audio.rs`). Sound clips are kept as stereo 48 kHz
  (resampled from 44.1 kHz when they are written), and a chapter with a bed is mixed in stereo.
  A script without sound marks is mixed and exported exactly as now, so ACX exports do not
  change.
- Hashes: sound clips get their own key (engine, model, variant, description, length, steps,
  guidance, seed, take) in their own folder. The keys of speech clips do not change; no
  existing clip becomes unused.

## 6. Stages

### Stage 0: the name

Symaira Soundworks, `symsound`. Repository, crates, binary, worker, configuration folder,
workspace folder, environment prefix, app name and texts in one change. The old names are
accepted for one version: `SYMVOICE_*` variables, `~/.config/symvoice` and `<name>.symvoice/`
workspaces are used when the new ones do not exist yet, and `make install` leaves a `symvoice`
link to `symsound`. Scripts keep the `.voice.md` ending: they are still voiced scripts, and no
user file has to be renamed. Before anything else, because it touches every later file.

### Stage 1: single sounds

- Worker op `compose`, protocol 2, third worker process.
- `symsound sfx` and `symsound music` with `--seconds`, `--takes`, `--seed`, `--loop` (music),
  `-o` (WAV, M4A; MP3 with FFmpeg), loudness target, `--json`.
- `symsound doctor` reports the sound model and its licence.
- What ships: Burgdonner can get its sounds; an agent can make a bed and lay it under an
  export by hand.

### Stage 2: lists

- `symsound sfx --list file.sounds.md` (and `music --list`): one entry per sound (name, description, length, kind,
  takes), a folder of files and `manifest.json`; only changed entries are made again; `clean`
  lists unused sound clips.
- What ships: all sounds of a game or a series in one versioned file.

### Stage 3: sound in scripts

- The three marks in `script.rs` and `plan.rs`, sound clips in the timeline, ducking, stereo
  mix when needed; `check` lists the marks, `edit` changes a description, length, level or take.
- What ships: an audiobook or podcast with music and effects from one script.

### Stage 4: the app

- A sound lane under the track (beds as bars, effects as markers), an inspector for a mark, a
  window to try a description and keep a take.

### Later (own proposals)

- Songs with lyrics; a cloud engine for music and effects; a second sound-effect engine if the
  comparison in section 4 or later listening asks for it.

## 7. What this replaces and what it does not

Replaces nothing. Does not change speaking, listening, the clips of speech, the script format
for scripts without the new marks, or exports of such scripts.

## 8. Open questions

1. **Name.** Decided: Symaira Soundworks (`symsound`). The candidates that were weighed:

   | Name | For | Against |
   | --- | --- | --- |
   | Symaira Soundworks (`symsound`), chosen | says making, not playing; covers speech, music and effects | longer than one word |
   | Symaira Voice (keep) | no renaming; sound is an addition to spoken scripts | a game developer does not look for sound effects in a tool called Voice |
   | Symaira Sound (`symsound`) | covers speech, music and effects; one word like the other products | "Sound" alone can read like a player; the description has to start with "make" |
   | Symaira Sound Studio | says "production" | "Sound Studio" is an established Mac audio editor (Felt Tip, Mac App Store); "Studio" is already the name of the app's main view |
   | Symaira Studio | room for images and video | a name without a core; images and video are not planned here (section 2) |

   The tool is not released, so a renaming cost least now.
2. **Effects under speech.** Decided: `[sfx: …]` waits by default; `~` lays it under the next
   sentence. In the first real script (a door before a sentence, a cannon under one) the wait was
   what a door needs and `~` what a distant boom needs.
3. **Registration with Stability AI** for commercial use, before a release that advertises it.

## 9. Revisions to existing documents when accepted

- [x] `README.md`: what the tool makes, the `music` and `sfx` commands, the model and its licence, download size.
- [x] `docs/script-format.md`: the three marks; audio tags no longer start with `music:`, `ambience:`, `sfx:`.
- [x] `contracts/engine-protocol.md`: version 2, op `compose`, the third worker.
- [x] `docs/adr/0004-…`: one model for speech, one for sound, three processes.
- [x] `docs/research.md`: the measurements of section 4.
- [x] `AGENTS.md`: sound clips are hashed like speech clips.
- [ ] `../docs/product-boundaries.md` (workspace) if the name or the product description changes.
