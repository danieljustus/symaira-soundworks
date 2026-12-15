//! Client of the local model worker (`symsound-engine`).
//!
//! The worker is a separate program because the models run on MLX, which has
//! no Rust binding. It keeps a model loaded between requests; that is the whole
//! point: loading costs once per run instead of once per sentence. Protocol:
//! one JSON object per line each way, see `contracts/engine-protocol.md`.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::config::Config;
use crate::plan::engine_language;
use crate::synth::SynthRequest;
use crate::voice::LocalVoice;
use crate::voicedesign::DesignSettings;
use crate::{Error, Result};

pub const PROTOCOL: u64 = 2;
pub const ENGINE_NAME: &str = "symsound-engine";

pub struct EngineClient {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
    pub worker_version: String,
}

/// One request for music or a sound effect.
#[derive(Clone, Debug)]
pub struct ComposeRequest<'a> {
    pub text: &'a str,
    pub seconds: f32,
    pub steps: u32,
    pub cfg: f32,
    pub seed: u64,
    pub out: &'a Path,
}

/// A word with its position in a clip, in seconds.
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq)]
pub struct AlignedWord {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

fn engine_error(message: impl Into<String>) -> Error {
    Error::Engine(message.into())
}

impl EngineClient {
    /// Finds the worker: `SYMSOUND_ENGINE`, the configuration, next to this
    /// program, its `libexec` directory, then `PATH`.
    ///
    /// # Errors
    /// Returns an error that names every place that was tried.
    pub fn locate(config: &Config) -> Result<PathBuf> {
        let mut tried = Vec::new();
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(path) = crate::config::env_var("ENGINE") {
            candidates.push(PathBuf::from(path));
        }
        if let Some(path) = &config.engine.path {
            candidates.push(path.clone());
        }
        if let Ok(exe) = std::env::current_exe() {
            let exe = exe.canonicalize().unwrap_or(exe);
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join(ENGINE_NAME));
                candidates.push(dir.join("../libexec/symsound").join(ENGINE_NAME));
            }
        }
        if let Some(paths) = std::env::var_os("PATH") {
            candidates.extend(std::env::split_paths(&paths).map(|dir| dir.join(ENGINE_NAME)));
        }
        for candidate in candidates {
            if candidate.is_file() {
                return Ok(candidate);
            }
            tried.push(candidate.display().to_string());
        }
        tried.truncate(4);
        Err(engine_error(format!(
            "{ENGINE_NAME} not found (tried {}). Build it with `make engine` or set SYMSOUND_ENGINE.",
            tried.join(", ")
        )))
    }

    /// Starts the worker and waits until it answers.
    ///
    /// # Errors
    /// Returns an error when the worker does not start or speaks another protocol.
    pub fn start(path: &Path, log: Option<&Path>) -> Result<Self> {
        let stderr = match log {
            Some(log) => {
                if let Some(dir) = log.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
                }
                crate::audio::clear(log)?;
                Stdio::from(std::fs::File::create(log).map_err(|e| Error::io(log, e))?)
            }
            None => Stdio::null(),
        };
        let mut child = Command::new(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .map_err(|e| engine_error(format!("cannot start {}: {e}", path.display())))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| engine_error("worker has no stdout"))?;
        let mut client = Self {
            child,
            stdin,
            stdout: BufReader::new(stdout),
            next_id: 1,
            worker_version: String::new(),
        };
        let ready = client.read_line()?;
        if ready.get("event").and_then(Value::as_str) != Some("ready") {
            return Err(engine_error(format!(
                "unexpected first message from worker: {ready}"
            )));
        }
        let protocol = ready.get("protocol").and_then(Value::as_u64).unwrap_or(0);
        if protocol != PROTOCOL {
            return Err(engine_error(format!(
                "worker speaks protocol {protocol}, this program speaks {PROTOCOL}. Rebuild both with `make install`."
            )));
        }
        client.worker_version = ready
            .get("worker_version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Ok(client)
    }

    fn read_line(&mut self) -> Result<Value> {
        let mut line = String::new();
        let read = self
            .stdout
            .read_line(&mut line)
            .map_err(|e| engine_error(format!("read failed: {e}")))?;
        if read == 0 {
            let status = self
                .child
                .try_wait()
                .ok()
                .flatten()
                .map_or_else(String::new, |s| format!(" ({s})"));
            return Err(engine_error(format!("worker stopped unexpectedly{status}")));
        }
        serde_json::from_str(line.trim())
            .map_err(|e| engine_error(format!("invalid message from worker: {e}")))
    }

    /// Sends a request and waits for its reply. Progress events are skipped.
    ///
    /// # Errors
    /// Returns the worker's error message when the request failed.
    pub fn call(&mut self, request: Value) -> Result<Value> {
        self.call_with(request, &mut |_| {})
    }

    /// Like [`Self::call`], handing every progress event to `on_event`.
    ///
    /// # Errors
    /// Returns the worker's error message when the request failed.
    pub fn call_with(
        &mut self,
        mut request: Value,
        on_event: &mut dyn FnMut(&Value),
    ) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        request["id"] = json!(id);
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| engine_error("worker is shut down"))?;
        let mut line = serde_json::to_string(&request).map_err(|e| engine_error(e.to_string()))?;
        line.push('\n');
        stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(|e| engine_error(format!("write failed: {e}")))?;
        loop {
            let reply = self.read_line()?;
            if reply.get("event").is_some() {
                on_event(&reply);
                continue;
            }
            if reply.get("id").and_then(Value::as_u64) != Some(id) {
                return Err(engine_error(format!("reply out of order: {reply}")));
            }
            if reply.get("ok").and_then(Value::as_bool) == Some(true) {
                return Ok(reply);
            }
            let message = reply
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            return Err(engine_error(message));
        }
    }

    /// # Errors
    /// Returns an error when the worker does not answer.
    pub fn hello(&mut self) -> Result<Value> {
        self.call(json!({"op": "hello"}))
    }

    /// Synthesises one text with a local voice. Returns the synthesis time in ms.
    ///
    /// # Errors
    /// Returns the worker's error.
    pub fn synth(&mut self, voice: &LocalVoice, request: &SynthRequest<'_>) -> Result<u64> {
        let out = absolute(request.out)?;
        let reference = absolute(&voice.reference)?;
        let mut message = json!({
            "op": "synth",
            "engine": voice.engine,
            "text": request.text,
            "language": engine_language(request.language),
            "ref_audio": reference,
            "timesteps": voice.timesteps,
            "cfg_value": voice.cfg,
            "seed": request.seed,
            "offline": true,
            "out": out,
        });
        if let Some(model) = &voice.model {
            message["model_id"] = json!(model);
        }
        if request.prompt {
            let text = voice.ref_text.as_deref().ok_or_else(|| {
                engine_error("this voice has no transcript of its reference (ref_text)")
            })?;
            message["prompt_audio"] = json!(reference);
            message["prompt_text"] = json!(text);
        }
        if let Some(style) = request.style {
            message["instruct"] = json!(style);
        }
        let reply = self.call(message)?;
        Ok(reply.get("synth_ms").and_then(Value::as_u64).unwrap_or(0))
    }

    /// Synthesises a text from a voice description, without a reference. `settings` gives
    /// the seed (variant), `cfg_value` (strength) and steps.
    ///
    /// # Errors
    /// Returns the worker's error.
    pub fn design(
        &mut self,
        description: &str,
        settings: &DesignSettings,
        text: &str,
        language: &str,
        out: &Path,
    ) -> Result<u64> {
        let reply = self.call(json!({
            "op": "synth",
            "engine": "voxcpm2",
            "text": text,
            "language": engine_language(language),
            "instruct": description,
            "seed": settings.seed(),
            "cfg_value": settings.strength,
            "timesteps": settings.steps,
            "offline": true,
            "out": absolute(out)?,
        }))?;
        Ok(reply.get("synth_ms").and_then(Value::as_u64).unwrap_or(0))
    }

    /// Music or a sound effect from a description, as 32 bit float stereo WAV at `out`.
    /// `progress` gets the fraction while the model is downloaded or loaded. Returns the
    /// generation time in ms.
    ///
    /// # Errors
    /// Returns the worker's error.
    pub fn compose(
        &mut self,
        request: &ComposeRequest<'_>,
        progress: &mut dyn FnMut(f64),
    ) -> Result<u64> {
        let message = json!({
            "op": "compose",
            "engine": crate::sound::ENGINE,
            "variant": crate::sound::VARIANT,
            "text": request.text,
            "seconds": request.seconds,
            "steps": request.steps,
            "cfg": request.cfg,
            "seed": request.seed,
            "out": absolute(request.out)?,
        });
        let reply = self.call_with(message, &mut |event| {
            if let Some(fraction) = event.get("fraction").and_then(Value::as_f64) {
                progress(fraction);
            }
        })?;
        Ok(reply.get("synth_ms").and_then(Value::as_u64).unwrap_or(0))
    }

    /// What a listener hears in a clip. `listener` is one of the worker's
    /// `listeners`; they are different models and make different mistakes.
    ///
    /// # Errors
    /// Returns the worker's error.
    pub fn transcribe(&mut self, wav: &Path, language: &str, listener: &str) -> Result<String> {
        let reply = self.call(json!({
            "op": "transcribe",
            "audio": absolute(wav)?,
            "language": engine_language(language),
            "listener": listener,
            "offline": true,
        }))?;
        Ok(reply
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned())
    }

    /// Finds where each word of `text` is spoken in a clip.
    ///
    /// # Errors
    /// Returns the worker's error.
    pub fn align(&mut self, wav: &Path, text: &str, language: &str) -> Result<Vec<AlignedWord>> {
        let reply = self.call(json!({
            "op": "align",
            "audio": absolute(wav)?,
            "text": text,
            "language": engine_language(language),
            "offline": true,
        }))?;
        let words = reply.get("words").cloned().unwrap_or_else(|| json!([]));
        serde_json::from_value(words).map_err(|e| engine_error(format!("invalid alignment: {e}")))
    }
}

fn absolute(path: &Path) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Error::io(path, e))
}

impl Drop for EngineClient {
    fn drop(&mut self) {
        // Ask politely, then close the pipe; the worker exits at end of input.
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.write_all(b"{\"op\":\"shutdown\"}\n");
        }
        let _ = self.child.wait();
    }
}
