//! Symaira Soundworks core: turns a speech script into audio, and descriptions into music and
//! sound effects ([`sound`]).
//!
//! The pipeline is deliberately linear and every stage has a plain data result:
//!
//! 1. [`script`] parses a `.voice.md` file into chapters and paragraphs and keeps
//!    the source position of every piece, so later edits hit the right bytes.
//! 2. [`plan`] cuts paragraphs into sentence-sized segments, resolves the voice of
//!    each one and derives a content key. The key names the audio clip on disk.
//! 3. [`render`] synthesises missing clips through a [`synth::Synth`] backend and
//!    lays clips and pauses out on a sample-exact timeline.
//! 4. [`export`] encodes the mix with chapters.
//!
//! Clips are immutable and content addressed: changing a pause never costs a
//! synthesis, changing one sentence costs exactly one.

pub mod audio;
pub mod config;
pub mod edit;
pub mod engine;
pub mod export;
pub mod import;
pub mod plan;
pub mod prepare;
pub mod provider;
pub mod render;
pub mod script;
pub mod sound;
pub mod soundlist;
pub mod soundmix;
pub mod split;
pub mod synth;
pub mod tags;
pub mod verify;
pub mod voice;
pub mod voicedesign;
pub mod voicefile;
pub mod words;

use std::path::PathBuf;

/// Sample rate of every clip, mix and timeline position.
pub const SAMPLE_RATE: u32 = 48_000;

/// Version of the JSON documents this crate writes (`plan`, `timeline`, events).
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("script line {line}: {message}")]
    Script { line: usize, message: String },
    #[error("front matter: {0}")]
    FrontMatter(String),
    #[error("voice '{name}': {message}")]
    Voice { name: String, message: String },
    #[error("config: {0}")]
    Config(String),
    #[error("audio {path}: {message}")]
    Audio { path: PathBuf, message: String },
    #[error("engine: {0}")]
    Engine(String),
    #[error("provider '{provider}': {message}")]
    Provider { provider: String, message: String },
    #[error("{tool}: {message}")]
    Tool { tool: String, message: String },
    #[error("import: {0}")]
    Import(String),
    #[error("edit: {0}")]
    Edit(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }

    pub fn audio(path: impl Into<PathBuf>, message: impl Into<String>) -> Self {
        Self::Audio {
            path: path.into(),
            message: message.into(),
        }
    }
}

/// Milliseconds to samples at [`SAMPLE_RATE`]. Exact: 48 samples per millisecond.
#[must_use]
pub const fn ms_to_samples(ms: u32) -> u64 {
    ms as u64 * (SAMPLE_RATE as u64 / 1000)
}

/// Samples to seconds, for display only. Positions stay integers everywhere else.
#[must_use]
pub fn samples_to_seconds(samples: u64) -> f64 {
    samples as f64 / f64::from(SAMPLE_RATE)
}
