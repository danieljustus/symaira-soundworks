//! User configuration: `~/.config/symsound/config.toml`.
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
    /// Path of the `symsound-engine` worker. Found automatically when unset.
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
    /// BytePlus Seed TTS 3.0 (`POST /api/v3/text-to-speech/{voice_id}/streaming`).
    Seed,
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

/// Language model used by `symsound prepare`. Local Ollama unless changed.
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

/// A setting from the environment: `SYMSOUND_<name>`, else the name the tool had before it was
/// renamed, `SYMVOICE_<name>`.
// ponytail: the SYMVOICE_ fallback is accepted for one version after the renaming; remove it then.
#[must_use]
pub fn env_var(name: &str) -> Option<std::ffi::OsString> {
    ["SYMSOUND_", "SYMVOICE_"]
        .iter()
        .find_map(|prefix| std::env::var_os(format!("{prefix}{name}")).filter(|v| !v.is_empty()))
}

/// Directory of the configuration, honouring `SYMSOUND_CONFIG_DIR` and XDG. A configuration
/// from before the renaming (`~/.config/symvoice`) is used while the new folder does not exist
/// or holds neither a `config.toml` nor a voice; when both hold data a warning goes to stderr.
#[must_use]
pub fn config_dir() -> PathBuf {
    if let Some(dir) = env_var("CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home().join(".config"), PathBuf::from);
    let (current, former) = (base.join("symsound"), base.join("symvoice"));
    let (dir, both) = choose_config_dir(&current, &former);
    if both {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            eprintln!(
                "warning: both {} and {} hold a configuration or voices; using {}. Move your voices \
                 over or remove the folder you no longer use.",
                current.display(),
                former.display(),
                current.display()
            );
        });
    }
    dir
}

/// A configuration folder holds something of its own: a `config.toml` or at least one voice.
fn has_own_data(dir: &Path) -> bool {
    dir.join("config.toml").is_file()
        || std::fs::read_dir(dir.join("voices")).is_ok_and(|mut entries| {
            entries.any(|e| e.is_ok_and(|e| !e.file_name().to_string_lossy().starts_with('.')))
        })
}

/// Like [`current_or_former`], but an existing folder under the new name that holds nothing of
/// its own does not hide the library under the old name. The flag is true when both hold data.
fn choose_config_dir(current: &Path, former: &Path) -> (PathBuf, bool) {
    let former_has_data = has_own_data(former);
    if former_has_data && !has_own_data(current) {
        (former.to_path_buf(), false)
    } else {
        (current_or_former(current, former), former_has_data)
    }
}

/// `current` unless only `former` exists: data written under the old name stays in use and is
/// never moved behind the user's back.
#[must_use]
pub fn current_or_former(current: &Path, former: &Path) -> PathBuf {
    if !current.exists() && former.is_dir() {
        former.to_path_buf()
    } else {
        current.to_path_buf()
    }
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

[providers.seed]
kind = "seed"
api_key = "symvault://ai/byteplus"
"#;
        let config: Config = toml::from_str(text).unwrap();
        assert_eq!(config.defaults.voice.as_deref(), Some("yan"));
        assert_eq!(config.providers["openai"].kind, ProviderKind::Openai);
        assert_eq!(config.providers["seed"].kind, ProviderKind::Seed);
        assert!(config.providers["lokal"].api_key.is_none());
        assert!(
            toml::from_str::<Config>("[providers.x]\nkind = \"openai\"\nkey = \"abc\"\n").is_err()
        );
    }

    #[test]
    fn former_folder_is_used_until_the_new_one_exists() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("symsound");
        let former = dir.path().join("symvoice");
        assert_eq!(current_or_former(&current, &former), current);
        std::fs::create_dir(&former).unwrap();
        assert_eq!(current_or_former(&current, &former), former);
        std::fs::create_dir(&current).unwrap();
        assert_eq!(current_or_former(&current, &former), current);
    }

    #[test]
    fn an_empty_new_folder_does_not_hide_the_former_library() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("symsound");
        let former = dir.path().join("symvoice");
        std::fs::create_dir_all(former.join("voices/mira")).unwrap();
        std::fs::create_dir_all(current.join("voices")).unwrap();
        std::fs::write(current.join("voices/.DS_Store"), "").unwrap();
        assert_eq!(
            choose_config_dir(&current, &former),
            (former.clone(), false)
        );

        // Once the new folder holds a voice of its own it wins, and both holding data is flagged.
        std::fs::create_dir(current.join("voices/erzaehlerin")).unwrap();
        assert_eq!(
            choose_config_dir(&current, &former),
            (current.clone(), true)
        );

        // Without a former library nothing is flagged.
        std::fs::remove_dir_all(&former).unwrap();
        assert_eq!(choose_config_dir(&current, &former), (current, false));
    }

    #[test]
    fn missing_file_is_empty_config() {
        let config = Config::load_from(Path::new("/nonexistent/symsound/config.toml")).unwrap();
        assert!(config.providers.is_empty());
    }
}
