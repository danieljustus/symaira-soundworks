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
        .max_redirects(0)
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
            // Map known German direction names to their English tag equivalents.
            let text = match request.style {
                Some(style) => {
                    let mapped = crate::tags::normalize_direction(style);
                    format!("[{mapped}] {}", request.text)
                }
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
        ProviderKind::Seed => {
            // BytePlus Seed TTS 3.0 HTTP unidirectional streaming:
            // inline audio tags stay in `text`, free-text direction goes into
            // `voice_settings.instructions`, and 48 kHz PCM matches the timeline.
            let mut body = json!({
                "model_id": provider.model,
                "text": request.text,
                "language_code": request.language,
                "output_format": {
                    "format": "pcm",
                    "sample_rate": crate::SAMPLE_RATE,
                },
            });
            if let Some(style) = request.style {
                body["voice_settings"] = json!({
                    "instructions": [style],
                });
            }
            Wire {
                url: format!(
                    "{}/text-to-speech/{}/streaming",
                    provider.base_url, provider.voice
                ),
                headers: key
                    .map(|k| ("X-Api-Key", k.to_owned()))
                    .into_iter()
                    .collect(),
                body,
                extension: "pcm",
            }
        }
    }
}

/// Decodes a BytePlus Seed TTS 3.0 JSONL stream of base64-encoded 16-bit
/// little-endian mono PCM chunks into samples.
fn decode_seed_stream(bytes: &[u8]) -> std::result::Result<Vec<i16>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| "the answer is neither valid UTF-8 JSONL nor WAV audio".to_owned())?;
    let mut pcm = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let frame: serde_json::Value =
            serde_json::from_str(line).map_err(|e| format!("invalid JSON frame in stream: {e}"))?;
        if let Some(code) = frame
            .get("business_code")
            .or_else(|| frame.get("code"))
            .and_then(serde_json::Value::as_i64)
            && code != 0
            && code != 20_000_000
        {
            let msg = frame
                .get("error_msg")
                .or_else(|| frame.get("message"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("synthesis failed");
            return Err(format!("stream error {code}: {msg}"));
        }
        let chunk_b64 = frame
            .get("audio")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                frame
                    .get("audio_base64")
                    .and_then(serde_json::Value::as_str)
            })
            .or_else(|| {
                frame
                    .get("data")
                    .and_then(|d| d.as_str().or_else(|| d.get("audio")?.as_str()))
            });
        if let Some(b64) = chunk_b64
            && !b64.is_empty()
        {
            decode_base64_into(b64, &mut pcm)?;
        }
    }
    if pcm.len() < 2 {
        return Err("the answer holds no audio".to_owned());
    }
    if pcm.len() % 2 != 0 {
        return Err("PCM audio stream has an odd byte count".to_owned());
    }
    Ok(pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect())
}

fn decode_base64_into(input: &str, out: &mut Vec<u8>) -> std::result::Result<(), String> {
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    let mut pad = 0usize;
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => {
                pad += 1;
                0
            }
            _ => return Err("invalid base64 character in audio chunk".to_owned()),
        };
        if byte != b'=' && pad > 0 {
            return Err("unexpected data after base64 padding".to_owned());
        }
        buf[len] = val;
        len += 1;
        if len == 4 {
            if pad > 2 {
                return Err("invalid base64 padding".to_owned());
            }
            out.push((buf[0] << 2) | (buf[1] >> 4));
            if pad < 2 {
                out.push((buf[1] << 4) | (buf[2] >> 2));
            }
            if pad == 0 {
                out.push((buf[2] << 6) | buf[3]);
            }
            len = 0;
            pad = 0;
        }
    }
    if len != 0 {
        return Err("truncated base64 audio chunk".to_owned());
    }
    Ok(())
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
    if key.is_none() && matches!(provider.kind, ProviderKind::Elevenlabs | ProviderKind::Seed) {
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
    if provider.kind == ProviderKind::Seed && !bytes.starts_with(b"RIFF") {
        let samples =
            decode_seed_stream(&bytes).map_err(|msg| provider_error(provider, redact(&msg)))?;
        crate::audio::write_wav(request.out, &samples, crate::SAMPLE_RATE)?;
        return Ok(started.elapsed().as_millis() as u64);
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
        assert_eq!(wire.body["text"], "[whispering] Guten Morgen.");
        assert_eq!(wire.body["model_id"], "m1");
        assert_eq!(wire.extension, "mp3");

        let combo = wire_for_style(provider, &voice, "leise, besorgt");
        assert_eq!(combo.body["text"], "[quiet, worried] Guten Morgen.");
    }

    fn wire_for_style(provider: &ProviderVoice, voice: &Voice, style: &str) -> Wire {
        wire(provider, &request(voice, Some(style)), Some("KEY"))
    }

    #[test]
    fn seed_wire_format() {
        let voice = voice(
            ProviderKind::Seed,
            "https://voice.ap-southeast-1.bytepluses.com/api/v3",
        );
        let Backend::Provider(provider) = &voice.backend else {
            unreachable!()
        };
        let wire = wire(
            provider,
            &request(&voice, Some("ruhig, leicht ironisch")),
            Some("KEY"),
        );
        assert_eq!(
            wire.url,
            "https://voice.ap-southeast-1.bytepluses.com/api/v3/text-to-speech/v1/streaming"
        );
        assert_eq!(wire.headers, [("X-Api-Key", "KEY".to_owned())]);
        assert_eq!(
            wire.body,
            json!({
                "model_id": "m1",
                "text": "Guten Morgen.",
                "language_code": "de",
                "output_format": {
                    "format": "pcm",
                    "sample_rate": crate::SAMPLE_RATE,
                },
                "voice_settings": {
                    "instructions": ["ruhig, leicht ironisch"],
                },
            })
        );
        assert_eq!(wire.extension, "pcm");
        assert!(
            super::wire(provider, &request(&voice, None), Some("KEY"))
                .body
                .get("voice_settings")
                .is_none()
        );
    }

    #[test]
    fn seed_stream_decoding() {
        // Two 16-bit LE samples: 1000 (0xe8, 0x03) and -1000 (0x18, 0xfc) -> "6AMY/A=="
        // One more sample: 256 (0x00, 0x01) -> "AAE="
        let stream = concat!(
            "{\"event\":\"update\",\"business_code\":0,\"data\":{\"code\":0,\"audio\":\"6AMY/A==\"}}\n",
            "{\"code\":20000000,\"data\":\"AAE=\"}\n",
            "{\"event\":\"finish\",\"business_code\":20000000,\"data\":{\"code\":20000000,\"audio\":null}}\n"
        );
        let samples = decode_seed_stream(stream.as_bytes()).unwrap();
        assert_eq!(samples, vec![1000, -1000, 256]);

        let err =
            decode_seed_stream(br#"{"business_code":40100001,"error_msg":"invalid api key"}"#)
                .unwrap_err();
        assert!(err.contains("40100001"));
        assert!(err.contains("invalid api key"));

        let empty =
            decode_seed_stream(br#"{"event":"finish","business_code":0,"data":{"audio":null}}"#)
                .unwrap_err();
        assert!(empty.contains("no audio"));
    }

    #[test]
    fn provider_agent_does_not_follow_redirects() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(
                b"HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:1/steal\r\nContent-Length: 0\r\n\r\n",
            );
        });
        let voice = voice(ProviderKind::Openai, &format!("http://{addr}"));
        let Backend::Provider(provider) = &voice.backend else {
            unreachable!()
        };
        let err = synth(&agent(), provider, &request(&voice, None))
            .unwrap_err()
            .to_string();
        assert!(err.contains("HTTP 307"), "{err}");
        server.join().unwrap();
    }
}
