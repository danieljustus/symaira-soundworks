//! Voices: who speaks, and through which engine.
//!
//! A voice is defined inline in a script's front matter or once in the voice
//! library (`~/.config/symsound/voices/<name>/voice.toml`) and then used by
//! name. A local voice is a reference recording, ideally with its transcript.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::config::{Config, ProviderKind};
use crate::{Error, Result};

pub const DEFAULT_ENGINE: &str = "voxcpm2";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
pub enum VoiceSpec {
    /// Name of a voice in the library.
    Library(String),
    Inline(Box<VoiceDef>),
}

/// How a local voice uses its reference recording.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CloneMode {
    /// Continue the reference (needs its transcript) unless a segment carries a
    /// direction; then clone the timbre only, so the direction can take effect.
    #[default]
    Auto,
    /// Always continue the reference. Closest to the recording.
    Ultimate,
    /// Always clone the timbre only. Directions take effect.
    Controllable,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceDef {
    /// Local engine. Default: `voxcpm2`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<String>,
    /// Name of a provider from the configuration. Excludes `engine` and `ref`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Voice name or id at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice: Option<String>,
    /// Reference recording, relative to the file that defines the voice.
    #[serde(rename = "ref", skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    /// What is said in the reference recording, word for word.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ref_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ref_text_file: Option<String>,
    /// Description a library voice was created from. Informational.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design: Option<String>,
    /// What the voice is for, in a person's words, e.g. "Erzählerin für Kinderbücher".
    /// Informational.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// Traits and model settings a designed voice was made from, to design it again.
    /// Informational: the voice is its reference recording, so they are not hashed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub designed: Option<crate::voicedesign::DesignSettings>,
    /// Direction used when a segment has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clone: Option<CloneMode>,
    /// Diffusion steps of the local engine. More is slower, not always better.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timesteps: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cfg: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct LocalVoice {
    pub engine: String,
    pub model: Option<String>,
    pub reference: PathBuf,
    pub ref_text: Option<String>,
    pub clone: CloneMode,
    pub timesteps: u32,
    pub cfg: f32,
}

#[derive(Clone, Debug)]
pub struct ProviderVoice {
    pub provider: String,
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub voice: String,
}

#[derive(Clone, Debug)]
pub enum Backend {
    Local(LocalVoice),
    Provider(ProviderVoice),
}

/// How strong emphasis reaches an engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmphasisMode {
    /// The word is written in capitals.
    Capitals,
    /// The direction asks for the word to be stressed.
    Instruction,
}

/// What an engine does with the marks of a script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Directions change the delivery.
    pub style: bool,
    /// Audio tags such as `[laughs]` are understood.
    pub tags: bool,
    pub emphasis: EmphasisMode,
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub key: String,
    pub backend: Backend,
    pub style: Option<String>,
    pub language: Option<String>,
    /// Everything that changes the sound of this voice, hashed. Part of every
    /// clip key, so a changed reference never reuses old clips.
    pub fingerprint: String,
    /// The library voice behind the name; `None` for a voice defined in the script.
    pub library: Option<String>,
}

impl Voice {
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        match &self.backend {
            // VoxCPM2 and the OpenAI speech models take a free-text instruction.
            // Neither documents emphasis marks or audio tags, so a stressed word
            // is asked for in the instruction. In a measurement with three takes
            // per variant the instructed word was the only one at least as loud
            // as its sentence every time; capitals showed no reliable effect.
            Backend::Local(_) => Capabilities {
                style: true,
                tags: false,
                emphasis: EmphasisMode::Instruction,
            },
            Backend::Provider(p) => match p.kind {
                ProviderKind::Openai => Capabilities {
                    style: true,
                    tags: false,
                    emphasis: EmphasisMode::Instruction,
                },
                // Eleven v3 and later read tags in brackets and capitals as stress.
                ProviderKind::Elevenlabs => Capabilities {
                    style: true,
                    tags: true,
                    emphasis: EmphasisMode::Capitals,
                },
                // Seed TTS 3.0 reads inline audio tags and takes free-text instructions.
                ProviderKind::Seed => Capabilities {
                    style: true,
                    tags: true,
                    emphasis: EmphasisMode::Instruction,
                },
            },
        }
    }

    /// Short description for listings, e.g. `voxcpm2, Referenz yan/referenz.wav`.
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.backend {
            Backend::Local(local) => format!(
                "{}, {}",
                local.engine,
                if local.ref_text.is_some() {
                    "reference with transcript"
                } else {
                    "reference"
                }
            ),
            Backend::Provider(p) => format!("{} ({}), voice {}", p.provider, p.model, p.voice),
        }
    }
}

fn voice_error(name: &str, message: impl Into<String>) -> Error {
    Error::Voice {
        name: name.to_owned(),
        message: message.into(),
    }
}

fn file_hash(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Turns a definition into a usable voice. `base` is the directory relative
/// paths refer to.
///
/// # Errors
/// Returns an error when the definition is incomplete or a file is missing.
pub fn resolve(key: &str, def: &VoiceDef, base: &Path, config: &Config) -> Result<Voice> {
    let language = match &def.language {
        Some(language) => Some(
            crate::script::normalize_language(language)
                .ok_or_else(|| {
                    voice_error(
                        key,
                        format!("language '{language}' is not supported, use de or en"),
                    )
                })?
                .to_owned(),
        ),
        None => None,
    };
    let mut hasher = Sha256::new();
    let backend = if let Some(provider) = &def.provider {
        if def.reference.is_some() || def.engine.is_some() {
            return Err(voice_error(
                key,
                "a provider voice cannot also set engine or ref",
            ));
        }
        let entry = config.providers.get(provider).ok_or_else(|| {
            voice_error(
                key,
                format!(
                    "provider '{provider}' is not in the configuration ([providers.{provider}])"
                ),
            )
        })?;
        let model = def
            .model
            .clone()
            .or_else(|| entry.model.clone())
            .unwrap_or_else(|| {
                match entry.kind {
                    ProviderKind::Openai => "gpt-4o-mini-tts",
                    ProviderKind::Elevenlabs => "eleven_v3",
                    ProviderKind::Seed => "dola-seed-tts-3.0",
                }
                .to_owned()
            });
        let voice = def.voice.clone().ok_or_else(|| {
            voice_error(
                key,
                "a provider voice needs `voice:` (the voice name or id at the provider)",
            )
        })?;
        if matches!(entry.kind, ProviderKind::Elevenlabs | ProviderKind::Seed)
            && (voice.is_empty()
                || voice == "."
                || voice == ".."
                || voice.contains(['/', '\\', '?', '#', '%'])
                || voice.chars().any(|c| c.is_whitespace() || c.is_control()))
        {
            return Err(voice_error(
                key,
                "provider voice id must be a single path segment without '/', '?', '#', '%' or whitespace",
            ));
        }
        let base_url = entry.base_url.clone().unwrap_or_else(|| {
            match entry.kind {
                ProviderKind::Openai => "https://api.openai.com/v1",
                ProviderKind::Elevenlabs => "https://api.elevenlabs.io/v1",
                ProviderKind::Seed => "https://voice.ap-southeast-1.bytepluses.com/api/v3",
            }
            .to_owned()
        });
        hasher.update(format!(
            "provider\0{provider}\0{base_url}\0{model}\0{voice}\0"
        ));
        Backend::Provider(ProviderVoice {
            provider: provider.clone(),
            kind: entry.kind,
            base_url: base_url.trim_end_matches('/').to_owned(),
            api_key: entry.api_key.clone(),
            model,
            voice,
        })
    } else {
        let engine = def
            .engine
            .clone()
            .unwrap_or_else(|| DEFAULT_ENGINE.to_owned());
        if engine != DEFAULT_ENGINE {
            return Err(voice_error(
                key,
                format!("engine '{engine}' is not available, use {DEFAULT_ENGINE}"),
            ));
        }
        let Some(reference) = &def.reference else {
            return Err(voice_error(
                key,
                "a local voice needs `ref:` (a reference recording). To create a voice from a description, run \
                 `symsound voice add <name> --design \"…\"` once and use it by name.",
            ));
        };
        let reference = base.join(reference);
        if !reference.is_file() {
            return Err(voice_error(
                key,
                format!("reference {} not found", reference.display()),
            ));
        }
        let ref_text = match (&def.ref_text, &def.ref_text_file) {
            (Some(text), _) => Some(text.clone()),
            (None, Some(file)) => {
                let path = base.join(file);
                Some(std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?)
            }
            (None, None) => None,
        }
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty());
        let clone = def.clone.unwrap_or_default();
        if clone == CloneMode::Ultimate && ref_text.is_none() {
            return Err(voice_error(
                key,
                "clone: ultimate needs ref_text (the transcript of the reference)",
            ));
        }
        let timesteps = def.timesteps.unwrap_or(10);
        if !(1..=50).contains(&timesteps) {
            return Err(voice_error(key, "timesteps must be between 1 and 50"));
        }
        let cfg = def.cfg.unwrap_or(2.0);
        hasher.update(format!(
            "local\0{engine}\0{}\0{}\0{}\0{clone:?}\0{timesteps}\0{cfg}\0",
            def.model.as_deref().unwrap_or(""),
            file_hash(&reference)?,
            ref_text.as_deref().unwrap_or(""),
        ));
        Backend::Local(LocalVoice {
            engine,
            model: def.model.clone(),
            reference,
            ref_text,
            clone,
            timesteps,
            cfg,
        })
    };
    Ok(Voice {
        key: key.to_owned(),
        backend,
        style: def.style.clone().filter(|s| !s.trim().is_empty()),
        language,
        fingerprint: hex::encode(&hasher.finalize()[..16]),
        library: None,
    })
}

/// Whether `name` is a valid voice or speaker identifier (letters, digits, `-` and `_`).
#[must_use]
pub(crate) fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

/// Checks a library name and returns it in lower case, the way scripts look it up.
///
/// # Errors
/// Returns an error when the name has other characters than letters, digits, - and _.
pub fn check_name(name: &str) -> Result<String> {
    if !is_valid_name(name) {
        return Err(voice_error(
            name,
            "voice names use letters, digits, - and _",
        ));
    }
    Ok(name.to_lowercase())
}

/// What a library voice is, for listings: `cloud`, `designed` or `cloned`.
#[must_use]
pub fn kind(def: &VoiceDef) -> &'static str {
    if def.provider.is_some() {
        "cloud"
    } else if def.designed.is_some() || def.design.is_some() {
        "designed"
    } else {
        "cloned"
    }
}

/// Reads `voice.toml` of a library voice.
///
/// # Errors
/// Returns an error when the voice does not exist or its file is invalid.
pub fn load_library_def(name: &str, voices_dir: &Path) -> Result<(VoiceDef, PathBuf)> {
    let name = check_name(name)?;
    let dir = voices_dir.join(&name);
    let path = dir.join("voice.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            voice_error(
                &name,
                format!(
                    "not in the voice library ({}). List voices with `symsound voice list`.",
                    voices_dir.display()
                ),
            )
        } else {
            Error::io(&path, e)
        }
    })?;
    let def: VoiceDef = toml::from_str(&text)
        .map_err(|e| voice_error(&name, format!("{}: {e}", path.display())))?;
    Ok((def, dir))
}

/// Names of all voices in the library, sorted.
///
/// # Errors
/// Returns an error when the directory exists but cannot be read.
pub fn library_names(voices_dir: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(voices_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(voices_dir, e)),
    };
    let mut names: Vec<String> = entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| entry.path().join("voice.toml").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        // A hidden folder is a voice on its way into the library (`voicefile::install`).
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort();
    Ok(names)
}

/// Resolves voices by name for one script: first the script's own `voices:`,
/// then the library.
pub struct VoiceBook<'a> {
    specs: &'a BTreeMap<String, VoiceSpec>,
    script_dir: PathBuf,
    voices_dir: PathBuf,
    config: &'a Config,
    resolved: BTreeMap<String, Voice>,
}

impl<'a> VoiceBook<'a> {
    #[must_use]
    pub fn new(
        specs: &'a BTreeMap<String, VoiceSpec>,
        script_dir: &Path,
        voices_dir: &Path,
        config: &'a Config,
    ) -> Self {
        Self {
            specs,
            script_dir: script_dir.to_owned(),
            voices_dir: voices_dir.to_owned(),
            config,
            resolved: BTreeMap::new(),
        }
    }

    /// # Errors
    /// Returns an error when the voice is unknown or its definition is invalid.
    pub fn get(&mut self, name: &str) -> Result<&Voice> {
        let key = name.to_lowercase();
        if !self.resolved.contains_key(&key) {
            let spec = self
                .specs
                .iter()
                .find(|(k, _)| k.to_lowercase() == key)
                .map(|(_, v)| v);
            let voice = match spec {
                Some(VoiceSpec::Inline(def)) => resolve(&key, def, &self.script_dir, self.config)?,
                Some(VoiceSpec::Library(library)) => {
                    let canonical = check_name(library)?;
                    let (def, dir) = load_library_def(&canonical, &self.voices_dir)?;
                    Voice {
                        library: Some(canonical),
                        ..resolve(&key, &def, &dir, self.config)?
                    }
                }
                None => {
                    let (def, dir) = load_library_def(&key, &self.voices_dir)?;
                    Voice {
                        library: Some(key.clone()),
                        ..resolve(&key, &def, &dir, self.config)?
                    }
                }
            };
            self.resolved.insert(key.clone(), voice);
        }
        Ok(&self.resolved[&key])
    }

    /// Voices resolved so far, by lower-case name.
    #[must_use]
    pub fn resolved(&self) -> &BTreeMap<String, Voice> {
        &self.resolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn library_voice_resolves_and_fingerprint_follows_the_reference() {
        let tmp = tempfile::tempdir().unwrap();
        let voices = tmp.path().join("voices");
        write(
            &voices.join("yan/voice.toml"),
            "ref = \"referenz.wav\"\nref_text_file = \"referenz.txt\"\n",
        );
        write(&voices.join("yan/referenz.wav"), "audio-a");
        write(
            &voices.join("yan/referenz.txt"),
            "Der Bootsmann\nblickte hinaus.\n",
        );
        let specs =
            BTreeMap::from([("erzaehler".to_owned(), VoiceSpec::Library("yan".to_owned()))]);
        let config = Config::default();
        let mut book = VoiceBook::new(&specs, tmp.path(), &voices, &config);
        let voice = book.get("Erzaehler").unwrap().clone();
        let Backend::Local(local) = &voice.backend else {
            panic!("local voice expected")
        };
        assert_eq!(
            local.ref_text.as_deref(),
            Some("Der Bootsmann blickte hinaus.")
        );
        assert_eq!(local.clone, CloneMode::Auto);
        // Falls back to the library for a speaker the script does not define.
        assert_eq!(book.get("yan").unwrap().fingerprint, voice.fingerprint);

        write(&voices.join("yan/referenz.wav"), "audio-b");
        let mut book = VoiceBook::new(&specs, tmp.path(), &voices, &config);
        assert_ne!(
            book.get("erzaehler").unwrap().fingerprint,
            voice.fingerprint
        );

        // Mixed-case library references resolve to the lowercase directory and canonical name.
        let (_, dir) = load_library_def("Yan", &voices).unwrap();
        assert_eq!(dir, voices.join("yan"));
        let mixed_specs =
            BTreeMap::from([("erzaehler".to_owned(), VoiceSpec::Library("Yan".to_owned()))]);
        let mut mixed_book = VoiceBook::new(&mixed_specs, tmp.path(), &voices, &config);
        assert_eq!(
            mixed_book.get("erzaehler").unwrap().library.as_deref(),
            Some("yan")
        );
    }

    #[test]
    fn helpful_errors() {
        let tmp = tempfile::tempdir().unwrap();
        let config = Config::default();
        let specs = BTreeMap::from([
            (
                "nur_design".to_owned(),
                VoiceSpec::Inline(Box::new(VoiceDef {
                    design: Some("warm".into()),
                    ..VoiceDef::default()
                })),
            ),
            (
                "cloud".to_owned(),
                VoiceSpec::Inline(Box::new(VoiceDef {
                    provider: Some("openai".into()),
                    voice: Some("alloy".into()),
                    ..VoiceDef::default()
                })),
            ),
        ]);
        let mut book = VoiceBook::new(&specs, tmp.path(), tmp.path(), &config);
        assert!(
            book.get("nur_design")
                .unwrap_err()
                .to_string()
                .contains("voice add")
        );
        assert!(
            book.get("cloud")
                .unwrap_err()
                .to_string()
                .contains("[providers.openai]")
        );
        assert!(
            book.get("unbekannt")
                .unwrap_err()
                .to_string()
                .contains("voice library")
        );
    }

    #[test]
    fn provider_voice_id_rejects_url_path_and_query_injection() {
        let tmp = tempfile::tempdir().unwrap();
        let config: Config = toml::from_str(
            "[providers.el]\nkind = \"elevenlabs\"\napi_key = \"EL_KEY\"\n\
             [providers.seed]\nkind = \"seed\"\napi_key = \"SEED_KEY\"\n",
        )
        .unwrap();
        for (provider, bad_id) in [
            ("el", "../../v1/user"),
            ("el", "voice?extra=1"),
            ("el", "voice#frag"),
            ("seed", "voice/streaming"),
            ("seed", "voice%2fother"),
            ("seed", ".."),
        ] {
            let def = VoiceDef {
                provider: Some(provider.into()),
                voice: Some(bad_id.into()),
                ..VoiceDef::default()
            };
            assert!(
                resolve("x", &def, tmp.path(), &config).is_err(),
                "{provider} accepted dangerous voice id '{bad_id}'"
            );
        }
        let ok = VoiceDef {
            provider: Some("el".into()),
            voice: Some("21m00Tcm4TlvDq8ikWAM".into()),
            ..VoiceDef::default()
        };
        assert!(resolve("x", &ok, tmp.path(), &config).is_ok());
    }
}
