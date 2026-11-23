# 0004: One model for speech, one for music and sound effects

## Context

Symaira Soundworks makes music and sound effects as well as speech (proposal
[0001](../proposals/0001-music-and-sound-effects.md)). Models that do speech, music and sound in
one exist as research (2026), but none has a Swift port or clones a German voice as well as
VoxCPM2, and changing the speech model would make every clip and every approved voice unused.
Stable Audio 3 Medium is in the speech-swift version already pinned and does music and sound
effects; measured on an M4 Pro it makes 3 s of sound in 2.5 s and 30 s of music in 5.7 s, with a
peak memory of 6.7 GB. MOSS-SoundEffect v2 (Apache 2.0) was compared and was slower by one to two
orders of magnitude with no better match to the descriptions.

## Decision

VoxCPM2 stays the speech model. Stable Audio 3 Medium (int8) makes music and sound effects,
through a new worker op `compose` (protocol version 2). Composing runs in a worker process of its
own, as listening already does (ADR 0001): the measured slowdown of two MLX models in one process
is not risked again.

## Consequences

- One more download of about 5 GB, on first use of `sfx` or `music`.
- Stability AI Community License: free below USD 1 million of yearly revenue; outputs belong to
  the user. `symsound doctor` names it.
- Sound is stereo at 44.1 kHz and is not part of the mono 48 kHz workspace until scripts carry
  sound marks (stage 3 of the proposal).
- A second sound engine (MOSS-SoundEffect, a cloud service) fits behind the same op.
