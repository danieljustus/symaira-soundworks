//! A new voice from traits: gender, age, pitch and the rest, turned into the description the
//! voice model reads.
//!
//! VoxCPM2 makes a new voice from a free-text description only; it has no parameter for pitch
//! or age. The traits are therefore words, written in English because the model follows
//! English descriptions most reliably, and the model decides what it makes of them. What it
//! made is kept as the reference recording of the voice, so the traits matter only while a
//! voice is designed; they are stored with it to design it again, never hashed into clips.
//!
//! Brightness, fullness, edge and presence use the timbre descriptors of VCTK-RVA (Sheng et al.,
//! "Voice Attribute Editing with Text Prompt", arXiv:2404.08857): 18 words that speech experts
//! used most for how voices differ. Low is pitch; pure, transparent, coarse, husky and hoarse are
//! what texture says. The words of the first five traits stay as they were: a voice designed with
//! them must come out the same when it is designed again.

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
    /// Muffled (-2) to bright (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub brightness: i8,
    /// Thin (-2) to rich and round (2).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fullness: i8,
    /// Soft (-2) to shrill (2).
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
        // A sentence of its own: "A woman, very bright" could be read as clever.
        let timbre = [
            pick(
                self.brightness,
                ["muffled", "slightly muddy", "bright", "very bright"],
            ),
            pick(
                self.fullness,
                [
                    "thin and shriveled",
                    "thin and slim",
                    "rich",
                    "rich and round",
                ],
            ),
            pick(
                self.edge,
                ["very soft", "soft", "slightly shrill", "shrill"],
            ),
            pick(
                self.presence,
                ["very flat and plain", "flat", "magnetic", "very magnetic"],
            ),
        ];
        let timbre: Vec<&str> = timbre.into_iter().flatten().collect();
        if !timbre.is_empty() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&format!("Voice timbre: {}.", timbre.join(", ")));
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
    fn timbre_traits_use_the_descriptors_and_keep_their_place() {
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
            "A man, slightly husky voice, speaks briskly. Voice timbre: muffled, rich and round, soft, magnetic."
        );
        let bright = DesignSettings {
            brightness: 2,
            ..DesignSettings::described("Reads the news.")
        };
        assert_eq!(
            bright.description(),
            "Voice timbre: very bright. Reads the news."
        );
        settings.validate().unwrap();
        // A timbre trait alone describes the voice; out of range is refused by name.
        DesignSettings {
            brightness: 1,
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
