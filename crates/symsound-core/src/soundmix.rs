//! The stereo mix of a chapter with sound marks: speech, sound effects and beds.
//!
//! The speech mix (`mix.wav`, mono) stays what the editor shows and what a script without
//! sound marks exports. A script with sound marks gets a second file per chapter, `full.wav`:
//! 48 kHz stereo, the speech in the middle, effects where the script has them and beds that
//! are turned down while someone speaks.

use std::path::Path;

use crate::script::SoundLayer;
use crate::sound::{self, Stereo};
use crate::{Error, Result, SAMPLE_RATE};

/// Levels relative to the loudness of the speech, in dB.
pub const SFX_LEVEL: f64 = -3.0;
pub const MUSIC_LEVEL: f64 = -8.0;
pub const AMBIENCE_LEVEL: f64 = -12.0;
/// How far a bed goes down under speech, in dB.
pub const DUCK_DB: f64 = -10.0;
/// Speech level assumed when a chapter has no speech yet, in LUFS.
pub const FALLBACK_SPEECH_LUFS: f64 = -20.0;

const PRE: u64 = SAMPLE_RATE as u64 * 150 / 1000;
const POST: u64 = SAMPLE_RATE as u64 * 250 / 1000;
const RAMP: u64 = SAMPLE_RATE as u64 * 300 / 1000;
const FADE_IN: u64 = SAMPLE_RATE as u64;
const FADE_OUT: u64 = SAMPLE_RATE as u64 * 2;

/// The usual level of a layer against the speech.
#[must_use]
pub const fn layer_level(layer: SoundLayer) -> f64 {
    match layer {
        SoundLayer::Music => MUSIC_LEVEL,
        SoundLayer::Ambience => AMBIENCE_LEVEL,
        SoundLayer::Sfx => SFX_LEVEL,
    }
}

/// A sound at its place in the chapter, already at its level.
#[derive(Clone, Debug)]
pub struct Placed {
    pub layer: SoundLayer,
    pub start: u64,
    /// Exclusive. A sound effect ends with its clip, a bed where the next one of its layer
    /// starts, at a stop or at the end of the chapter.
    pub end: u64,
    /// The clip, or for a bed the loop it repeats.
    pub audio: Stereo,
}

/// Loudness of a speech mix, measured on its first five minutes as the stereo it becomes.
// ponytail: five minutes stand for the chapter; measure all of it if a voice changes its level
// a lot within one chapter.
///
/// # Errors
/// Returns an error when the file cannot be read.
pub fn speech_loudness(mix: &Path) -> Result<f64> {
    let mut reader = hound::WavReader::open(mix).map_err(|e| Error::audio(mix, e.to_string()))?;
    let limit = SAMPLE_RATE as usize * 300;
    let inv_scale = 1.0 / f32::from(i16::MAX);
    let samples = reader
        .samples::<i16>()
        .take(limit)
        .filter_map(std::result::Result::ok)
        .map(|s| f32::from(s) * inv_scale);
    Ok(sound::loudness_mono(SAMPLE_RATE, samples).unwrap_or(FALLBACK_SPEECH_LUFS))
}

/// How far down a bed is at `t`: 1 under speech, 0 well away from it, linear in between.
fn duck_amount(t: u64, spans: &[(u64, u64)], from: &mut usize) -> f64 {
    while *from < spans.len() && spans[*from].1 + POST + RAMP < t {
        *from += 1;
    }
    let mut amount: f64 = 0.0;
    for &(start, end) in spans[*from..].iter().take(2) {
        let (on, off) = (start.saturating_sub(PRE), end + POST);
        let value = if t >= on && t <= off {
            1.0
        } else if t < on {
            1.0 - (on - t) as f64 / RAMP as f64
        } else {
            1.0 - (t - off) as f64 / RAMP as f64
        };
        amount = amount.max(value);
    }
    amount.clamp(0.0, 1.0)
}

/// Writes `out` (16 bit stereo) from the speech mix and the placed sounds. `speech_spans` are
/// where someone speaks, sorted, in samples.
///
/// # Errors
/// Returns an error when a file cannot be read or written.
pub fn mixdown(
    speech: &Path,
    out: &Path,
    speech_spans: &[(u64, u64)],
    placed: &[Placed],
) -> Result<()> {
    let mut reader =
        hound::WavReader::open(speech).map_err(|e| Error::audio(speech, e.to_string()))?;
    let partial = crate::audio::partial_path(out);
    crate::audio::clear(&partial)?;
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::create(&partial, spec).map_err(|e| Error::audio(out, e.to_string()))?;
    let duck = 10_f64.powf(DUCK_DB / 20.0);
    let mut from = 0;
    let scale = f32::from(i16::MAX);
    let inv_scale = 1.0 / scale;
    let mut limiter = sound::Limiter::new(SAMPLE_RATE);
    const CHUNK: usize = 8192;
    let mut batch: Vec<i16> = Vec::with_capacity(CHUNK);
    let flush_batch = |writer: &mut hound::WavWriter<std::io::BufWriter<std::fs::File>>,
                       batch: &mut Vec<i16>|
     -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        let mut direct = writer.get_i16_writer(batch.len() as u32);
        for &sample in batch.iter() {
            direct.write_sample(sample);
        }
        direct
            .flush()
            .map_err(|e| Error::audio(out, e.to_string()))?;
        batch.clear();
        Ok(())
    };
    for (t, sample) in reader.samples::<i16>().enumerate() {
        let t = t as u64;
        let voice = f32::from(sample.map_err(|e| Error::audio(speech, e.to_string()))?) * inv_scale;
        let (mut left, mut right) = (voice, voice);
        let mut amount = None;
        for sound in placed.iter().filter(|p| p.start <= t && t < p.end) {
            let frames = sound.audio.frames() as u64;
            if frames == 0 {
                continue;
            }
            let offset = t - sound.start;
            let (index, gain) = if sound.layer.is_bed() {
                let ducked = *amount.get_or_insert_with(|| duck_amount(t, speech_spans, &mut from));
                let fade_in = (offset as f64 / FADE_IN as f64).min(1.0);
                let fade_out = ((sound.end - t) as f64 / FADE_OUT as f64).min(1.0);
                let level = 1.0 - ducked * (1.0 - duck);
                (
                    (offset % frames) as usize,
                    (level * fade_in * fade_out) as f32,
                )
            } else {
                (offset as usize, 1.0)
            };
            left += sound.audio.left[index] * gain;
            right += sound.audio.right[index] * gain;
        }
        if let Some((left, right)) = limiter.push(left, right) {
            batch.push((left.clamp(-1.0, 1.0) * scale).round() as i16);
            batch.push((right.clamp(-1.0, 1.0) * scale).round() as i16);
            if batch.len() >= CHUNK {
                flush_batch(&mut writer, &mut batch)?;
            }
        }
    }
    while let Some((left, right)) = limiter.finish() {
        batch.push((left.clamp(-1.0, 1.0) * scale).round() as i16);
        batch.push((right.clamp(-1.0, 1.0) * scale).round() as i16);
        if batch.len() >= CHUNK {
            flush_batch(&mut writer, &mut batch)?;
        }
    }
    flush_batch(&mut writer, &mut batch)?;
    writer
        .finalize()
        .map_err(|e| Error::audio(out, e.to_string()))?;
    std::fs::rename(&partial, out).map_err(|e| Error::io(out, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beds_go_down_under_speech_and_come_back_in_long_gaps() {
        let s = SAMPLE_RATE as u64;
        let spans = [(s, 2 * s), (2 * s + s / 5, 3 * s), (8 * s, 9 * s)];
        let mut from = 0;
        let at = |t: u64, from: &mut usize| duck_amount(t, &spans, from);
        assert_eq!(at(s / 2, &mut from), 0.0);
        assert_eq!(at(s + s / 2, &mut from), 1.0);
        // A sentence gap of 200 ms stays down.
        assert_eq!(at(2 * s + s / 10, &mut from), 1.0);
        // Two seconds without speech: back up.
        assert_eq!(at(5 * s, &mut from), 0.0);
        assert_eq!(at(8 * s + s / 2, &mut from), 1.0);
    }

    #[test]
    fn a_loud_hit_in_a_mix_is_limited_below_the_ceiling() {
        let dir = tempfile::tempdir().unwrap();
        let s = SAMPLE_RATE as usize;
        let speech_path = dir.path().join("mix.wav");
        crate::audio::write_wav(&speech_path, &vec![0_i16; s], SAMPLE_RATE).unwrap();
        let hit = Placed {
            layer: SoundLayer::Sfx,
            start: (s / 2) as u64,
            end: (s / 2 + 64) as u64,
            audio: Stereo {
                rate: SAMPLE_RATE,
                left: vec![1.0; 64],
                right: vec![-1.0; 64],
            },
        };
        let out = dir.path().join("full.wav");
        mixdown(&speech_path, &out, &[], &[hit]).unwrap();
        let mixed = sound::read_stereo(&out).unwrap();
        assert_eq!(mixed.frames(), s);
        assert!(
            mixed.peak_dbfs() <= sound::CEILING_DBFS + 0.01,
            "{:?}",
            mixed.peak_dbfs()
        );
        // Both channels share one gain, so the hit keeps its stereo shape.
        let at = s / 2 + 32;
        assert!(
            (mixed.left[at] + mixed.right[at]).abs() < 1e-4,
            "{} {}",
            mixed.left[at],
            mixed.right[at]
        );
    }

    #[test]
    fn a_mix_holds_speech_effects_and_a_ducked_bed() {
        let dir = tempfile::tempdir().unwrap();
        let s = SAMPLE_RATE as usize;
        // One second of speech at 0.5 after one second of silence, three seconds in all.
        let mut speech = vec![0_i16; 3 * s];
        for v in &mut speech[s..2 * s] {
            *v = 16_384;
        }
        let speech_path = dir.path().join("mix.wav");
        crate::audio::write_wav(&speech_path, &speech, SAMPLE_RATE).unwrap();
        let bed = Placed {
            layer: SoundLayer::Music,
            start: 0,
            end: 10 * s as u64,
            audio: Stereo {
                rate: SAMPLE_RATE,
                left: vec![0.2; s / 2],
                right: vec![0.2; s / 2],
            },
        };
        let hit = Placed {
            layer: SoundLayer::Sfx,
            start: 2 * s as u64 + s as u64 / 2,
            end: 2 * s as u64 + s as u64 / 2 + 10,
            audio: Stereo {
                rate: SAMPLE_RATE,
                left: vec![0.3; 10],
                right: vec![-0.3; 10],
            },
        };
        let out = dir.path().join("full.wav");
        mixdown(&speech_path, &out, &[(s as u64, 2 * s as u64)], &[bed, hit]).unwrap();
        let mixed = sound::read_stereo(&out).unwrap();
        assert_eq!(mixed.frames(), 3 * s);
        // Under the speech the bed is 10 dB down: 0.5 + 0.2 * 0.316.
        let under = mixed.left[s + s / 2];
        assert!((under - (0.5 + 0.2 * 0.316)).abs() < 0.01, "{under}");
        // The effect lands on its sample, stereo as made (the bed fades out under it).
        let at = 2 * s + s / 2 + 5;
        assert!(
            mixed.left[at] - mixed.right[at] > 0.55,
            "{} {}",
            mixed.left[at],
            mixed.right[at]
        );
        // Fade in: nothing of the bed at the very start.
        assert!(mixed.left[0].abs() < 0.001);
    }
}
