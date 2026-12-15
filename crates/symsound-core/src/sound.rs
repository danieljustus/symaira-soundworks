//! Music and sound effects from a description.
//!
//! The model (Stable Audio 3 in the worker, op `compose`) returns stereo float audio at its own
//! rate. Everything after that happens here: a seamless loop, loudness to a target, and the file
//! in the format the caller asked for. Unlike speech, sound is stereo and stays at the rate of the
//! model (44.1 kHz).

use std::collections::VecDeque;
use std::path::Path;

use crate::{Error, Result, audio};

/// Model and variant the worker runs for `compose`.
pub const ENGINE: &str = "sa3";
pub const VARIANT: &str = "medium-int8";
pub const MODEL_ID: &str = "aufklarer/Stable-Audio-3-DiT-Medium-MLX-8bit";
pub const LICENSE: &str = "Stability AI Community License: free below USD 1M yearly revenue";
/// Sampler steps and guidance the model was distilled for.
pub const STEPS: u32 = 8;
pub const CFG: f32 = 1.0;
/// Longest length the model takes, in seconds.
pub const MAX_SECONDS: f32 = 384.0;
/// Highest sample peak after normalising, in dBFS.
pub const CEILING_DBFS: f64 = -1.0;

/// How far the limiter looks ahead for a peak.
const LOOK_AHEAD_MS: f64 = 5.0;
/// How fast the limiter's gain comes back after a peak, in dB per second.
const RELEASE_DB_PER_S: f64 = 30.0;
/// How close to the loudness target a normalised sound must land.
const TOLERANCE_LU: f64 = 0.5;
/// How many passes of gain, limiting and measurement `normalize` makes.
const MAX_PASSES: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Sfx,
    Music,
}

/// Stereo audio, one vector per channel.
#[derive(Clone, Debug, PartialEq)]
pub struct Stereo {
    pub rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

impl Stereo {
    #[must_use]
    pub fn frames(&self) -> usize {
        self.left.len().min(self.right.len())
    }

    #[must_use]
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.rate)
    }

    /// Highest absolute sample in dBFS (`-inf` for silence).
    #[must_use]
    pub fn peak_dbfs(&self) -> f64 {
        let peak = self
            .left
            .iter()
            .chain(&self.right)
            .fold(0.0_f32, |m, s| m.max(s.abs()));
        20.0 * f64::from(peak).log10()
    }
}

/// Reads a WAV file as stereo float samples. A mono file gives the same samples on both sides.
///
/// # Errors
/// Returns an error when the file is not a readable WAV file.
pub fn read_stereo(path: &Path) -> Result<Stereo> {
    let mut reader = hound::WavReader::open(path).map_err(|e| Error::audio(path, e.to_string()))?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()
            .map_err(|e| Error::audio(path, e.to_string()))?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1_i64 << (spec.bits_per_sample.max(1) - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 * scale))
                .collect::<std::result::Result<_, _>>()
                .map_err(|e| Error::audio(path, e.to_string()))?
        }
    };
    let channels = usize::from(spec.channels.max(1));
    let (left, right) = samples
        .chunks_exact(channels)
        .map(|frame| (frame[0], frame[if channels > 1 { 1 } else { 0 }]))
        .unzip();
    Ok(Stereo {
        rate: spec.sample_rate,
        left,
        right,
    })
}

/// Writes 16 bit stereo. The file appears complete or not at all.
///
/// # Errors
/// Returns an error when the file cannot be written.
pub fn write_stereo(path: &Path, audio: &Stereo) -> Result<()> {
    let partial = audio::partial_path(path);
    audio::clear(&partial)?;
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: audio.rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::create(&partial, spec).map_err(|e| Error::audio(path, e.to_string()))?;
    let scale = f32::from(i16::MAX);
    for i in 0..audio.frames() {
        for sample in [audio.left[i], audio.right[i]] {
            writer
                .write_sample((sample.clamp(-1.0, 1.0) * scale).round() as i16)
                .map_err(|e| Error::audio(path, e.to_string()))?;
        }
    }
    writer
        .finalize()
        .map_err(|e| Error::audio(path, e.to_string()))?;
    std::fs::rename(&partial, path).map_err(|e| Error::io(path, e))
}

/// Length of the crossfade that closes a loop of `seconds`.
#[must_use]
pub fn loop_fade(seconds: f32) -> f32 {
    (seconds / 10.0).clamp(0.25, 2.0)
}

/// Turns audio that is `fade` frames longer than wanted into a loop of `len` frames: the extra
/// tail is crossfaded (equal power) into the start, so the end runs on into the start without a
/// jump. Shorter input is returned as it is.
#[must_use]
pub fn make_loop(audio: &Stereo, len: usize) -> Stereo {
    let total = audio.frames();
    if total <= len {
        return audio.clone();
    }
    let fade = (total - len).min(len);
    let close = |channel: &[f32]| -> Vec<f32> {
        let mut out = channel[..len].to_vec();
        for (i, sample) in out.iter_mut().take(fade).enumerate() {
            let t = (i as f32 + 0.5) / fade as f32 * std::f32::consts::FRAC_PI_2;
            *sample = channel[len + i] * t.cos() + channel[i] * t.sin();
        }
        out
    };
    Stereo {
        rate: audio.rate,
        left: close(&audio.left),
        right: close(&audio.right),
    }
}

/// A second order filter section (direct form I).
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

/// Running state of one second order filter section.
#[derive(Clone, Copy, Default)]
struct BiquadState {
    x1: f64,
    x2: f64,
    y1: f64,
    y2: f64,
}

impl Biquad {
    #[inline]
    fn step(self, state: &mut BiquadState, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * state.x1 + self.b[2] * state.x2
            - self.a[0] * state.y1
            - self.a[1] * state.y2;
        state.x2 = state.x1;
        state.x1 = x;
        state.y2 = state.y1;
        state.y1 = y;
        y
    }
}

/// The two stages of the K weighting of ITU-R BS.1770 for any sample rate, derived the way
/// libebur128 does it (bilinear transform with the constants that reproduce the 48 kHz filters
/// printed in the standard).
fn k_weighting(rate: u32) -> [Biquad; 2] {
    let fs = f64::from(rate);
    let shelf = {
        let (f0, gain_db, q) = (
            1_681.974_450_955_533,
            3.999_843_853_973_347,
            0.707_175_236_955_419_6,
        );
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let vh = 10_f64.powf(gain_db / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        }
    };
    let high_pass = {
        let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        }
    };
    [shelf, high_pass]
}

/// Streaming BS.1770-4 loudness computation over K-weighted frame energies (`l^2 + r^2`).
///
/// For clips at least 400 ms long whose block size is divisible by 4 (all standard rates:
/// 44.1 kHz, 48 kHz, etc.), every sample is filtered and squared once into 100 ms sub-blocks,
/// avoiding multi-hundred-megabyte per-sample `Vec<f64>` allocations.
fn loudness_from_energies(rate: u32, energies: impl Iterator<Item = f64>) -> Option<f64> {
    let nominal = (f64::from(rate) * 0.4) as usize;
    let mut blocks: Vec<f64> = Vec::new();
    if nominal >= 4 && nominal.is_multiple_of(4) {
        let step = nominal / 4;
        let mut ring = [0.0_f64; 4];
        let mut ring_len = 0usize;
        let mut sub_sum = 0.0_f64;
        let mut sub_count = 0usize;
        let mut total_sum = 0.0_f64;
        let mut total_count = 0usize;
        for e in energies {
            total_sum += e;
            total_count += 1;
            sub_sum += e;
            sub_count += 1;
            if sub_count == step {
                ring[ring_len % 4] = sub_sum;
                ring_len += 1;
                sub_sum = 0.0;
                sub_count = 0;
                if ring_len >= 4 {
                    let sum = ring[0] + ring[1] + ring[2] + ring[3];
                    blocks.push(sum / nominal as f64);
                }
            }
        }
        if total_count == 0 {
            return None;
        }
        if blocks.is_empty() {
            // Shorter than one 400 ms block: measure the whole clip as one block.
            blocks.push(total_sum / total_count as f64);
        }
    } else {
        let all: Vec<f64> = energies.collect();
        let frames = all.len();
        if frames == 0 {
            return None;
        }
        let block = nominal.min(frames);
        let step = (block / 4).max(1);
        for start in (0..=frames - block).step_by(step) {
            let sum: f64 = all[start..start + block].iter().sum();
            blocks.push(sum / block as f64);
        }
    }
    let lufs = |p: f64| -0.691 + 10.0 * p.log10();
    let gated_mean = |threshold: f64| -> Option<f64> {
        let mut sum = 0.0;
        let mut count = 0usize;
        for &p in &blocks {
            if lufs(p) > threshold {
                sum += p;
                count += 1;
            }
        }
        (count > 0).then(|| sum / count as f64)
    };
    let relative = lufs(gated_mean(-70.0)?) - 10.0;
    gated_mean(relative.max(-70.0)).map(lufs)
}

/// Integrated loudness in LUFS after ITU-R BS.1770-4: K weighting, 400 ms blocks with 75 %
/// overlap, absolute gate at -70 LUFS, relative gate 10 LU below. A clip shorter than one block
/// is measured as one block. `None` for silence.
#[must_use]
pub fn loudness(audio: &Stereo) -> Option<f64> {
    let [shelf, high_pass] = k_weighting(audio.rate);
    let mut ls = BiquadState::default();
    let mut lh = BiquadState::default();
    let mut rs = BiquadState::default();
    let mut rh = BiquadState::default();
    let energies = audio.left.iter().zip(&audio.right).map(move |(&l, &r)| {
        let wl = high_pass.step(&mut lh, shelf.step(&mut ls, f64::from(l)));
        let wr = high_pass.step(&mut rh, shelf.step(&mut rs, f64::from(r)));
        wl * wl + wr * wr
    });
    loudness_from_energies(audio.rate, energies)
}

/// Integrated loudness of a mono stream treated as dual-mono stereo, without buffering samples.
#[must_use]
pub(crate) fn loudness_mono(rate: u32, samples: impl Iterator<Item = f32>) -> Option<f64> {
    let [shelf, high_pass] = k_weighting(rate);
    let mut s = BiquadState::default();
    let mut h = BiquadState::default();
    let energies = samples.map(move |sample| {
        let w = high_pass.step(&mut h, shelf.step(&mut s, f64::from(sample)));
        2.0 * w * w
    });
    loudness_from_energies(rate, energies)
}

/// Stereo-linked look-ahead peak limiter. One gain per frame is shared by both channels: it is
/// the smallest gain that keeps every sample in the next few milliseconds below
/// [`CEILING_DBFS`]. The gain drops into a peak at once and returns at a fixed dB rate, so a
/// short hit does not hold down the sound around it any longer than necessary.
pub struct Limiter {
    /// Frames waiting for their look-ahead window to fill.
    pending: VecDeque<(f32, f32)>,
    /// Candidates for the highest sample in the window, newest values replacing smaller ones.
    peaks: VecDeque<(u64, f32)>,
    index: u64,
    look: usize,
    release: f64,
    gain: f64,
    ceiling: f64,
}

impl Limiter {
    #[must_use]
    pub fn new(rate: u32) -> Self {
        let look = ((f64::from(rate) * LOOK_AHEAD_MS / 1000.0).round() as usize).max(1);
        Self {
            pending: VecDeque::with_capacity(look),
            peaks: VecDeque::with_capacity(look + 1),
            index: 0,
            look,
            // Above 1: the gain climbs back by RELEASE_DB_PER_S once a peak has passed.
            release: 10_f64.powf(RELEASE_DB_PER_S / (20.0 * f64::from(rate))),
            gain: 1.0,
            ceiling: 10_f64.powf(CEILING_DBFS / 20.0),
        }
    }

    /// Feeds one stereo frame; a limited frame comes back once look-ahead is available.
    pub fn push(&mut self, left: f32, right: f32) -> Option<(f32, f32)> {
        let amplitude = left.abs().max(right.abs());
        let index = self.index;
        self.index += 1;
        while self.peaks.back().is_some_and(|&(_, a)| a <= amplitude) {
            self.peaks.pop_back();
        }
        self.peaks.push_back((index, amplitude));
        self.pending.push_back((left, right));
        if self.pending.len() >= self.look {
            self.emit()
        } else {
            None
        }
    }

    /// Flushes the last frames, whose look-ahead ends with the audio.
    pub fn finish(&mut self) -> Option<(f32, f32)> {
        self.emit()
    }

    /// Applies the current gain to the oldest frame, after updating it from the window.
    fn emit(&mut self) -> Option<(f32, f32)> {
        let (left, right) = self.pending.pop_front()?;
        let index = self.index - self.pending.len() as u64 - 1;
        while self.peaks.front().is_some_and(|&(i, _)| i < index) {
            self.peaks.pop_front();
        }
        let peak = f64::from(self.peaks.front().map_or(0.0, |&(_, a)| a));
        let wanted = if peak > 0.0 {
            (self.ceiling / peak).min(1.0)
        } else {
            1.0
        };
        self.gain = if wanted > self.gain {
            (self.gain * self.release).min(wanted)
        } else {
            wanted
        };
        Some((
            (f64::from(left) * self.gain) as f32,
            (f64::from(right) * self.gain) as f32,
        ))
    }
}

/// Limits a whole sound in place with the same gain for both channels.
fn limit(audio: &mut Stereo) {
    let mut limiter = Limiter::new(audio.rate);
    let mut left = Vec::with_capacity(audio.frames());
    let mut right = Vec::with_capacity(audio.frames());
    for i in 0..audio.frames() {
        if let Some(frame) = limiter.push(audio.left[i], audio.right[i]) {
            left.push(frame.0);
            right.push(frame.1);
        }
    }
    while let Some(frame) = limiter.finish() {
        left.push(frame.0);
        right.push(frame.1);
    }
    audio.left = left;
    audio.right = right;
}

/// What normalising did.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Level {
    pub gain_db: f64,
    pub lufs: Option<f64>,
    pub peak_dbfs: f64,
}

/// Brings the audio to `target` LUFS. Each pass applies the missing gain, limits the peaks and
/// measures again: a short, loud hit is kept under [`CEILING_DBFS`] without leaving the rest of
/// the sound below the target. Stops within [`TOLERANCE_LU`] or after [`MAX_PASSES`] passes.
#[must_use]
pub fn normalize(audio: &mut Stereo, target: f64) -> Level {
    let Some(initial) = loudness(audio) else {
        return Level {
            gain_db: 0.0,
            lufs: None,
            peak_dbfs: audio.peak_dbfs(),
        };
    };
    let mut measured = initial;
    for _ in 0..MAX_PASSES {
        let step = target - measured;
        let gain = 10_f64.powf(step / 20.0);
        for sample in audio.left.iter_mut().chain(audio.right.iter_mut()) {
            *sample = (f64::from(*sample) * gain) as f32;
        }
        limit(audio);
        let Some(after) = loudness(audio) else { break };
        let error = (target - after).abs();
        let progress = (target - measured).abs() - error;
        measured = after;
        if error <= TOLERANCE_LU || progress < 0.01 {
            break;
        }
    }
    Level {
        gain_db: measured - initial,
        lufs: Some(measured),
        peak_dbfs: audio.peak_dbfs(),
    }
}

/// File formats for sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Wav,
    M4a,
    Mp3,
}

impl Format {
    #[must_use]
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_lowercase().as_str() {
            "wav" => Some(Self::Wav),
            "m4a" => Some(Self::M4a),
            "mp3" => Some(Self::Mp3),
            _ => None,
        }
    }
}

/// Writes `audio` to `out` in the format its name asks for: WAV directly, M4A through the system
/// encoder, MP3 through FFmpeg. Both at 192 kbit/s.
///
/// # Errors
/// Returns an error for another file ending or when encoding fails.
pub fn write(audio: &Stereo, out: &Path) -> Result<()> {
    let format = Format::from_path(out).ok_or_else(|| {
        Error::Other(format!(
            "{}: the name must end in .wav, .m4a or .mp3",
            out.display()
        ))
    })?;
    if format == Format::Wav {
        return write_stereo(out, audio);
    }
    let wav = out.with_extension("partial.wav");
    write_stereo(&wav, audio)?;
    let partial = out.with_extension(format!(
        "partial.{}",
        if format == Format::M4a { "m4a" } else { "mp3" }
    ));
    audio::clear(&partial)?;
    let result = match format {
        Format::M4a => audio::run(
            "/usr/bin/afconvert",
            &[
                "-f".as_ref(),
                "m4af".as_ref(),
                "-d".as_ref(),
                "aac".as_ref(),
                "-b".as_ref(),
                "192000".as_ref(),
                wav.as_os_str(),
                partial.as_os_str(),
            ],
        ),
        _ => audio::run(
            "ffmpeg",
            &[
                "-v".as_ref(),
                "error".as_ref(),
                "-y".as_ref(),
                "-i".as_ref(),
                wav.as_os_str(),
                "-c:a".as_ref(),
                "libmp3lame".as_ref(),
                "-b:a".as_ref(),
                "192k".as_ref(),
                partial.as_os_str(),
            ],
        ),
    };
    let _ = std::fs::remove_file(&wav);
    result?;
    std::fs::rename(&partial, out).map_err(|e| Error::io(out, e))
}

/// Converts what the model wrote (float stereo at its own rate) into a clip of the workspace's
/// rate, still float stereo, with the system converter. The file appears complete or not at all.
///
/// # Errors
/// Returns an error when the conversion fails.
pub fn convert(input: &Path, output: &Path, rate: u32) -> Result<()> {
    let partial = audio::partial_path(output);
    audio::clear(&partial)?;
    let format = format!("LEF32@{rate}");
    audio::run(
        "/usr/bin/afconvert",
        &[
            "-f".as_ref(),
            "WAVE".as_ref(),
            "-d".as_ref(),
            format.as_ref(),
            "-c".as_ref(),
            "2".as_ref(),
            input.as_os_str(),
            partial.as_os_str(),
        ],
    )?;
    std::fs::rename(&partial, output).map_err(|e| Error::io(output, e))
}

/// Cuts silence (below -50 dBFS) off the end of a sound effect, keeping 50 ms of it and
/// fading the last 20 ms, so a script does not wait for nothing.
pub fn trim_tail(audio: &mut Stereo) {
    let threshold = 10_f32.powf(-50.0 / 20.0);
    let frames = audio.frames();
    let last = (0..frames)
        .rev()
        .find(|&i| audio.left[i].abs() > threshold || audio.right[i].abs() > threshold);
    let keep = (audio.rate as usize / 20).min(frames);
    let end = last
        .map_or(keep, |last| (last + 1 + keep).min(frames))
        .max(1);
    audio.left.truncate(end);
    audio.right.truncate(end);
    let fade = (audio.rate as usize / 50).min(end);
    for k in 0..fade {
        let gain = k as f32 / fade as f32;
        audio.left[end - 1 - k] *= gain;
        audio.right[end - 1 - k] *= gain;
    }
}

/// Name of a clip of the model: a hash of everything that decides how it sounds.
#[must_use]
pub fn clip_key(description: &str, make_seconds: f32, seed: u64) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for part in [
        "sound1",
        ENGINE,
        MODEL_ID,
        description.trim(),
        &format!("{make_seconds:.3}"),
        &STEPS.to_string(),
        &format!("{CFG:.3}"),
        &seed.to_string(),
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hex::encode(&hasher.finalize()[..16])
}

/// Seed for a description when none is given: the same description gives the same sound.
#[must_use]
pub fn default_seed(prompt: &str) -> u64 {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(prompt.trim().as_bytes());
    u64::from_be_bytes(digest[..8].try_into().unwrap_or_default()) >> 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, seconds: f64, freq: f64, left: f32, right: f32) -> Stereo {
        let n = (f64::from(rate) * seconds) as usize;
        let wave: Vec<f32> = (0..n)
            .map(|i| (std::f64::consts::TAU * freq * i as f64 / f64::from(rate)).sin() as f32)
            .collect();
        Stereo {
            rate,
            left: wave.iter().map(|s| s * left).collect(),
            right: wave.iter().map(|s| s * right).collect(),
        }
    }

    #[test]
    fn k_weighting_matches_the_standard_at_48k() {
        // Coefficients printed in ITU-R BS.1770-4, table 1 and 2.
        let [shelf, high_pass] = k_weighting(48_000);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(close(shelf.b[0], 1.535_124_859_586_97));
        assert!(close(shelf.b[1], -2.691_696_189_406_38));
        assert!(close(shelf.b[2], 1.198_392_810_852_85));
        assert!(close(shelf.a[0], -1.690_659_293_182_41));
        assert!(close(shelf.a[1], 0.732_480_774_215_85));
        assert!(close(high_pass.a[0], -1.990_047_454_833_98));
        assert!(close(high_pass.a[1], 0.990_072_250_366_21));
    }

    #[test]
    fn full_scale_sine_in_one_channel_is_minus_three_lufs() {
        // BS.1770: a 0 dBFS 997 Hz sine in one channel reads -3.01 LUFS, in both 0 LUFS.
        let one = loudness(&sine(48_000, 3.0, 997.0, 1.0, 0.0)).unwrap();
        assert!((one + 3.01).abs() < 0.05, "{one}");
        let both = loudness(&sine(44_100, 3.0, 997.0, 1.0, 1.0)).unwrap();
        assert!(both.abs() < 0.05, "{both}");
        assert!(loudness(&sine(48_000, 1.0, 997.0, 0.0, 0.0)).is_none());
        // Streaming dual-mono matches stereo loudness on both multi-block and sub-block clips.
        for seconds in [0.1, 2.5] {
            let stereo = sine(48_000, seconds, 440.0, 0.25, 0.25);
            let a = loudness(&stereo).unwrap();
            let b = loudness_mono(48_000, stereo.left.iter().copied()).unwrap();
            assert!((a - b).abs() < 1e-10, "{seconds}s: {a} vs {b}");
        }
    }

    #[test]
    fn normalising_reaches_the_target_or_stops_at_the_ceiling() {
        let mut quiet = sine(44_100, 2.0, 440.0, 0.05, 0.05);
        let level = normalize(&mut quiet, -16.0);
        assert!((level.lufs.unwrap() + 16.0).abs() < 0.05, "{level:?}");
        // A full scale sine cannot get louder without clipping.
        let mut loud = sine(44_100, 2.0, 440.0, 0.9, 0.9);
        let level = normalize(&mut loud, 0.0);
        assert!((level.peak_dbfs - CEILING_DBFS).abs() < 0.01, "{level:?}");
        assert!(level.lufs.unwrap() < 0.0);
    }

    #[test]
    fn normalising_without_a_peak_keeps_the_old_gain() {
        let mut audio = sine(44_100, 2.0, 440.0, 0.05, 0.05);
        let before = audio.clone();
        let expected_gain = 10_f64.powf((-16.0 - loudness(&before).unwrap()) / 20.0) as f32;
        let level = normalize(&mut audio, -16.0);
        for (got, was) in audio.left.iter().zip(&before.left) {
            assert!((got - was * expected_gain).abs() < 1e-5, "{got}");
        }
        assert!((level.lufs.unwrap() + 16.0).abs() < 0.1, "{level:?}");
    }

    #[test]
    fn a_short_full_scale_hit_reaches_the_loudness_target() {
        let rate = 44_100;
        let frames = rate as usize * 3;
        let mut audio = Stereo {
            rate,
            left: vec![0.0; frames],
            right: vec![0.0; frames],
        };
        for i in 0..frames {
            let tone =
                (std::f64::consts::TAU * 997.0 * i as f64 / f64::from(rate)).sin() as f32 * 0.015;
            audio.left[i] = tone;
            audio.right[i] = tone;
        }
        // A quiet body with one very short, full-scale hit in the middle.
        let hit = frames / 2;
        for i in hit..hit + rate as usize / 200 {
            audio.left[i] = 1.0;
            audio.right[i] = 1.0;
        }
        let level = normalize(&mut audio, -16.0);
        println!(
            "high-crest measurement: {:.2} LUFS, {:.2} dBFS peak",
            level.lufs.unwrap(),
            level.peak_dbfs
        );
        assert!((level.lufs.unwrap() + 16.0).abs() <= 0.5, "{level:?}");
        assert!(audio.peak_dbfs() <= CEILING_DBFS + 1e-6, "{level:?}");
    }

    #[test]
    fn the_limiter_gives_the_sound_back_after_a_peak() {
        let rate = 48_000;
        let mut limiter = Limiter::new(rate);
        let mut out = Vec::new();
        // One full-scale hit, then four seconds of a quiet, steady signal.
        for i in 0..rate as usize * 4 {
            let s = if i < 100 { 1.0 } else { 0.1 };
            if let Some((left, _)) = limiter.push(s, s) {
                out.push(left);
            }
        }
        while let Some((left, _)) = limiter.finish() {
            out.push(left);
        }
        // The hit is held below the ceiling, and the quiet part comes back to full level
        // instead of fading away.
        let ceiling = 10_f32.powf(CEILING_DBFS as f32 / 20.0);
        assert!(out[..200].iter().all(|s| s.abs() <= ceiling + 1e-6));
        let tail = &out[out.len() - rate as usize..];
        assert!(
            tail.iter().all(|s| (s - 0.1).abs() < 1e-4),
            "tail {:?}",
            &tail[..4]
        );
    }

    #[test]
    fn a_loop_ends_where_it_starts() {
        let rate = 1000;
        // A ramp makes every frame different, so the joins can be checked by value.
        let n = 1200;
        let ramp: Vec<f32> = (0..n).map(|i| i as f32).collect();
        let audio = Stereo {
            rate,
            left: ramp.clone(),
            right: ramp,
        };
        let looped = make_loop(&audio, 1000);
        assert_eq!(looped.frames(), 1000);
        // The first frame is almost the frame that followed the cut, the last is untouched, and
        // after the fade the original continues.
        assert!((looped.left[0] - 1000.0).abs() < 5.0, "{}", looped.left[0]);
        assert_eq!(looped.left[999], 999.0);
        assert_eq!(looped.left[200], 200.0);
        // Equal power: the fade adds a little of the tail at its very end.
        assert!(
            (looped.left[199] - 199.0).abs() < 6.0,
            "{}",
            looped.left[199]
        );
    }

    #[test]
    fn stereo_files_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let audio = sine(44_100, 0.1, 440.0, 0.5, -0.25);
        write_stereo(&path, &audio).unwrap();
        let back = read_stereo(&path).unwrap();
        assert_eq!(back.rate, 44_100);
        assert_eq!(back.frames(), audio.frames());
        assert!((back.left[100] - audio.left[100]).abs() < 1e-4);
        assert!((back.right[100] - audio.right[100]).abs() < 1e-4);
    }

    #[test]
    fn a_silent_tail_is_cut_off() {
        let mut audio = sine(1000, 1.0, 50.0, 0.5, 0.5);
        audio.left.extend(vec![0.0; 2000]);
        audio.right.extend(vec![0.0; 2000]);
        trim_tail(&mut audio);
        assert_eq!(audio.frames(), 1000 + 50);
        assert_eq!(audio.left[audio.frames() - 1], 0.0);
    }

    #[test]
    fn seeds_follow_the_description() {
        assert_eq!(default_seed("door creaks"), default_seed(" door creaks "));
        assert_ne!(default_seed("door creaks"), default_seed("door slams"));
    }
}
