//! Audio plumbing: WAV in and out, silence detection, the mix and its peaks.
//!
//! Everything inside a workspace is mono, 16 bit, 48 kHz. Foreign material is
//! converted once on the way in with the system converter.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Error, Result, SAMPLE_RATE};

/// Samples per peak pair in a peaks file: 10 ms.
pub const PEAK_BUCKET: u32 = 480;

/// Below this level a sample counts as silence (about -48 dBFS).
const SILENCE: i16 = 131;

/// Reads a WAV file as mono 16 bit samples. Returns the samples and the rate.
///
/// # Errors
/// Returns an error when the file is not a readable WAV file.
pub fn read_wav(path: &Path) -> Result<(Vec<i16>, u32)> {
    let mut reader = hound::WavReader::open(path).map_err(|e| Error::audio(path, e.to_string()))?;
    let spec = reader.spec();
    // Workspace clips are already 16-bit mono PCM: read directly without intermediate float buffers.
    if spec.channels == 1
        && spec.bits_per_sample == 16
        && spec.sample_format == hound::SampleFormat::Int
    {
        let mut samples = Vec::with_capacity(reader.len() as usize);
        for sample in reader.samples::<i16>() {
            samples.push(sample.map_err(|e| Error::audio(path, e.to_string()))?);
        }
        return Ok((samples, spec.sample_rate));
    }
    let channels = usize::from(spec.channels.max(1));
    let mono: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => {
            let all: std::result::Result<Vec<f32>, _> = reader.samples::<f32>().collect();
            all.map_err(|e| Error::audio(path, e.to_string()))?
        }
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1_i64 << (spec.bits_per_sample.max(1) - 1)) as f32;
            let all: std::result::Result<Vec<i32>, _> = reader.samples::<i32>().collect();
            all.map_err(|e| Error::audio(path, e.to_string()))?
                .into_iter()
                .map(|s| s as f32 * scale)
                .collect()
        }
    };
    let samples = mono
        .chunks(channels)
        .map(|frame| {
            let value = frame.iter().sum::<f32>() / frame.len() as f32;
            (value.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16
        })
        .collect();
    Ok((samples, spec.sample_rate))
}

/// Writes mono 16 bit samples. The file appears complete or not at all.
///
/// # Errors
/// Returns an error when the file cannot be written.
pub fn write_wav(path: &Path, samples: &[i16], rate: u32) -> Result<()> {
    let partial = partial_path(path);
    clear(&partial)?;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer =
        hound::WavWriter::create(&partial, spec).map_err(|e| Error::audio(path, e.to_string()))?;
    {
        let mut direct = writer.get_i16_writer(samples.len() as u32);
        for &sample in samples {
            direct.write_sample(sample);
        }
        direct
            .flush()
            .map_err(|e| Error::audio(path, e.to_string()))?;
    }
    writer
        .finalize()
        .map_err(|e| Error::audio(path, e.to_string()))?;
    std::fs::rename(&partial, path).map_err(|e| Error::io(path, e))
}

pub(crate) fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    path.with_file_name(name)
}

/// Removes a file or link at `path`, so that what is written there next is a new file. Writing
/// to a name that holds a link writes to wherever the link points, and a script folder can come
/// from someone else with links planted under the names of partial files.
///
/// # Errors
/// Returns an error when something is there and cannot be removed.
pub fn clear(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::io(path, e)),
        _ => Ok(()),
    }
}

/// Writes a file in one step: it appears complete or not at all, and neither a link under its
/// name nor one under the name of its partial file is followed.
///
/// # Errors
/// Returns an error when the file cannot be written.
pub fn write_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    let partial = partial_path(path);
    clear(&partial)?;
    std::fs::write(&partial, contents).map_err(|e| Error::io(&partial, e))?;
    std::fs::rename(&partial, path).map_err(|e| Error::io(path, e))
}

/// Runs a helper program and returns its stdout.
///
/// # Errors
/// Returns an error when the program is missing or exits with a failure.
pub fn run(tool: &str, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
    let output = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| Error::Tool {
            tool: tool.to_owned(),
            message: if e.kind() == std::io::ErrorKind::NotFound {
                "not found".to_owned()
            } else {
                e.to_string()
            },
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: String = stderr
            .trim()
            .chars()
            .rev()
            .take(400)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(Error::Tool {
            tool: tool.to_owned(),
            message: format!("{} ({})", tail, output.status),
        });
    }
    Ok(output.stdout)
}

/// Whether a program can be started from `PATH`.
#[must_use]
pub fn has_tool(tool: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths).any(|dir| dir.join(tool).is_file())
}

/// Converts any audio file the system can decode to the workspace format.
///
/// # Errors
/// Returns an error when the conversion fails.
pub fn convert_to_clip(input: &Path, output: &Path) -> Result<()> {
    let partial = partial_path(output);
    clear(&partial)?;
    let format = format!("LEI16@{SAMPLE_RATE}");
    run(
        "/usr/bin/afconvert",
        &[
            "-f".as_ref(),
            "WAVE".as_ref(),
            "-d".as_ref(),
            format.as_ref(),
            "-c".as_ref(),
            "1".as_ref(),
            input.as_os_str(),
            partial.as_os_str(),
        ],
    )?;
    std::fs::rename(&partial, output).map_err(|e| Error::io(output, e))
}

/// Brings a freshly synthesised file into the workspace format in place and
/// returns its samples.
///
/// # Errors
/// Returns an error when the file cannot be read or converted.
pub fn normalize_clip(path: &Path) -> Result<Vec<i16>> {
    let direct = hound::WavReader::open(path).ok().map(|r| r.spec());
    match direct {
        Some(spec) if spec.sample_rate == SAMPLE_RATE => {
            let (samples, _) = read_wav(path)?;
            let plain = spec.channels == 1
                && spec.bits_per_sample == 16
                && spec.sample_format == hound::SampleFormat::Int;
            if !plain {
                write_wav(path, &samples, SAMPLE_RATE)?;
            }
            Ok(samples)
        }
        _ => {
            let converted = path.with_extension("conv.wav");
            convert_to_clip(path, &converted)?;
            std::fs::rename(&converted, path).map_err(|e| Error::io(path, e))?;
            Ok(read_wav(path)?.0)
        }
    }
}

/// Length of the silence at the start and at the end, in samples.
#[must_use]
pub fn edges(samples: &[i16]) -> (usize, usize) {
    let loud = |s: &i16| s.unsigned_abs() > SILENCE.unsigned_abs();
    match samples.iter().position(loud) {
        None => (samples.len(), 0),
        Some(first) => {
            let last = samples.iter().rposition(loud).unwrap_or(first);
            (first, samples.len() - 1 - last)
        }
    }
}

/// The part of a clip between its silent edges, with a short guard so soft
/// onsets and tails survive.
#[must_use]
pub fn trimmed(samples: &[i16]) -> &[i16] {
    const GUARD: usize = (SAMPLE_RATE / 50) as usize; // 20 ms
    let (lead, trail) = edges(samples);
    if lead >= samples.len() {
        return &samples[..0];
    }
    let start = lead.saturating_sub(GUARD);
    let end = (samples.len() - trail + GUARD).min(samples.len());
    &samples[start..end]
}

/// Root mean square level relative to full scale, 0 to 1.
#[must_use]
pub fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / samples.len() as f64).sqrt() / f64::from(i16::MAX)
}

/// Streams a chapter mix to disk and collects its peaks on the way.
pub struct MixWriter {
    path: PathBuf,
    writer: hound::WavWriter<BufWriter<File>>,
    batch: Vec<i16>,
    peaks: Vec<(i16, i16)>,
    bucket_fill: u32,
    low: i16,
    high: i16,
    total: u64,
}

impl MixWriter {
    const BATCH_LEN: usize = 8192;

    /// # Errors
    /// Returns an error when the file cannot be created.
    pub fn create(path: &Path) -> Result<Self> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let partial = partial_path(path);
        clear(&partial)?;
        let writer = hound::WavWriter::create(&partial, spec)
            .map_err(|e| Error::audio(path, e.to_string()))?;
        Ok(Self {
            path: path.to_owned(),
            writer,
            batch: Vec::with_capacity(Self::BATCH_LEN),
            peaks: Vec::new(),
            bucket_fill: 0,
            low: 0,
            high: 0,
            total: 0,
        })
    }

    /// Position of the next sample.
    #[must_use]
    pub const fn position(&self) -> u64 {
        self.total
    }

    fn flush_batch(&mut self) -> Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        let mut direct = self.writer.get_i16_writer(self.batch.len() as u32);
        for &sample in &self.batch {
            direct.write_sample(sample);
        }
        direct
            .flush()
            .map_err(|e| Error::audio(&self.path, e.to_string()))?;
        self.batch.clear();
        Ok(())
    }

    #[inline]
    fn record_peak(&mut self, sample: i16) {
        if self.bucket_fill == 0 {
            self.low = sample;
            self.high = sample;
        } else {
            self.low = self.low.min(sample);
            self.high = self.high.max(sample);
        }
        self.bucket_fill += 1;
        if self.bucket_fill == PEAK_BUCKET {
            self.peaks.push((self.low, self.high));
            self.bucket_fill = 0;
        }
        self.total += 1;
    }

    fn sample(&mut self, sample: i16) -> Result<()> {
        self.batch.push(sample);
        self.record_peak(sample);
        if self.batch.len() >= Self::BATCH_LEN {
            self.flush_batch()?;
        }
        Ok(())
    }

    /// Appends a clip with a 3 ms fade at both ends, so edges never click.
    ///
    /// # Errors
    /// Returns an error when writing fails.
    pub fn clip(&mut self, samples: &[i16]) -> Result<()> {
        let fade = ((SAMPLE_RATE as usize * 3) / 1000).min(samples.len() / 2);
        let len = samples.len();
        let mid_end = len - fade;
        for (i, &sample) in samples[..fade].iter().enumerate() {
            let gain = i as f32 / fade as f32;
            self.sample((f32::from(sample) * gain).round() as i16)?;
        }
        self.raw(&samples[fade..mid_end])?;
        for (offset, &sample) in samples[mid_end..].iter().enumerate() {
            let from_end = fade - 1 - offset;
            let gain = from_end as f32 / fade as f32;
            self.sample((f32::from(sample) * gain).round() as i16)?;
        }
        Ok(())
    }

    /// Appends samples unchanged.
    ///
    /// # Errors
    /// Returns an error when writing fails.
    pub fn raw(&mut self, samples: &[i16]) -> Result<()> {
        for chunk in samples.chunks(Self::BATCH_LEN) {
            if self.batch.len() + chunk.len() > Self::BATCH_LEN {
                self.flush_batch()?;
            }
            self.batch.extend_from_slice(chunk);
            for &sample in chunk {
                self.record_peak(sample);
            }
        }
        Ok(())
    }

    /// # Errors
    /// Returns an error when writing fails.
    pub fn silence(&mut self, mut samples: u64) -> Result<()> {
        // Fill any open peak bucket first.
        if self.bucket_fill > 0 && samples > 0 {
            let take = u64::from(PEAK_BUCKET - self.bucket_fill).min(samples);
            for _ in 0..take {
                self.sample(0)?;
            }
            samples -= take;
        }
        // Full silent buckets: push (0, 0) peaks directly and write zeros in batches.
        let full_buckets = samples / u64::from(PEAK_BUCKET);
        if full_buckets > 0 {
            self.flush_batch()?;
            self.peaks
                .resize(self.peaks.len() + full_buckets as usize, (0, 0));
            let mut zero_samples = full_buckets * u64::from(PEAK_BUCKET);
            self.total += zero_samples;
            samples -= zero_samples;
            while zero_samples > 0 {
                let chunk = zero_samples.min(Self::BATCH_LEN as u64) as u32;
                let mut direct = self.writer.get_i16_writer(chunk);
                for _ in 0..chunk {
                    direct.write_sample(0);
                }
                direct
                    .flush()
                    .map_err(|e| Error::audio(&self.path, e.to_string()))?;
                zero_samples -= u64::from(chunk);
            }
        }
        for _ in 0..samples {
            self.sample(0)?;
        }
        Ok(())
    }

    /// Finishes the WAV file and writes the peaks next to it.
    ///
    /// # Errors
    /// Returns an error when a file cannot be completed.
    pub fn finish(mut self, peaks_path: &Path) -> Result<u64> {
        self.flush_batch()?;
        if self.bucket_fill > 0 {
            self.peaks.push((self.low, self.high));
        }
        self.writer
            .finalize()
            .map_err(|e| Error::audio(&self.path, e.to_string()))?;
        std::fs::rename(partial_path(&self.path), &self.path)
            .map_err(|e| Error::io(&self.path, e))?;
        write_peaks(peaks_path, &self.peaks)?;
        Ok(self.total)
    }
}

/// Peaks file: `SVPK`, version, sample rate, bucket size and count as little
/// endian u32, then one minimum and maximum (i16) per bucket.
///
/// # Errors
/// Returns an error when the file cannot be written.
pub fn write_peaks(path: &Path, peaks: &[(i16, i16)]) -> Result<()> {
    let partial = partial_path(path);
    clear(&partial)?;
    let file = File::create(&partial).map_err(|e| Error::io(path, e))?;
    let mut out = BufWriter::new(file);
    let mut write = |bytes: &[u8]| out.write_all(bytes).map_err(|e| Error::io(path, e));
    write(b"SVPK")?;
    for value in [1, SAMPLE_RATE, PEAK_BUCKET, peaks.len() as u32] {
        write(&value.to_le_bytes())?;
    }
    for (low, high) in peaks {
        write(&low.to_le_bytes())?;
        write(&high.to_le_bytes())?;
    }
    out.flush().map_err(|e| Error::io(path, e))?;
    drop(out);
    std::fs::rename(&partial, path).map_err(|e| Error::io(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(samples: usize) -> Vec<i16> {
        (0..samples)
            .map(|i| ((i as f32 * 0.05).sin() * 12_000.0) as i16)
            .collect()
    }

    #[test]
    fn wav_round_trip_and_edges() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.wav");
        let mut samples = vec![0_i16; 4800];
        samples.extend(tone(9600));
        samples.extend(vec![0_i16; 2400]);
        write_wav(&path, &samples, SAMPLE_RATE).unwrap();
        let (read, rate) = read_wav(&path).unwrap();
        assert_eq!(rate, SAMPLE_RATE);
        assert_eq!(read, samples);
        let (lead, trail) = edges(&read);
        // The tone starts at zero, so the first loud sample comes a few samples in.
        assert!((4800..4810).contains(&lead), "{lead}");
        assert!((2400..2470).contains(&trail), "{trail}");
        let cut = trimmed(&read);
        assert!(
            cut.len() < samples.len() && cut.len() >= 9600,
            "{}",
            cut.len()
        );
        assert_eq!(edges(&[0, 0, 0]), (3, 0));
        assert!(trimmed(&[0, 0, 0]).is_empty());
    }

    #[test]
    fn mix_positions_and_peaks_are_exact() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("mix.wav");
        let peaks = tmp.path().join("mix.pk");
        let mut mix = MixWriter::create(&path).unwrap();
        mix.silence(crate::ms_to_samples(300)).unwrap();
        assert_eq!(mix.position(), 14_400);
        mix.clip(&tone(48_000)).unwrap();
        mix.silence(100).unwrap();
        let total = mix.finish(&peaks).unwrap();
        assert_eq!(total, 14_400 + 48_000 + 100);
        let (read, _) = read_wav(&path).unwrap();
        assert_eq!(read.len() as u64, total);
        assert!(read[..14_400].iter().all(|s| *s == 0));
        let bytes = std::fs::read(&peaks).unwrap();
        assert_eq!(&bytes[..4], b"SVPK");
        let count = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        assert_eq!(u64::from(count), total.div_ceil(u64::from(PEAK_BUCKET)));
        assert_eq!(bytes.len(), 20 + count as usize * 4);
        // First bucket is silence, a bucket inside the tone is not.
        assert_eq!(&bytes[20..24], &[0, 0, 0, 0]);
        let inside = 20 + 60 * 4;
        let high = i16::from_le_bytes(bytes[inside + 2..inside + 4].try_into().unwrap());
        assert!(high > 6000, "{high}");
    }
}
