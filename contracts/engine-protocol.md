# Engine protocol, version 2

`symsound` talks to the model worker `symsound-engine` over its standard input
and output. Each side writes one JSON object per line. Requests are answered
strictly in order. Diagnostics go to standard error and are never part of the
protocol.

The worker exists because the models run on MLX, which has no Rust binding.
It keeps a model loaded between requests, so loading is paid once per run.

## Start

The worker prints one line when it is ready:

```json
{"event":"ready","protocol":2,"worker_version":"0.4.0"}
```

A client that reads another `protocol` number must stop and ask for a rebuild.

## Requests

Every request has `op` and may have `id`. The reply repeats both and carries
`ok`. On failure `ok` is `false` and `error` holds a message.

| `op` | Fields | Reply |
|---|---|---|
| `hello` | none | `protocol`, `worker_version`, `engines`, `ops`, `listeners` |
| `load` | `engine`, `model_id`, `offline` | `load_ms`, `model_id` |
| `synth` | see below | `out`, `sample_rate`, `samples`, `audio_seconds`, `synth_ms` |
| `compose` | see below | `out`, `sample_rate`, `channels`, `samples`, `audio_seconds`, `synth_ms`, `model_id` |
| `transcribe` | `audio` (absolute path), `language`, `offline`, `listener` | `text`, `audio_seconds`, `listen_ms` |
| `align` | `audio`, `text`, `language`, `offline` | `words`: list of `text`, `start`, `end` in seconds |
| `unload` | none | |
| `shutdown` | none | the worker exits after the reply |

The worker also exits when its input ends.

### `synth`

| Field | Meaning |
|---|---|
| `text` | Text to speak. Required. |
| `out` | Absolute path of the WAV file to write. Required. The file is written beside the target and renamed, so it is complete or absent. |
| `engine` | `voxcpm2` (the only engine in this version). |
| `language` | `german` or `english`. |
| `ref_audio` | Reference recording: the timbre to clone. |
| `prompt_audio`, `prompt_text` | Recording and its transcript to continue from. Given together or not at all. |
| `instruct` | Direction for the delivery, or the description of a new voice when no reference is given. |
| `timesteps`, `cfg_value`, `max_tokens`, `min_tokens` | Model settings. Defaults: 10, 2.0, 2000, 2. |
| `seed` | Number that fixes the random choices of one synthesis. |
| `model_id`, `offline` | Model to use and whether downloads are forbidden. |

Three ways to use a voice follow from the fields:

* `ref_audio` only: clone the timbre. Directions take effect.
* `ref_audio` plus `prompt_audio` and `prompt_text`: continue the recording. Closest to the reference.
* `instruct` only: a new voice from a description. Each call gives a different voice, so `symsound voice add --design` records one result and uses it as the reference from then on.

### `compose`

Music or a sound effect from a description (Stable Audio 3). Added in version 2.

| Field | Meaning |
|---|---|
| `text` | Description of the sound, in English. Required. |
| `out` | Absolute path of the WAV file to write: 32 bit float, stereo, 44.1 kHz, written beside the target and renamed. Required. |
| `engine` | `sa3` (the only engine for sound in this version). |
| `variant` | `medium-int8` (default). `small-music-int4` is named by speech-swift but not wired there yet. |
| `seconds` | Length, 0.5 to 384. Default 30. |
| `steps`, `cfg` | Sampler steps and guidance. Defaults: 8, 1.0 (what the model was distilled for). |
| `seed` | Number that fixes the random choices. |

The samples are as the model returned them and can exceed full scale; the client sets the
loudness. The model is downloaded on first use; `progress` events (`"op":"compose"`) report it.

## Events

While a model loads, the worker may print progress lines. They carry `event`
and no `id`, and a client skips them:

```json
{"event":"progress","op":"load","fraction":0.4,"message":"Loading weights"}
```

## Workers

`symsound` starts one worker for speaking and a second one for listening and
aligning, and for `sfx` and `music` a worker of its own that only composes. The speech recogniser lowers MLX's buffer cache for the whole
process while it is loaded. Measured on 13 November 2026 on an M4 Pro: with both
models in one process a sentence took 188 s to synthesise, in separate
processes 5 to 16 s.
