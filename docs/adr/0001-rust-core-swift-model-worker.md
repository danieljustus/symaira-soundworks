# 0001: Rust core, Swift worker for the models

## Context

The product should be written in Rust where possible and run voice models locally on Apple
silicon. The best local model for German at hand (VoxCPM2) runs on MLX; a maintained Swift
library (soniqo/speech-swift) runs it, a Rust binding of comparable quality does not exist.
The earlier Python script loaded the model for every sentence.

## Decision

Everything except the models is Rust (`symvoice-core`, `symvoice`): script, plan, clip store,
timeline, check, export, edits. The models live in a small Swift program, `symvoice-engine`,
that stays running and answers requests as JSON lines on standard input and output
(`contracts/engine-protocol.md`). The Rust side forbids `unsafe`; there is no linking between
the two, only the protocol.

Speaking and listening use two worker processes. With both models in one process a sentence
took 188 s instead of 5 to 16 s.

## Consequences

- A build needs Rust and Xcode.
- Another engine (a cloud service, another local model) is another implementation of one Rust
  trait; the script and the app do not change.
- The worker can crash or be stopped without taking the rendering state with it: finished
  clips are on disk.
