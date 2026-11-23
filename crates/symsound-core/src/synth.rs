//! The seam between the pipeline and whatever produces sound.

use std::path::Path;

use crate::config::Config;
use crate::engine::{ComposeRequest, EngineClient};
use crate::voice::{Backend, Voice};
use crate::{Error, Result};

/// One synthesis job. The result is a WAV file at `out`.
pub struct SynthRequest<'a> {
    pub voice: &'a Voice,
    /// Text as the engine should read it.
    pub text: &'a str,
    /// `de` or `en`.
    pub language: &'a str,
    pub style: Option<&'a str>,
    /// Continue the reference recording (local voices with a transcript).
    pub prompt: bool,
    pub seed: u64,
    pub out: &'a Path,
}

pub trait Synth {
    /// Writes the audio for `request` and returns the time it took in ms.
    ///
    /// # Errors
    /// Returns an error when no audio could be produced.
    fn synth(&mut self, request: &SynthRequest<'_>) -> Result<u64>;

    /// Transcribes a clip for checking, or `None` when this backend cannot listen.
    ///
    /// # Errors
    /// Returns an error when listening is available but failed.
    fn transcribe(&mut self, _wav: &Path, _language: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// What a second, different listener hears, or `None` without one. Asked
    /// only about clips the first listener does not hear as written: one
    /// listener alone misspells names and mishears rare words.
    ///
    /// # Errors
    /// Returns an error when the second listener is available but failed.
    fn second_opinion(&mut self, _wav: &Path, _language: &str) -> Result<Option<String>> {
        Ok(None)
    }

    /// Makes music or a sound effect from a description, or `None` when this backend cannot.
    /// Returns the time it took in ms.
    ///
    /// # Errors
    /// Returns an error when composing is available but failed.
    fn compose(&mut self, _request: &ComposeRequest<'_>) -> Result<Option<u64>> {
        Ok(None)
    }
}

/// The real thing: local voices go to the worker, provider voices over HTTP.
/// Workers start on first use and stay loaded until the studio is dropped.
///
/// Speaking and listening run in two worker processes on purpose. The speech
/// recogniser lowers MLX's process-wide buffer cache while it is loaded, and
/// with that limit in place the voice model took minutes instead of seconds
/// per sentence (measured 188 s against 7 to 15 s). Separate processes keep
/// each model at its own speed.
pub struct Studio {
    config: Config,
    voice: Option<EngineClient>,
    ear: Option<EngineClient>,
    /// Music and sound effects. Started only after the voice and the ear are gone, so two
    /// models never share the memory of the Mac.
    composer: Option<EngineClient>,
    agent: Option<ureq::Agent>,
    /// Where the workers' diagnostics go.
    engine_log: Option<std::path::PathBuf>,
}

impl Studio {
    #[must_use]
    pub fn new(config: Config, engine_log: Option<std::path::PathBuf>) -> Self {
        Self {
            config,
            voice: None,
            ear: None,
            composer: None,
            agent: None,
            engine_log,
        }
    }

    fn start(&self, role: &str) -> Result<EngineClient> {
        let path = EngineClient::locate(&self.config)?;
        let log = self
            .engine_log
            .as_ref()
            .map(|log| log.with_extension(format!("{role}.log")));
        EngineClient::start(&path, log.as_deref())
    }

    /// The worker that speaks, started on first use.
    ///
    /// # Errors
    /// Returns an error when the worker cannot be found or started.
    pub fn engine(&mut self) -> Result<&mut EngineClient> {
        if self.voice.is_none() {
            self.composer = None;
            self.voice = Some(self.start("voice")?);
        }
        self.voice
            .as_mut()
            .ok_or_else(|| Error::Engine("not started".to_owned()))
    }

    /// The worker that listens and aligns, started on first use.
    ///
    /// # Errors
    /// Returns an error when the worker cannot be found or started.
    pub fn ear(&mut self) -> Result<&mut EngineClient> {
        if self.ear.is_none() {
            self.composer = None;
            self.ear = Some(self.start("ear")?);
        }
        self.ear
            .as_mut()
            .ok_or_else(|| Error::Engine("not started".to_owned()))
    }
}

impl Synth for Studio {
    fn synth(&mut self, request: &SynthRequest<'_>) -> Result<u64> {
        match &request.voice.backend {
            Backend::Local(local) => self.engine()?.synth(local, request),
            Backend::Provider(provider) => {
                let agent = self.agent.get_or_insert_with(crate::provider::agent);
                crate::provider::synth(agent, provider, request)
            }
        }
    }

    fn transcribe(&mut self, wav: &Path, language: &str) -> Result<Option<String>> {
        self.ear()?.transcribe(wav, language, "qwen3").map(Some)
    }

    fn second_opinion(&mut self, wav: &Path, language: &str) -> Result<Option<String>> {
        self.ear()?.transcribe(wav, language, "parakeet").map(Some)
    }

    fn compose(&mut self, request: &ComposeRequest<'_>) -> Result<Option<u64>> {
        if self.composer.is_none() {
            // Dropping a worker shuts it down and frees its model.
            self.voice = None;
            self.ear = None;
            self.composer = Some(self.start("sound")?);
        }
        let composer = self
            .composer
            .as_mut()
            .ok_or_else(|| Error::Engine("not started".to_owned()))?;
        composer.compose(request, &mut |_| {}).map(Some)
    }
}
