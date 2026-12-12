//! A new voice from traits: gender, age, pitch and the rest, turned into the description the
//! voice model reads.
//!
//! VoxCPM2 makes a new voice from a free-text description only; it has no parameter for pitch
//! or age. The traits are therefore words, written in English because the model follows
//! English descriptions most reliably, and the model decides what it makes of them. What it
//! made is kept as the reference recording of the voice, so the traits matter only while a
//! voice is designed; they are stored with it to design it again, never hashed into clips.
//!
//! Brightness, fullness, edge and presence follow the timbre descriptors of VCTK-RVA (Sheng et
//! al., "Voice Attribute Editing with Text Prompt", arXiv:2404.08857): 18 words that speech
//! experts used most for how voices differ. Low is pitch; pure, transparent, coarse, husky and
//! hoarse are what texture says. Words did not work for the first three: on 11 December 2026
//! "muffled" and "bright", and longer phrases, moved neither the spectral centroid nor the energy
//! above 3 kHz in one direction over three variants; "dark" lowered the pitch instead. A filter on
//! the reference recording did, and a clone keeps it (high band -34.7 dB in a filtered reference,
//! -37.9 dB in a sentence the clone spoke). So brightness, fullness and edge filter the recording
//! the model made ([`DesignSettings::shape`]); presence stays a word, since no filter says
//! magnetic. The words of the first five traits stay as they were: a voice designed with them
//! must come out the same when it is designed again.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Seed of the first variant. `symsound voice add --design` used it before variants existed,
/// so variant 1 of a description is the voice that command made.
pub const FIRST_SEED: u64 = 20_261_113;

/// Steps of a trait: -2 to 2, 0 leaves it to the model.
pub const STEPS: std::ops::RangeInclusive<i8> = -2..=2;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Gender {
    Female,
    Male,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Age {
    Child,
    Young,
    Adult,
    Middle,
    Old,
}

/// Everything a designed voice was made from. Stored as `[designed]` in `voice.toml`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DesignSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<Gender>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age: Option<Age>,
    /// Deep (-2) to high (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pitch: i8,
    /// Cool and matter-of-fact (-2) to warm (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub warmth: i8,
    /// Clear and smooth (-2) to rough (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub texture: i8,
    /// Muffled (-2) to clear (2); a filter, see [`Self::shape`].
    #[serde(default, skip_serializing_if = "is_zero")]
    pub brightness: i8,
    /// Thin (-2) to full (2); a filter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fullness: i8,
    /// Soft (-2) to sharp (2); a filter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub edge: i8,
    /// Flat (-2) to magnetic (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub presence: i8,
    /// Calm (-2) to lively (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub energy: i8,
    /// Slow (-2) to fast (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pace: i8,
    /// Free description, added after the traits.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub describe: String,
    /// Which of the voices that fit the description: another variant is another seed.
    #[serde(default = "first_variant")]
    pub variant: u32,
    /// How strictly the model follows the description (`cfg_value`), 1.0 to 3.0.
    #[serde(default = "usual_strength")]
    pub strength: f32,
    /// Diffusion steps of the model, 4 to 30. More is slower.
    #[serde(default = "usual_steps")]
    pub steps: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(value: &i8) -> bool {
    *value == 0
}

const fn first_variant() -> u32 {
    1
}

const fn usual_strength() -> f32 {
    2.0
}

const fn usual_steps() -> u32 {
    10
}

impl DesignSettings {
    /// Settings that only carry a free description, as `voice add --design "…"` gives.
    #[must_use]
    pub fn described(text: &str) -> Self {
        Self {
            describe: text.trim().to_owned(),
            ..Self::usual()
        }
    }

    /// No trait set, the usual model settings.
    #[must_use]
    pub fn usual() -> Self {
        Self {
            variant: first_variant(),
            strength: usual_strength(),
            steps: usual_steps(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn seed(&self) -> u64 {
        FIRST_SEED + u64::from(self.variant.max(1) - 1)
    }

    /// # Errors
    /// Returns an error naming the first value out of range, or when nothing describes the voice.
    pub fn validate(&self) -> Result<()> {
        for (name, value) in [
            ("pitch", self.pitch),
            ("warmth", self.warmth),
            ("texture", self.texture),
            ("brightness", self.brightness),
            ("fullness", self.fullness),
            ("edge", self.edge),
            ("presence", self.presence),
            ("energy", self.energy),
            ("pace", self.pace),
        ] {
            if !STEPS.contains(&value) {
                return Err(Error::Other(format!("{name} must be between -2 and 2")));
            }
        }
        if self.variant == 0 {
            return Err(Error::Other("variant starts at 1".into()));
        }
        if !(1.0..=3.0).contains(&self.strength) {
            return Err(Error::Other("strength must be between 1.0 and 3.0".into()));
        }
        if !(4..=30).contains(&self.steps) {
            return Err(Error::Other("steps must be between 4 and 30".into()));
        }
        if self.description().is_empty() && self.shapes_sound() {
            return Err(Error::Other(
                "brightness, fullness and edge only filter the voice the model makes: describe it, or set gender, age or another trait too".into(),
            ));
        }
        if self.description().is_empty() {
            return Err(Error::Other(
                "describe the voice or set at least one trait (gender, age, pitch, …)".into(),
            ));
        }
        Ok(())
    }

    /// The description the model reads, e.g. `A middle-aged woman, deep voice, warm and
    /// friendly tone. Reads like a bedtime story.` Empty when nothing is set.
    #[must_use]
    pub fn description(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(subject) = self.subject() {
            parts.push(subject.to_owned());
        }
        let traits = [
            pick(
                self.pitch,
                [
                    "very deep voice",
                    "deep voice",
                    "high voice",
                    "very high voice",
                ],
            ),
            pick(
                self.warmth,
                [
                    "cool, matter-of-fact tone",
                    "neutral, slightly reserved tone",
                    "warm and friendly tone",
                    "very warm, gentle tone",
                ],
            ),
            pick(
                self.texture,
                [
                    "very clear, smooth voice",
                    "clear voice",
                    "slightly husky voice",
                    "rough, gravelly voice",
                ],
            ),
            pick(
                self.energy,
                [
                    "very calm and quiet",
                    "calm",
                    "lively",
                    "very energetic and animated",
                ],
            ),
            pick(
                self.pace,
                [
                    "speaks very slowly",
                    "speaks slowly",
                    "speaks briskly",
                    "speaks fast",
                ],
            ),
        ];
        parts.extend(traits.into_iter().flatten().map(str::to_owned));
        let mut text = parts.join(", ");
        if !text.is_empty() {
            // "A woman" and "deep voice, calm" alike start with a capital and end a sentence.
            let mut chars = text.chars();
            if let Some(first) = chars.next() {
                text = first.to_uppercase().chain(chars).collect();
            }
            text.push('.');
        }
        // Brightness, fullness and edge are filters, not words; see `shape`. Presence is a
        // sentence of its own so it reads as the sound of the voice, not as charisma.
        if let Some(presence) = pick(
            self.presence,
            ["very flat and plain", "flat", "magnetic", "very magnetic"],
        ) {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!("Voice timbre: {presence}."));
        }
        let free = self
            .describe
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        match (text.is_empty(), free.is_empty()) {
            (_, true) => text,
            (true, false) => free,
            (false, false) => format!("{text} {free}"),
        }
    }

    /// Whether [`Self::shape`] changes the recording.
    #[must_use]
    pub fn shapes_sound(&self) -> bool {
        self.brightness != 0 || self.fullness != 0 || self.edge != 0
    }

    /// The recording the model made, filtered for brightness (a high shelf at 3 kHz), fullness
    /// (a low shelf at 250 Hz) and edge (a peak at 2.5 kHz), at the level it had and below full
    /// scale. The same settings filter the same way, so designing again gives the same voice.
    #[must_use]
    pub fn shape(&self, samples: &[i16], rate: u32) -> Vec<i16> {
        if !self.shapes_sound() || samples.is_empty() {
            return samples.to_vec();
        }
        let rate = f64::from(rate);
        let mut filters = Vec::new();
        if let Some(db) = gain(self.brightness, [-12.0, -6.0, 4.0, 8.0]) {
            filters.push(Biquad::new(Band::HighShelf, 3000.0, db, rate));
        }
        if let Some(db) = gain(self.fullness, [-12.0, -6.0, 3.0, 6.0]) {
            filters.push(Biquad::new(Band::LowShelf, 250.0, db, rate));
        }
        if let Some(db) = gain(self.edge, [-8.0, -4.0, 4.0, 8.0]) {
            filters.push(Biquad::new(Band::Peak, 2500.0, db, rate));
        }
        let mut out: Vec<f64> = samples.iter().map(|&s| f64::from(s)).collect();
        for filter in &mut filters {
            for sample in &mut out {
                *sample = filter.run(*sample);
            }
        }
        // Same loudness as before, and no sample past 95 % of full scale.
        let energy = |v: &mut dyn Iterator<Item = f64>| v.map(|s| s * s).sum::<f64>();
        let before = energy(&mut samples.iter().map(|&s| f64::from(s)));
        let after = energy(&mut out.iter().copied());
        let mut scale = if after > 0.0 {
            (before / after).sqrt()
        } else {
            1.0
        };
        let peak = out.iter().fold(0.0_f64, |m, s| m.max(s.abs())) * scale;
        let limit = 0.95 * f64::from(i16::MAX);
        if peak > limit {
            scale *= limit / peak;
        }
        out.iter()
            .map(|s| {
                (s * scale)
                    .round()
                    .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
            })
            .collect()
    }

    fn subject(&self) -> Option<&'static str> {
        Some(match (self.gender, self.age) {
            (None, None) => return None,
            (Some(Gender::Female), None | Some(Age::Adult)) => "a woman",
            (Some(Gender::Male), None | Some(Age::Adult)) => "a man",
            (Some(Gender::Female), Some(Age::Child)) => "a girl",
            (Some(Gender::Male), Some(Age::Child)) => "a boy",
            (Some(Gender::Female), Some(Age::Young)) => "a young woman",
            (Some(Gender::Male), Some(Age::Young)) => "a young man",
            (Some(Gender::Female), Some(Age::Middle)) => "a middle-aged woman",
            (Some(Gender::Male), Some(Age::Middle)) => "a middle-aged man",
            (Some(Gender::Female), Some(Age::Old)) => "an elderly woman",
            (Some(Gender::Male), Some(Age::Old)) => "an elderly man",
            (None, Some(Age::Child)) => "a child",
            (None, Some(Age::Young)) => "a young adult",
            (None, Some(Age::Adult)) => "an adult",
            (None, Some(Age::Middle)) => "a middle-aged person",
            (None, Some(Age::Old)) => "an elderly person",
        })
    }
}

/// The phrase for a step: -2, -1, 1, 2; nothing for 0.
fn pick(value: i8, words: [&'static str; 4]) -> Option<&'static str> {
    match value {
        ..=-2 => Some(words[0]),
        -1 => Some(words[1]),
        0 => None,
        1 => Some(words[2]),
        2.. => Some(words[3]),
    }
}

/// The gain in dB for a step: -2, -1, 1, 2; nothing for 0.
fn gain(value: i8, gains: [f64; 4]) -> Option<f64> {
    match value {
        ..=-2 => Some(gains[0]),
        -1 => Some(gains[1]),
        0 => None,
        1 => Some(gains[2]),
        2.. => Some(gains[3]),
    }
}

#[derive(Clone, Copy)]
enum Band {
    LowShelf,
    HighShelf,
    Peak,
}

/// A second-order filter after the Audio EQ Cookbook (R. Bristow-Johnson): shelves with slope 1,
/// a peak with Q 1.
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn new(band: Band, frequency: f64, db: f64, rate: f64) -> Self {
        let a = 10_f64.powf(db / 40.0);
        let w = std::f64::consts::TAU * frequency / rate;
        let (sin, cos) = w.sin_cos();
        let (b, den) = match band {
            Band::Peak => {
                let alpha = sin / 2.0;
                (
                    [1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a],
                    [1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a],
                )
            }
            Band::LowShelf | Band::HighShelf => {
                let root = 2.0 * a.sqrt() * sin / 2.0 * std::f64::consts::SQRT_2;
                let sign = if matches!(band, Band::LowShelf) {
                    -1.0
                } else {
                    1.0
                };
                // The two shelves differ only in the sign of the cosine terms.
                let (p, m) = (a + 1.0, a - 1.0);
                (
                    [
                        a * (p + sign * m * cos + root),
                        -2.0 * sign * a * (m + sign * p * cos),
                        a * (p + sign * m * cos - root),
                    ],
                    [
                        p - sign * m * cos + root,
                        2.0 * sign * (m - sign * p * cos),
                        p - sign * m * cos - root,
                    ],
                )
            }
        };
        Self {
            b: [b[0] / den[0], b[1] / den[0], b[2] / den[0]],
            a: [den[1] / den[0], den[2] / den[0]],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn run(&mut self, input: f64) -> f64 {
        let output = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [input, self.x[0]];
        self.y = [output, self.y[0]];
        output
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traits_become_one_description() {
        let settings = DesignSettings {
            gender: Some(Gender::Female),
            age: Some(Age::Middle),
            pitch: -1,
            warmth: 1,
            pace: -1,
            describe: "  Reads like a\n bedtime story. ".into(),
            ..DesignSettings::usual()
        };
        assert_eq!(
            settings.description(),
            "A middle-aged woman, deep voice, warm and friendly tone, speaks slowly. Reads like a bedtime story."
        );
        settings.validate().unwrap();

        // Without a subject the first trait starts the sentence; without traits the free text stands alone.
        let traits = DesignSettings {
            texture: 2,
            energy: -2,
            ..DesignSettings::usual()
        };
        assert_eq!(
            traits.description(),
            "Rough, gravelly voice, very calm and quiet."
        );
        assert_eq!(
            DesignSettings::described("älterer Mann, warm").description(),
            "älterer Mann, warm"
        );
    }

    #[test]
    fn filter_traits_stay_out_of_the_description_and_presence_is_a_sentence() {
        let settings = DesignSettings {
            gender: Some(Gender::Male),
            texture: 1,
            brightness: -2,
            fullness: 2,
            edge: -1,
            presence: 1,
            pace: 1,
            ..DesignSettings::usual()
        };
        assert_eq!(
            settings.description(),
            "A man, slightly husky voice, speaks briskly. Voice timbre: magnetic."
        );
        settings.validate().unwrap();
        // A filter alone gives the model nothing to read and is refused; presence alone is a word.
        let filter_only = DesignSettings {
            brightness: 1,
            ..DesignSettings::usual()
        };
        assert!(
            filter_only
                .validate()
                .unwrap_err()
                .to_string()
                .contains("only filter")
        );
        DesignSettings {
            presence: -1,
            ..DesignSettings::usual()
        }
        .validate()
        .unwrap();
        let shrill = DesignSettings {
            edge: 3,
            ..DesignSettings::usual()
        };
        assert!(shrill.validate().unwrap_err().to_string().contains("edge"));
        // Stored and read back; a voice.toml from before has none and reads as 0.
        let text = toml::to_string(&settings).unwrap();
        assert!(text.contains("brightness = -2"));
        assert_eq!(toml::from_str::<DesignSettings>(&text).unwrap(), settings);
        let before: DesignSettings = toml::from_str("pitch = -1\n").unwrap();
        assert_eq!((before.brightness, before.presence), (0, 0));
    }

    /// 200 Hz, 2.5 kHz and 6 kHz, equally loud, for a second at 48 kHz.
    fn three_tones() -> Vec<i16> {
        (0..48_000)
            .map(|n| {
                let t = f64::from(n) / 48_000.0;
                let s: f64 = [200.0, 2500.0, 6000.0]
                    .iter()
                    .map(|f| (std::f64::consts::TAU * f * t).sin())
                    .sum();
                (s * 6000.0) as i16
            })
            .collect()
    }

    /// Level of one frequency in a signal, by correlation over its second half.
    fn level(samples: &[i16], frequency: f64) -> f64 {
        let half = &samples[samples.len() / 2..];
        let (mut re, mut im) = (0.0, 0.0);
        for (n, &s) in half.iter().enumerate() {
            let w = std::f64::consts::TAU * frequency * n as f64 / 48_000.0;
            re += f64::from(s) * w.cos();
            im += f64::from(s) * w.sin();
        }
        (re * re + im * im).sqrt()
    }

    #[test]
    fn the_filters_move_the_bands_they_name_and_keep_the_level() {
        let signal = three_tones();
        // How much louder `high` got against 200 Hz than without a filter, in dB.
        let lift = |set: fn(&mut DesignSettings), high: f64| {
            let mut settings = DesignSettings::described("x");
            set(&mut settings);
            let out = settings.shape(&signal, 48_000);
            let ratio = |s: &[i16]| level(s, high) / level(s, 200.0);
            20.0 * (ratio(&out) / ratio(&signal)).log10()
        };
        // Measured on 11 December 2026: -11.2, 7.6, 8.2 and -4.2 dB at 6 kHz.
        assert!(lift(|s| s.brightness = -2, 6000.0) < -9.0);
        assert!(lift(|s| s.brightness = 2, 6000.0) > 6.0);
        assert!(lift(|s| s.fullness = -2, 6000.0) > 6.0);
        assert!(lift(|s| s.fullness = 2, 6000.0) < -3.0);
        assert!(lift(|s| s.edge = 2, 2500.0) > 6.0);
        assert!(lift(|s| s.edge = -2, 2500.0) < -6.0);
        // Nothing set leaves the samples alone; a filter keeps the loudness, and the same
        // settings give the same samples.
        assert_eq!(DesignSettings::usual().shape(&signal, 48_000), signal);
        let dark = DesignSettings {
            brightness: -2,
            ..DesignSettings::described("x")
        };
        let out = dark.shape(&signal, 48_000);
        let rms = crate::audio::rms(&out) / crate::audio::rms(&signal);
        assert!((rms - 1.0).abs() < 0.01, "level changed by {rms}");
        assert_eq!(out, dark.shape(&signal, 48_000));
    }

    #[test]
    fn variant_one_is_the_seed_voice_add_always_used() {
        let mut settings = DesignSettings::described("warm");
        assert_eq!(settings.seed(), 20_261_113);
        settings.variant = 3;
        assert_eq!(settings.seed(), 20_261_115);
    }

    #[test]
    fn out_of_range_and_empty_settings_are_refused() {
        assert!(
            DesignSettings::usual()
                .validate()
                .unwrap_err()
                .to_string()
                .contains("describe the voice")
        );
        let loud = DesignSettings {
            pitch: 3,
            ..DesignSettings::described("x")
        };
        assert!(loud.validate().unwrap_err().to_string().contains("pitch"));
        let strict = DesignSettings {
            strength: 5.0,
            ..DesignSettings::described("x")
        };
        assert!(strict.validate().is_err());
    }

    #[test]
    fn stored_settings_read_back_and_leave_out_what_is_unset() {
        let settings = DesignSettings {
            gender: Some(Gender::Male),
            pitch: -2,
            ..DesignSettings::described("Erzähler")
        };
        let text = toml::to_string(&settings).unwrap();
        assert!(!text.contains("warmth"));
        assert_eq!(toml::from_str::<DesignSettings>(&text).unwrap(), settings);
        // Only what a person wrote: defaults fill the model settings.
        let short: DesignSettings = toml::from_str("gender = \"female\"\n").unwrap();
        assert_eq!(short.variant, 1);
        assert_eq!(short.steps, 10);
    }
}
