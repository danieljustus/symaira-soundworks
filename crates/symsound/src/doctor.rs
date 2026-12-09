//! `symsound doctor`: is everything in place?

use std::path::PathBuf;

use serde::Serialize;
use serde_json::json;

use symsound_core::audio::has_tool;
use symsound_core::config::{self, Config};
use symsound_core::engine::EngineClient;
use symsound_core::sound;
use symsound_core::voice;

use crate::{CliResult, print_json};

#[derive(Serialize)]
struct Finding {
    name: &'static str,
    /// `ok`, `warn` (works with limits) or `fail` (the main path is blocked).
    state: &'static str,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    hint: Option<String>,
    /// Whether speaking and rendering a script work without it. A `warn` that is not optional
    /// (an empty voice library, no default voice, a cloud voice without a key) needs attention.
    optional: bool,
}

impl Finding {
    fn optional(mut self, optional: bool) -> Self {
        self.optional = optional;
        self
    }
}

/// Nothing fails and every warning is about something optional.
fn ready(findings: &[Finding]) -> bool {
    findings
        .iter()
        .all(|f| f.state == "ok" || (f.state == "warn" && f.optional))
}

fn finding(
    name: &'static str,
    state: &'static str,
    detail: impl Into<String>,
    hint: Option<&str>,
) -> Finding {
    Finding {
        name,
        state,
        detail: detail.into(),
        hint: hint.map(str::to_owned),
        optional: false,
    }
}

/// Where the local models are cached (same rule as the worker's model loader).
pub(crate) fn model_cache() -> PathBuf {
    let root = std::env::var_os("QWEN3_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map_or_else(|| config::home().join("Library/Caches"), PathBuf::from);
    root.join("qwen3-speech/models")
}

pub fn run(json: bool) -> CliResult<()> {
    let mut findings = Vec::new();
    let config = match Config::load() {
        Ok(config) => {
            let path = config::config_dir().join("config.toml");
            let detail = if path.is_file() {
                path.display().to_string()
            } else {
                format!("{} (not there yet, defaults apply)", path.display())
            };
            findings.push(finding("config", "ok", detail, None));
            config
        }
        Err(e) => {
            findings.push(finding(
                "config",
                "fail",
                e.to_string(),
                Some("fix or remove the file"),
            ));
            Config::default()
        }
    };

    match EngineClient::locate(&config) {
        Ok(path) => match EngineClient::start(&path, None)
            .and_then(|mut engine| engine.hello().map(|_| engine.worker_version.clone()))
        {
            Ok(version) => findings.push(finding(
                "engine",
                "ok",
                format!("{} (worker {version})", path.display()),
                None,
            )),
            Err(e) => findings.push(finding(
                "engine",
                "fail",
                e.to_string(),
                Some("rebuild with `make install`"),
            )),
        },
        Err(e) => findings.push(finding(
            "engine",
            "fail",
            e.to_string(),
            Some("run `make install` in the repository"),
        )),
    }

    let cache = model_cache();
    for (name, model, needed, hint) in [
        (
            "model: voice",
            "aufklarer/VoxCPM2-MLX-bf16",
            true,
            "`symsound speak` and `symsound render` download it on first use",
        ),
        (
            "model: listener",
            "aufklarer/Qwen3-ASR-0.6B-MLX-4bit",
            false,
            "`symsound render` downloads it on first use to check clips",
        ),
        (
            "model: aligner",
            "aufklarer/Qwen3-ForcedAligner-0.6B-4bit",
            false,
            "`symsound render` downloads it on first use for word positions",
        ),
    ] {
        let dir = cache.join(model);
        let found = if dir.is_dir() {
            finding(name, "ok", dir.display().to_string(), None)
        } else {
            finding(
                name,
                if needed { "fail" } else { "warn" },
                format!("{model} is not downloaded"),
                Some(hint),
            )
        };
        findings.push(found.optional(!needed));
    }

    let dir = cache.join(sound::MODEL_ID);
    let found = if dir.is_dir() {
        finding(
            "model: sound",
            "ok",
            format!("{} ({})", dir.display(), sound::LICENSE),
            None,
        )
    } else {
        finding(
            "model: sound",
            "warn",
            format!("{} is not downloaded ({})", sound::MODEL_ID, sound::LICENSE),
            Some("`symsound sfx` and `symsound music` download it on first use (about 5 GB)"),
        )
    };
    findings.push(found.optional(true));

    for (tool, purpose, needed) in [
        ("afconvert", "audio conversion", true),
        ("ffmpeg", "chapter marks, MP3, M4B, loudness", false),
        ("textutil", "import of Word, RTF and OpenDocument", false),
        ("pdftotext", "import of PDF (brew install poppler)", false),
    ] {
        let found = has_tool(tool) || std::path::Path::new("/usr/bin").join(tool).is_file();
        let state = if found {
            "ok"
        } else if needed {
            "fail"
        } else {
            "warn"
        };
        findings.push(
            finding(
                "tool",
                state,
                format!("{tool}: {purpose}"),
                (!found).then_some("not found on PATH"),
            )
            .optional(!needed),
        );
    }

    let voices_dir = config::voices_dir();
    match voice::library_names(&voices_dir) {
        Ok(names) if names.is_empty() => findings.push(finding(
            "voices",
            "warn",
            "the voice library is empty",
            Some("symsound voice add <name> --ref recording.wav"),
        )),
        Ok(names) => {
            let default = config.defaults.voice.clone();
            let state = match &default {
                Some(name) if names.contains(name) => "ok",
                Some(_) => "fail",
                None => "warn",
            };
            let hint = match state {
                "fail" => Some("[defaults] voice names a voice that is not in the library"),
                "warn" => {
                    Some("set [defaults] voice in the configuration to speak without --voice")
                }
                _ => None,
            };
            findings.push(finding(
                "voices",
                state,
                format!(
                    "{} ({}), default: {}",
                    names.len(),
                    names.join(", "),
                    default.as_deref().unwrap_or("none")
                ),
                hint,
            ));
        }
        Err(e) => findings.push(finding("voices", "fail", e.to_string(), None)),
    }

    for (name, provider) in &config.providers {
        let state = if provider.api_key.is_some()
            || provider
                .base_url
                .as_deref()
                .is_some_and(|u| u.contains("127.0.0.1") || u.contains("localhost"))
        {
            "ok"
        } else {
            "warn"
        };
        findings.push(finding(
            "provider",
            state,
            format!(
                "{name} ({:?}), key: {}",
                provider.kind,
                if provider.api_key.is_some() {
                    "reference set"
                } else {
                    "none"
                }
            ),
            (state == "warn").then_some("set api_key to a secret reference"),
        ));
    }
    let llm = config.llm.provider.as_deref().unwrap_or("ollama");
    findings.push(
        finding(
            "llm",
            if config.llm.model.is_some() {
                "ok"
            } else {
                "warn"
            },
            format!(
                "{llm}, model: {}",
                config.llm.model.as_deref().unwrap_or("none")
            ),
            config
                .llm
                .model
                .is_none()
                .then_some("set [llm] model, or pass --model to `symsound prepare`"),
        )
        .optional(true),
    );

    let failed = findings.iter().filter(|f| f.state == "fail").count();
    let ready = ready(&findings);
    if json {
        print_json(&json!({
            "result": "doctor",
            "ok": failed == 0,
            "ready": ready,
            "findings": findings,
        }));
    } else {
        for f in &findings {
            let mark = match f.state {
                "ok" => "ok  ",
                "warn" => "warn",
                _ => "FAIL",
            };
            let optional = if f.state == "warn" && f.optional {
                " (optional)"
            } else {
                ""
            };
            out!("{mark}  {:<16} {}{optional}", f.name, f.detail);
            if let Some(hint) = &f.hint {
                out!("      {hint}");
            }
        }
        out!(
            "{}",
            if failed > 0 {
                "Not ready: fix the FAIL lines."
            } else if ready {
                "Ready."
            } else {
                "Not ready yet: see the warn lines that are not optional."
            }
        );
    }
    if failed == 0 {
        Ok(())
    } else {
        Err(crate::other(format!("{failed} check(s) failed")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_voice_library_is_not_ready_but_a_missing_language_model_is() {
        let library = finding("voices", "warn", "the voice library is empty", None);
        let llm = finding("llm", "warn", "ollama, model: none", None).optional(true);
        let tool = finding("tool", "ok", "afconvert: audio conversion", None);
        assert!(!ready(&[tool, library, llm]));
        let llm = finding("llm", "warn", "ollama, model: none", None).optional(true);
        let voices = finding("voices", "ok", "1 (anna), default: anna", None);
        assert!(ready(&[voices, llm]));
        assert!(!ready(&[
            finding("engine", "fail", "not found", None).optional(true)
        ]));
    }
}
