//! `symsound voice`: the voice library.
//!
//! A voice is made as a draft first, a voice folder outside the library: `voice design` from
//! traits and a description, `voice clone` from a recording. A draft can be heard
//! (`speak --voice-dir`) and changed as often as needed; `voice add --from` puts the chosen one
//! into the library. `voice add --design` and `--ref` do both steps at once. `voice export` and
//! `voice import` pass a library voice on as one `.symvoice` file.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand, ValueEnum};
use serde_json::json;

use symsound_core::config::{self, Config};
use symsound_core::voice::{self, VoiceDef};
use symsound_core::voicedesign::{Age, DesignSettings, Gender};
use symsound_core::{Error, audio, script, voicefile};

use crate::{CliResult, other, print_json};

#[derive(Args)]
pub struct VoiceArgs {
    #[command(subcommand)]
    what: VoiceWhat,
}

#[derive(Subcommand)]
enum VoiceWhat {
    /// List the voices in the library
    List,
    /// Show one voice
    Show { name: String },
    /// Add a voice: from a recording, from a description and traits, or from a draft folder
    Add(AddArgs),
    /// Make a draft of a new voice from traits and a description, to listen to before adding it
    Design(DesignArgs),
    /// Make a draft of a cloned voice from a recording, with its transcript to check
    Clone(CloneArgs),
    /// Write a library voice as one .symvoice file, to pass it on
    Export(ExportArgs),
    /// Add a voice from a .symvoice file
    Import(ImportArgs),
    /// Remove a voice from the library
    Remove { name: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum GenderArg {
    Female,
    Male,
}

#[derive(Clone, Copy, ValueEnum)]
enum AgeArg {
    Child,
    Young,
    Adult,
    Middle,
    Old,
}

/// Traits of a designed voice and the model settings. Each trait runs from -2 to 2; 0 or
/// leaving it out lets the model choose.
#[derive(Args, Default)]
struct TraitArgs {
    #[arg(long, value_enum)]
    gender: Option<GenderArg>,
    #[arg(long, value_enum)]
    age: Option<AgeArg>,
    /// Deep (-2) to high (2)
    #[arg(long, allow_negative_numbers = true)]
    pitch: Option<i8>,
    /// Cool (-2) to warm (2)
    #[arg(long, allow_negative_numbers = true)]
    warmth: Option<i8>,
    /// Clear (-2) to rough (2)
    #[arg(long, allow_negative_numbers = true)]
    texture: Option<i8>,
    /// Muffled (-2) to clear (2): filters the highs of the recording
    #[arg(long, allow_negative_numbers = true)]
    brightness: Option<i8>,
    /// Thin (-2) to full (2): filters the lows of the recording
    #[arg(long, allow_negative_numbers = true)]
    fullness: Option<i8>,
    /// Soft (-2) to sharp (2): filters the presence band (2.5 kHz) of the recording
    #[arg(long, allow_negative_numbers = true)]
    edge: Option<i8>,
    /// Flat (-2) to magnetic (2): a word the model reads
    #[arg(long, allow_negative_numbers = true)]
    presence: Option<i8>,
    /// Calm (-2) to lively (2)
    #[arg(long, allow_negative_numbers = true)]
    energy: Option<i8>,
    /// Slow (-2) to fast (2)
    #[arg(long, allow_negative_numbers = true)]
    pace: Option<i8>,
    /// Another voice for the same description: 1, 2, 3, …
    #[arg(long)]
    variant: Option<u32>,
    /// How strictly the model follows the description, 1.0 to 3.0 (default 2.0)
    #[arg(long)]
    strength: Option<f32>,
    /// Steps of the model, 4 to 30 (default 10); more is slower
    #[arg(long)]
    steps: Option<u32>,
}

impl TraitArgs {
    fn any(&self) -> bool {
        self.gender.is_some()
            || self.age.is_some()
            || [
                self.pitch,
                self.warmth,
                self.texture,
                self.brightness,
                self.fullness,
                self.edge,
                self.presence,
                self.energy,
                self.pace,
            ]
            .iter()
            .any(Option::is_some)
    }

    fn settings(&self, describe: Option<&str>) -> CliResult<DesignSettings> {
        let usual = DesignSettings::usual();
        let settings = DesignSettings {
            gender: self.gender.map(|g| match g {
                GenderArg::Female => Gender::Female,
                GenderArg::Male => Gender::Male,
            }),
            age: self.age.map(|a| match a {
                AgeArg::Child => Age::Child,
                AgeArg::Young => Age::Young,
                AgeArg::Adult => Age::Adult,
                AgeArg::Middle => Age::Middle,
                AgeArg::Old => Age::Old,
            }),
            pitch: self.pitch.unwrap_or(0),
            warmth: self.warmth.unwrap_or(0),
            texture: self.texture.unwrap_or(0),
            brightness: self.brightness.unwrap_or(0),
            fullness: self.fullness.unwrap_or(0),
            edge: self.edge.unwrap_or(0),
            presence: self.presence.unwrap_or(0),
            energy: self.energy.unwrap_or(0),
            pace: self.pace.unwrap_or(0),
            describe: describe.unwrap_or("").trim().to_owned(),
            variant: self.variant.unwrap_or(usual.variant),
            strength: self.strength.unwrap_or(usual.strength),
            steps: self.steps.unwrap_or(usual.steps),
        };
        settings.validate()?;
        Ok(settings)
    }
}

#[derive(Args)]
struct AddArgs {
    /// Name to use in scripts: letters, digits, - and _
    name: String,
    /// Recording of the voice, 5 to 30 seconds of clean speech
    #[arg(long = "ref", conflicts_with_all = ["design", "from"])]
    reference: Option<PathBuf>,
    /// What is said in the recording, word for word (default: transcribed locally)
    #[arg(long, conflicts_with = "ref_text_file")]
    ref_text: Option<String>,
    /// File with the text of the recording
    #[arg(long)]
    ref_text_file: Option<PathBuf>,
    /// Describe a new voice instead, e.g. "ältere Frau, warm, ruhig, etwas rau"
    #[arg(long, conflicts_with = "from")]
    design: Option<String>,
    #[command(flatten)]
    traits: TraitArgs,
    /// Text the designed voice speaks as its reference
    #[arg(long)]
    sample_text: Option<String>,
    /// A voice folder to add as it is, e.g. a draft of `voice design` or `voice clone`
    #[arg(long)]
    from: Option<PathBuf>,
    /// Language of the voice: de or en (default: de, or the language of the draft)
    #[arg(long)]
    language: Option<String>,
    /// Direction this voice uses when a script gives none
    #[arg(long)]
    style: Option<String>,
    /// What the voice is for, e.g. "Erzählerin für Kinderbücher"
    #[arg(long)]
    about: Option<String>,
    /// Replace an existing voice of the same name
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct DesignArgs {
    /// Free description of the voice, added after the traits
    description: Option<String>,
    #[command(flatten)]
    traits: TraitArgs,
    /// Folder for the draft: voice.toml and reference.wav (replaced if there)
    #[arg(long)]
    draft: PathBuf,
    /// Text the voice speaks as its reference (default: a calm paragraph)
    #[arg(long)]
    sample_text: Option<String>,
    /// Language of the voice: de or en
    #[arg(long, default_value = "de")]
    language: String,
    /// Do not listen back to check that the recording says its text
    #[arg(long)]
    no_check: bool,
}

#[derive(Args)]
struct CloneArgs {
    /// Recording of the voice, 5 to 30 seconds of clean speech
    #[arg(long = "ref")]
    reference: PathBuf,
    /// What is said in the recording, word for word (default: transcribed locally)
    #[arg(long, conflicts_with = "ref_text_file")]
    ref_text: Option<String>,
    /// File with the text of the recording
    #[arg(long)]
    ref_text_file: Option<PathBuf>,
    /// Folder for the draft: voice.toml and reference.wav (replaced if there)
    #[arg(long)]
    draft: PathBuf,
    /// Language of the voice: de or en
    #[arg(long, default_value = "de")]
    language: String,
}

#[derive(Args)]
struct ExportArgs {
    name: String,
    /// File to write (default: <name>.symvoice)
    #[arg(short, long)]
    output: Option<PathBuf>,
}

#[derive(Args)]
struct ImportArgs {
    /// The .symvoice file
    file: PathBuf,
    /// Name in the library (default: the name in the file)
    #[arg(long)]
    name: Option<String>,
    /// Replace an existing voice of the same name
    #[arg(long)]
    force: bool,
}

const SAMPLE_DE: &str = "Der Morgen begann still. Über den Dächern lag noch Nebel, und in der Ferne schlug eine Uhr. Wer genau hinhörte, konnte das Meer rauschen hören, gleichmäßig und ruhig.";
const SAMPLE_EN: &str = "The morning began quietly. Mist still lay over the rooftops, and somewhere far off a clock struck the hour. Anyone who listened closely could hear the sea, steady and calm.";

fn seconds(path: &Path) -> CliResult<f64> {
    let (samples, rate) = audio::read_wav(path)?;
    Ok(samples.len() as f64 / f64::from(rate.max(1)))
}

fn language(text: &str) -> CliResult<&'static str> {
    script::normalize_language(text).ok_or_else(|| other("--language must be de or en"))
}

/// What a draft became, for the caller to show or check.
struct Draft {
    def: VoiceDef,
    dir: PathBuf,
    seconds: f64,
    notes: Vec<String>,
}

fn length_notes(length: f64, notes: &mut Vec<String>) {
    if length < 3.0 {
        notes.push(format!(
            "the recording is only {length:.1} s long; 5 to 30 s give a more stable voice"
        ));
    } else if length > 30.0 {
        notes.push(format!("the recording is {length:.0} s long; every sentence gets slower with it. 5 to 30 s are enough"));
    }
}

fn write_draft(dir: &Path, def: &VoiceDef) -> CliResult<()> {
    let text = toml::to_string_pretty(def).map_err(|e| other(e.to_string()))?;
    let path = dir.join("voice.toml");
    std::fs::write(&path, text).map_err(|e| Error::io(&path, e))?;
    // Prove the draft resolves before reporting it.
    voice::resolve("draft", def, dir, &Config::load()?)?;
    Ok(())
}

/// A designed voice: the model speaks the sample text from the description once, and that
/// recording is the voice from then on.
fn design_draft(
    settings: &DesignSettings,
    sample_text: Option<&str>,
    language: &str,
    dir: &Path,
    check: bool,
) -> CliResult<Draft> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let sample = sample_text
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            if language == "en" {
                SAMPLE_EN
            } else {
                SAMPLE_DE
            }
            .to_owned()
        });
    let description = settings.description();
    let target = dir.join("reference.wav");
    let config = Config::load()?;
    let mut engine = crate::engine(&config)?;
    engine.design(&description, settings, &sample, language, &target)?;
    let made = audio::normalize_clip(&target)?;
    drop(engine);
    if settings.shapes_sound() {
        audio::write_wav(
            &target,
            &settings.shape(&made, symsound_core::SAMPLE_RATE),
            symsound_core::SAMPLE_RATE,
        )?;
    }
    let mut notes = Vec::new();
    // Listening runs in its own worker; see `Studio` for the reason.
    if check
        && let Ok(heard) =
            crate::engine(&config).and_then(|mut ear| ear.transcribe(&target, language, "qwen3"))
    {
        let compared = symsound_core::verify::compare(&sample, &heard);
        if compared.errors() > 0 {
            notes.push(format!(
                "the recording does not say its text exactly (heard: \"{heard}\"). Another variant may do better."
            ));
        }
    }
    let length = seconds(&target)?;
    length_notes(length, &mut notes);
    let def = VoiceDef {
        reference: Some("reference.wav".to_owned()),
        ref_text: Some(sample),
        design: Some(description),
        designed: Some(settings.clone()),
        language: Some(language.to_owned()),
        ..VoiceDef::default()
    };
    write_draft(dir, &def)?;
    Ok(Draft {
        def,
        dir: dir.to_owned(),
        seconds: length,
        notes,
    })
}

/// A cloned voice: the recording converted to a clip, with what is said in it.
fn clone_draft(
    source: &Path,
    ref_text: Option<String>,
    language: &str,
    dir: &Path,
) -> CliResult<Draft> {
    if !source.is_file() {
        return Err(other(format!("{} not found", source.display())));
    }
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let target = dir.join("reference.wav");
    audio::convert_to_clip(source, &target)?;
    let mut notes = Vec::new();
    let text = match ref_text {
        Some(text) => text,
        None => {
            let heard = crate::engine(&Config::load()?)?.transcribe(&target, language, "qwen3")?;
            notes.push("the text of the recording was transcribed automatically; check it word for word, a wrong word changes how the voice speaks".to_owned());
            heard
        }
    };
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() {
        return Err(other("the text of the recording is empty"));
    }
    let length = seconds(&target)?;
    length_notes(length, &mut notes);
    let def = VoiceDef {
        reference: Some("reference.wav".to_owned()),
        ref_text: Some(text),
        language: Some(language.to_owned()),
        ..VoiceDef::default()
    };
    write_draft(dir, &def)?;
    Ok(Draft {
        def,
        dir: dir.to_owned(),
        seconds: length,
        notes,
    })
}

fn read_ref_text(text: Option<&String>, file: Option<&PathBuf>) -> CliResult<Option<String>> {
    Ok(match (text, file) {
        (Some(text), _) => Some(text.clone()),
        (None, Some(file)) => Some(std::fs::read_to_string(file).map_err(|e| Error::io(file, e))?),
        (None, None) => None,
    })
}

/// A voice folder outside the library, with absolute paths, for `speak --voice-dir`.
pub(crate) fn folder_voice(dir: &Path) -> CliResult<VoiceDef> {
    let mut def = voicefile::read_folder(dir)?;
    let base = std::path::absolute(dir).map_err(|e| Error::io(dir, e))?;
    for path in [&mut def.reference, &mut def.ref_text_file]
        .into_iter()
        .flatten()
    {
        *path = base.join(&*path).display().to_string();
    }
    Ok(def)
}

fn draft_json(draft: &Draft) -> serde_json::Value {
    json!({
        "result": "voice_draft",
        "dir": draft.dir,
        "reference": draft.dir.join(draft.def.reference.as_deref().unwrap_or("reference.wav")),
        "seconds": draft.seconds,
        "ref_text": draft.def.ref_text,
        "description": draft.def.design,
        "seed": draft.def.designed.as_ref().map(DesignSettings::seed),
        "notes": draft.notes,
    })
}

fn print_draft(draft: &Draft, json: bool) {
    if json {
        print_json(&draft_json(draft));
        return;
    }
    out!(
        "draft ({:.1} s reference): {}",
        draft.seconds,
        draft.dir.display()
    );
    if let Some(description) = &draft.def.design {
        out!("description: {description}");
    }
    out!(
        "reference text: {}",
        draft.def.ref_text.as_deref().unwrap_or("")
    );
    for note in &draft.notes {
        out!("note: {note}");
    }
    out!(
        "Listen: afplay {}",
        draft.dir.join("reference.wav").display()
    );
    out!(
        "Keep it: symsound voice add <name> --from {}",
        draft.dir.display()
    );
}

fn design(args: &DesignArgs, json: bool) -> CliResult<()> {
    let settings = args.traits.settings(args.description.as_deref())?;
    let draft = design_draft(
        &settings,
        args.sample_text.as_deref(),
        language(&args.language)?,
        &args.draft,
        !args.no_check,
    )?;
    print_draft(&draft, json);
    Ok(())
}

fn clone(args: &CloneArgs, json: bool) -> CliResult<()> {
    let text = read_ref_text(args.ref_text.as_ref(), args.ref_text_file.as_ref())?;
    let draft = clone_draft(
        &args.reference,
        text,
        language(&args.language)?,
        &args.draft,
    )?;
    print_draft(&draft, json);
    Ok(())
}

fn add(args: &AddArgs, json: bool) -> CliResult<()> {
    let name = voice::check_name(&args.name)?;
    let voices_dir = config::voices_dir();
    if voices_dir.join(&name).join("voice.toml").exists() && !args.force {
        return Err(other(format!(
            "voice '{name}' exists. Use --force to replace it."
        )));
    }
    if (args.reference.is_some() || args.from.is_some()) && args.traits.any() {
        return Err(other(
            "traits such as --pitch make a new voice; they do not go with --ref or --from",
        ));
    }
    let designing = args.design.is_some() || args.traits.any();
    if args.reference.is_none() && !designing && args.from.is_none() {
        return Err(other(
            "give a recording with --ref, a description with --design (or traits), or a draft with --from",
        ));
    }
    let scratch = std::env::temp_dir().join(format!("symsound-voice-add-{}", std::process::id()));
    let result = (|| -> CliResult<(VoiceDef, PathBuf, Vec<String>)> {
        let (mut def, base, notes) = if let Some(from) = &args.from {
            (voicefile::read_folder(from)?, from.clone(), Vec::new())
        } else {
            let language = language(args.language.as_deref().unwrap_or("de"))?;
            let draft = if let Some(source) = &args.reference {
                let text = read_ref_text(args.ref_text.as_ref(), args.ref_text_file.as_ref())?;
                clone_draft(source, text, language, &scratch)?
            } else {
                let settings = args.traits.settings(args.design.as_deref())?;
                design_draft(
                    &settings,
                    args.sample_text.as_deref(),
                    language,
                    &scratch,
                    true,
                )?
            };
            (draft.def, scratch.clone(), draft.notes)
        };
        if let Some(language) = &args.language {
            def.language = Some(self::language(language)?.to_owned());
        }
        if args.style.is_some() {
            def.style.clone_from(&args.style);
        }
        if let Some(about) = &args.about {
            def.about = Some(about.trim().to_owned()).filter(|a| !a.is_empty());
        }
        let config = Config::load()?;
        // Prove the voice resolves before it goes into the library.
        voice::resolve(&name, &def, &base, &config)?;
        let dir = voicefile::install(&def, &base, &name, &voices_dir, args.force)?;
        let (def, _) = crate::library_def(&name)?;
        Ok((def, dir, notes))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    let (def, dir, notes) = result?;
    let length = match &def.reference {
        Some(reference) => seconds(&dir.join(reference))?,
        None => 0.0,
    };
    let ref_text = def.ref_text.clone().unwrap_or_default();
    if json {
        print_json(
            &json!({"result": "voice_added", "name": name, "dir": dir, "seconds": length, "ref_text": ref_text, "notes": notes}),
        );
    } else {
        out!(
            "voice '{name}' added ({length:.1} s reference): {}",
            dir.display()
        );
        out!("reference text: {ref_text}");
        for note in &notes {
            out!("note: {note}");
        }
        out!("Try it: symsound speak \"Guten Tag, das ist ein Test.\" --voice {name} --play");
    }
    Ok(())
}

fn export(args: &ExportArgs, json: bool) -> CliResult<()> {
    let name = voice::check_name(&args.name)?;
    let (def, dir) = crate::library_def(&name)?;
    let out = args
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from(format!("{name}.{}", voicefile::EXTENSION)));
    if out.extension().and_then(|e| e.to_str()) != Some(voicefile::EXTENSION) {
        return Err(other(format!(
            "a voice file ends in .{}",
            voicefile::EXTENSION
        )));
    }
    let created_by = format!("symsound {}", env!("CARGO_PKG_VERSION"));
    voicefile::pack(&def, &dir, &name, &out, &created_by)?;
    let file = std::path::absolute(&out).unwrap_or(out);
    if json {
        print_json(&json!({"result": "voice_exported", "name": name, "file": file}));
    } else {
        out!("wrote {}", file.display());
    }
    Ok(())
}

fn import(args: &ImportArgs, json: bool) -> CliResult<()> {
    let scratch =
        std::env::temp_dir().join(format!("symsound-voice-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let result = (|| -> CliResult<(String, PathBuf, voicefile::Manifest)> {
        let (manifest, def) = voicefile::unpack(&args.file, &scratch)?;
        let name = voice::check_name(args.name.as_deref().unwrap_or(&manifest.name))?;
        voice::resolve(&name, &def, &scratch, &Config::load()?)?;
        let dir = voicefile::install(&def, &scratch, &name, &config::voices_dir(), args.force)?;
        Ok((name, dir, manifest))
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    let (name, dir, manifest) = result?;
    if json {
        print_json(
            &json!({"result": "voice_imported", "name": name, "dir": dir, "name_in_file": manifest.name}),
        );
    } else {
        out!("voice '{name}' imported: {}", dir.display());
    }
    Ok(())
}

fn list(json: bool) -> CliResult<()> {
    let dir = config::voices_dir();
    let config = Config::load()?;
    let names = voice::library_names(&dir)?;
    let mut rows = Vec::new();
    for name in &names {
        let (def, base) = crate::library_def(name)?;
        let state = match voice::resolve(name, &def, &base, &config) {
            Ok(voice) => voice.describe(),
            Err(e) => format!("unusable: {e}"),
        };
        rows.push((name.clone(), def, state));
    }
    if json {
        let voices: Vec<_> = rows
            .iter()
            .map(|(name, def, state)| {
                json!({
                    "name": name,
                    "kind": voice::kind(def),
                    "language": def.language,
                    "design": def.design,
                    "designed": def.designed,
                    "about": def.about,
                    "ref_text": def.ref_text,
                    "description": state,
                    "default": config.defaults.voice.as_deref() == Some(name),
                })
            })
            .collect();
        print_json(&json!({"result": "voices", "dir": dir, "voices": voices}));
        return Ok(());
    }
    if rows.is_empty() {
        out!("No voices yet in {}.", dir.display());
        out!(
            "Add one: symsound voice add <name> --ref recording.wav   or   --design \"warm, ruhig\""
        );
        return Ok(());
    }
    for (name, def, state) in &rows {
        let mark = if config.defaults.voice.as_deref() == Some(name) {
            " (default)"
        } else {
            ""
        };
        out!(
            "{name}{mark}: {state}, {}",
            def.language.as_deref().unwrap_or("de")
        );
    }
    Ok(())
}

fn show(name: &str, json: bool) -> CliResult<()> {
    let (def, dir) = crate::library_def(&name.to_lowercase())?;
    if json {
        print_json(
            &json!({"result": "voice", "name": name.to_lowercase(), "dir": dir, "voice": def}),
        );
    } else {
        out!("{}", dir.display());
        print!(
            "{}",
            toml::to_string_pretty(&def).map_err(|e| other(e.to_string()))?
        );
    }
    Ok(())
}

fn remove(name: &str, json: bool) -> CliResult<()> {
    let name = name.to_lowercase();
    // Resolves only names that exist in the library, so no other path can be hit.
    let (_, dir) = crate::library_def(&name)?;
    std::fs::remove_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    if json {
        print_json(&json!({"result": "voice_removed", "name": name}));
    } else {
        out!("voice '{name}' removed");
    }
    Ok(())
}

pub fn run(args: &VoiceArgs, json: bool) -> CliResult<()> {
    match &args.what {
        VoiceWhat::List => list(json),
        VoiceWhat::Show { name } => show(name, json),
        VoiceWhat::Add(add_args) => add(add_args, json),
        VoiceWhat::Design(design_args) => design(design_args, json),
        VoiceWhat::Clone(clone_args) => clone(clone_args, json),
        VoiceWhat::Export(export_args) => export(export_args, json),
        VoiceWhat::Import(import_args) => import(import_args, json),
        VoiceWhat::Remove { name } => remove(name, json),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct Probe {
        #[command(flatten)]
        traits: TraitArgs,
    }

    #[test]
    fn negative_traits_are_read_as_numbers() {
        let probe =
            Probe::try_parse_from(["x", "--pitch", "-2", "--pace=-1", "--gender", "male"]).unwrap();
        let settings = probe.traits.settings(None).unwrap();
        assert_eq!(settings.pitch, -2);
        assert_eq!(settings.pace, -1);
        assert_eq!(
            settings.description(),
            "A man, very deep voice, speaks slowly."
        );
        assert!(
            Probe::try_parse_from(["x", "--pitch", "3"])
                .unwrap()
                .traits
                .settings(None)
                .is_err()
        );
    }
}
