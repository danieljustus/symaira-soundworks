//! Speech services over HTTP, used with the user's own key (BYOK).
//!
//! Nothing here runs unless a voice names a provider. Text leaves the machine
//! only then, and only to the configured address.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::config::{ProviderKind, resolve_secret};
use crate::synth::SynthRequest;
use crate::voice::ProviderVoice;
use crate::{Error, Result};

/// Largest answer accepted from a provider: an hour of uncompressed audio.
const MAX_BODY: u64 = 400 * 1024 * 1024;

#[must_use]
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .http_status_as_error(false)
        .build()
        .into()
}

fn provider_error(provider: &ProviderVoice, message: impl Into<String>) -> Error {
    Error::Provider {
        provider: provider.provider.clone(),
        message: message.into(),
    }
}

/// The request for one synthesis: URL, headers, JSON body and the file type of
/// the answer. Separate from sending, so the wire format can be checked offline.
pub struct Wire {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: serde_json::Value,
    pub extension: &'static str,
}

/// Builds the request. `key` is the resolved secret, if the provider needs one.
#[must_use]
pub fn wire(provider: &ProviderVoice, request: &SynthRequest<'_>, key: Option<&str>) -> Wire {
    match provider.kind {
        ProviderKind::Openai => {
            let mut body = json!({
                "model": provider.model,
                "voice": provider.voice,
                "input": request.text,
                "response_format": "wav",
            });
            if let Some(style) = request.style {
                body["instructions"] = json!(style);
            }
            Wire {
                url: format!("{}/audio/speech", provider.base_url),
                headers: key
                    .map(|k| ("Authorization", format!("Bearer {k}")))
                    .into_iter()
                    .collect(),
                body,
                extension: "wav",
            }
        }
        ProviderKind::Elevenlabs => {
            // Eleven v3 and later take a direction as an audio tag in brackets.
            let text = match request.style {
                Some(style) => format!("[{style}] {}", request.text),
                None => request.text.to_owned(),
            };
            Wire {
                url: format!(
                    "{}/text-to-speech/{}?output_format=mp3_44100_128",
                    provider.base_url, provider.voice
                ),
                headers: key
                    .map(|k| ("xi-api-key", k.to_owned()))
                    .into_iter()
                    .collect(),
                body: json!({
                    "text": text,
                    "model_id": provider.model,
                    "language_code": request.language,
                }),
                extension: "mp3",
            }
        }
    }
}

/// Sends one synthesis request and stores the answer as a workspace clip.
/// Returns the time the request took in ms.
///
/// # Errors
/// Returns an error when the key cannot be resolved, the service refuses the
/// request or the answer is not audio. Messages never contain the key.
pub fn synth(
    agent: &ureq::Agent,
    provider: &ProviderVoice,
    request: &SynthRequest<'_>,
) -> Result<u64> {
    let key = match &provider.api_key {
        Some(reference) => Some(resolve_secret(reference)?),
        None => None,
    };
    if key.is_none() && provider.kind == ProviderKind::Elevenlabs {
        return Err(provider_error(
            provider,
            "api_key is not set in the configuration",
        ));
    }
    let wire = wire(provider, request, key.as_deref());
    let redact = |text: &str| match &key {
        Some(key) => symaira_core_secretref::redact(text, &[key.as_str()]),
        None => text.to_owned(),
    };
    let started = Instant::now();
    let mut call = agent.post(&wire.url);
    for (name, value) in &wire.headers {
        call = call.header(*name, value);
    }
    let mut response = call.send_json(&wire.body).map_err(|e| {
        provider_error(
            provider,
            redact(&format!("request to {} failed: {e}", wire.url)),
        )
    })?;
    let status = response.status();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| {
            provider_error(provider, redact(&format!("reading the answer failed: {e}")))
        })?;
    if !status.is_success() {
        let text: String = String::from_utf8_lossy(&bytes).chars().take(300).collect();
        return Err(provider_error(
            provider,
            redact(&format!("HTTP {}: {}", status.as_u16(), text.trim())),
        ));
    }
    if bytes.len() < 64 {
        return Err(provider_error(provider, "the answer holds no audio"));
    }
    let raw = request
        .out
        .with_extension(format!("raw.{}", wire.extension));
    std::fs::write(&raw, &bytes).map_err(|e| Error::io(&raw, e))?;
    let converted = crate::audio::convert_to_clip(&raw, request.out);
    let _ = std::fs::remove_file(&raw);
    converted?;
    Ok(started.elapsed().as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::{Backend, Voice};
    use std::path::Path;

    fn voice(kind: ProviderKind, base_url: &str) -> Voice {
        Voice {
            key: "host".to_owned(),
            backend: Backend::Provider(ProviderVoice {
                provider: "p".to_owned(),
                kind,
                base_url: base_url.to_owned(),
                api_key: None,
                model: "m1".to_owned(),
                voice: "v1".to_owned(),
            }),
            style: None,
            language: None,
            fingerprint: String::new(),
            library: None,
        }
    }

    fn request<'a>(voice: &'a Voice, style: Option<&'a str>) -> SynthRequest<'a> {
        SynthRequest {
            voice,
            text: "Guten Morgen.",
            language: "de",
            style,
            prompt: false,
            seed: 1,
            out: Path::new("/tmp/x.wav"),
        }
    }

    #[test]
    fn openai_wire_format() {
        let voice = voice(ProviderKind::Openai, "https://api.openai.com/v1");
        let Backend::Provider(provider) = &voice.backend else {
            unreachable!()
        };
        let wire = wire(provider, &request(&voice, Some("ruhig")), Some("KEY"));
        assert_eq!(wire.url, "https://api.openai.com/v1/audio/speech");
        assert_eq!(wire.headers, [("Authorization", "Bearer KEY".to_owned())]);
        assert_eq!(
            wire.body,
            json!({"model": "m1", "voice": "v1", "input": "Guten Morgen.", "response_format": "wav", "instructions": "ruhig"})
        );
        // A local server needs no key and gets no header.
        assert!(
            super::wire(provider, &request(&voice, None), None)
                .headers
                .is_empty()
        );
    }

    #[test]
    fn elevenlabs_wire_format() {
        let voice = voice(ProviderKind::Elevenlabs, "https://api.elevenlabs.io/v1");
        let Backend::Provider(provider) = &voice.backend else {
            unreachable!()
        };
        let wire = wire(provider, &request(&voice, Some("flüsternd")), Some("KEY"));
        assert_eq!(
            wire.url,
            "https://api.elevenlabs.io/v1/text-to-speech/v1?output_format=mp3_44100_128"
        );
        assert_eq!(wire.headers, [("xi-api-key", "KEY".to_owned())]);
        assert_eq!(wire.body["text"], "[flüsternd] Guten Morgen.");
        assert_eq!(wire.body["model_id"], "m1");
        assert_eq!(wire.extension, "mp3");
    }
}
