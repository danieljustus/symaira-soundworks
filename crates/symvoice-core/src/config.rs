//! User configuration: `~/.config/symvoice/config.toml`.
//!
//! The file never holds a key. `api_key` is a secret reference
//! (`symvault://path`, `keychain://service/account` or the name of an
//! environment variable) that is resolved at the moment of a request.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub defaults: Defaults,
    /// Cloud or self-hosted speech services, used only by voices that name one.
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderConfig>,
    #[serde(default)]
    pub llm: LlmConfig,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EngineConfig {
    /// Path of the `symvoice-engine` worker. Found automatically when unset.
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    /// Voice that reads scripts without a `voice:` entry.
    pub voice: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Any service that implements `POST /audio/speech` like OpenAI does.
    Openai,
    Elevenlabs,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub kind: ProviderKind,
    pub base_url: Option<String>,
    /// Secret reference, never the key itself.
    pub api_key: Option<String>,
    pub model: Option<String>,
}

/// Language model used by `symvoice prepare`. Local Ollama unless changed.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LlmConfig {
    /// Provider from the Symaira registry: `ollama` (default, local), `openai`,
    /// `anthropic`, `openrouter`, `mistral`, `custom` and others.
    pub provider: Option<String>,
    /// Address of the service, for `ollama` on another host or `custom`.
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// Secret reference. Leave unset for a local server.
    pub api_key: Option<String>,
}

/// Directory of the configuration, honouring `SYMVOICE_CONFIG_DIR` and XDG.
#[must_use]
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SYMVOICE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("symvoice");
    }
    home().join(".config").join("symvoice")
}

#[must_use]
pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

#[must_use]
pub fn voices_dir() -> PathBuf {
    config_dir().join("voices")
}

impl Config {
    /// Loads the configuration. A missing file is an empty configuration.
    ///
    /// # Errors
    /// Returns an error when the file exists but cannot be read or parsed.
    pub fn load() -> Result<Self> {
        Self::load_from(&config_dir().join("config.toml"))
    }

    /// # Errors
    /// Returns an error when the file exists but cannot be read or parsed.
    pub fn load_from(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| Error::Config(format!("{}: {e}", path.display())))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(Error::io(path, e)),
        }
    }
}

/// Resolves a secret reference through the shared Symaira resolver:
/// `symvault://path`, `keychain://service/account`, `env://NAME` or `NAME`.
///
/// # Errors
/// Returns an error when the reference cannot be resolved. The message never
/// contains the secret, and a value that looks like a pasted key is refused
/// without being echoed.
pub fn resolve_secret(reference: &str) -> Result<String> {
    let reference = reference.trim();
    let is_env_name = !reference.is_empty()
        && reference
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if !reference.contains("://") && !is_env_name {
        return Err(Error::Config(
            "api_key must be a secret reference (symvault://…, keychain://service/account or an environment variable \
             name in capitals), not the key itself"
                .to_owned(),
        ));
    }
    let value = symaira_core_secretref::resolve(reference, "")
        .map_err(|e| Error::Config(format!("secret reference {reference}: {e}")))?;
    let value = value.trim().to_owned();
    if value.is_empty() {
        return Err(Error::Config(format!(
            "secret reference {reference} resolved to nothing"
        )));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_providers_and_rejects_unknown_keys() {
        let text = r#"
[defaults]
voice = "yan"

[providers.openai]
kind = "openai"
api_key = "symvault://ai/openai"
model = "gpt-4o-mini-tts"

[providers.lokal]
kind = "openai"
base_url = "http://127.0.0.1:8080/v1"
"#;
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.defaults.voice.as_deref(), Some("yan"));
        assert_eq!(config.providers["openai"].kind, ProviderKind::Openai);
        assert!(config.providers["lokal"].api_key.is_none());
        assert!(
            toml::from_str::<Config>("[providers.x]\nkind = \"openai\"\nkey = \"abc\"\n").is_err()
        );
    }

    #[test]
    fn missing_file_is_empty_config() {
        let config = Config::load_from(Path::new("/nonexistent/symvoice/config.toml")).unwrap();
        assert!(config.providers.is_empty());
    }
}
