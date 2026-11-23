//! `symsound sfx` and `symsound music`: sound from a description.

use std::path::{Path, PathBuf};

use clap::Args;
use serde::Serialize;
use serde_json::json;

use symsound_core::Error;
use symsound_core::config::Config;
use symsound_core::engine::ComposeRequest;
use symsound_core::sound::{self, Kind, Level};

use crate::{CliResult, absolute, other, print_json};

#[derive(Args)]
pub struct SoundArgs {
    /// What it should sound like, in English, e.g. "heavy wooden door creaks open slowly"
    description: String,
    /// Output file: .wav, .m4a or .mp3 (default: from the description, as .wav)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Length in seconds (default: 5 for sfx, 30 for music)
    #[arg(long)]
    seconds: Option<f32>,
    /// Make several versions; files get -1, -2, … before the ending
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=8))]
    takes: u32,
    /// Seed of the first take; take n uses seed + n - 1 (default: from the description)
    #[arg(long)]
    seed: Option<u64>,
    /// End runs on into the start without a click, for background music and ambience
    #[arg(long = "loop")]
    looped: bool,
    /// Loudness target in LUFS; peaks stay below -1 dBFS
    #[arg(long, allow_hyphen_values = true, default_value_t = -16.0)]
    lufs: f64,
    /// Keep the level the model returned
    #[arg(long, conflicts_with = "lufs")]
    no_normalize: bool,
    /// Sampler steps of the model (8 is what it was distilled for)
    #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u32).range(1..=100))]
    steps: u32,
    /// Guidance toward the description; 1 is off, as the model was trained to run
    #[arg(long, default_value_t = 1.0)]
    cfg: f32,
    /// Play the result (the first take)
    #[arg(long)]
    play: bool,
}

#[derive(Serialize)]
struct Made {
    path: PathBuf,
    take: u32,
    seed: u64,
    seconds: f64,
    #[serde(rename = "loop")]
    looped: bool,
    level: Option<Level>,
    synth_ms: u64,
}

/// A file name from the first words of a description: "Heavy door, creaks!" gives
/// `heavy-door-creaks`.
fn slug(description: &str, kind: Kind) -> String {
    let words: Vec<String> = description
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .take(5)
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        match kind {
            Kind::Sfx => "sfx".to_owned(),
            Kind::Music => "music".to_owned(),
        }
    } else {
        words.join("-")
    }
}

/// `door.wav` for one take, `door-1.wav`, `door-2.wav`, … for several.
fn take_path(out: &Path, take: u32, takes: u32) -> PathBuf {
    if takes == 1 {
        return out.to_path_buf();
    }
    let stem = out.file_stem().and_then(|s| s.to_str()).unwrap_or("sound");
    let ext = out.extension().and_then(|s| s.to_str()).unwrap_or("wav");
    out.with_file_name(format!("{stem}-{take}.{ext}"))
}

pub fn run(kind: Kind, args: &SoundArgs, json: bool) -> CliResult<()> {
    let description = args.description.trim();
    if description.is_empty() {
        return Err(other("the description is empty"));
    }
    let seconds = args.seconds.unwrap_or(match kind {
        Kind::Sfx => 5.0,
        Kind::Music => 30.0,
    });
    let fade = if args.looped {
        sound::loop_fade(seconds)
    } else {
        0.0
    };
    if !(0.5..=sound::MAX_SECONDS - fade).contains(&seconds) {
        return Err(other(format!(
            "--seconds must be between 0.5 and {}",
            sound::MAX_SECONDS - fade
        )));
    }
    let out = args
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("{}.wav", slug(description, kind))));
    if sound::Format::from_path(&out).is_none() {
        return Err(other("the output name must end in .wav, .m4a or .mp3"));
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    }
    let first_seed = args
        .seed
        .unwrap_or_else(|| sound::default_seed(description));
    let model_dir = crate::doctor::model_cache().join(sound::MODEL_ID);
    if !json && !model_dir.is_dir() {
        eprintln!(
            "The sound model is downloaded on first use (about 5 GB) to {}.",
            model_dir.display()
        );
    }

    let config = Config::load()?;
    let mut engine = crate::engine(&config)?;
    let scratch = std::env::temp_dir().join(format!("symsound-compose-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| Error::io(&scratch, e))?;
    let result = (|| -> CliResult<Vec<Made>> {
        let mut made = Vec::new();
        for take in 1..=args.takes {
            let seed = first_seed.wrapping_add(u64::from(take - 1));
            let raw = scratch.join(format!("take-{take}.wav"));
            let mut shown = -1_i64;
            let synth_ms = engine.compose(
                &ComposeRequest {
                    text: description,
                    seconds: seconds + fade,
                    steps: args.steps,
                    cfg: args.cfg,
                    seed,
                    out: &raw,
                },
                &mut |fraction| {
                    let percent = (fraction * 10.0).floor() as i64 * 10;
                    if !json && percent != shown {
                        shown = percent;
                        eprintln!("loading the sound model: {percent} %");
                    }
                },
            )?;
            let mut audio = sound::read_stereo(&raw)?;
            let frames = (f64::from(seconds) * f64::from(audio.rate)).round() as usize;
            if args.looped {
                audio = sound::make_loop(&audio, frames);
            } else {
                audio.left.truncate(frames);
                audio.right.truncate(frames);
            }
            let level = (!args.no_normalize).then(|| sound::normalize(&mut audio, args.lufs));
            let path = take_path(&out, take, args.takes);
            sound::write(&audio, &path)?;
            if !json {
                let level_text = level.map_or_else(String::new, |l| {
                    format!(
                        ", {} LUFS, peak {:.1} dBFS",
                        l.lufs
                            .map_or_else(|| "silent".to_owned(), |v| format!("{v:.1}")),
                        l.peak_dbfs
                    )
                });
                out!(
                    "wrote {} ({:.1} s, seed {seed}{level_text}, made in {:.1} s)",
                    path.display(),
                    audio.seconds(),
                    synth_ms as f64 / 1000.0
                );
            }
            made.push(Made {
                path: absolute(&path),
                take,
                seed,
                seconds: audio.seconds(),
                looped: args.looped,
                level,
                synth_ms,
            });
        }
        Ok(made)
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    let made = result?;
    if json {
        print_json(&json!({
            "result": "composed",
            "kind": kind,
            "description": description,
            "engine": sound::ENGINE,
            "model": sound::MODEL_ID,
            "license": sound::LICENSE,
            "files": made,
        }));
    }
    if args.play
        && let Some(first) = made.first()
    {
        symsound_core::audio::run("/usr/bin/afplay", &[first.path.as_os_str()])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_descriptions() {
        assert_eq!(
            slug("Heavy wooden door, creaks open slowly!", Kind::Sfx),
            "heavy-wooden-door-creaks-open"
        );
        assert_eq!(slug("…", Kind::Music), "music");
        assert_eq!(
            take_path(Path::new("a/door.wav"), 1, 1),
            Path::new("a/door.wav")
        );
        assert_eq!(
            take_path(Path::new("a/door.m4a"), 2, 3),
            Path::new("a/door-2.m4a")
        );
    }
}
