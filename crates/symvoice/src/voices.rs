//! `symvoice voice`: the voice library.

use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use serde_json::json;

use symvoice_core::config::{self, Config};
use symvoice_core::voice::{self, VoiceDef};
use symvoice_core::{Error, audio, script};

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
    /// Add a voice from a recording, or create one from a description
    Add(AddArgs),
    /// Remove a voice from the library
    Remove { name: String },
}

#[derive(Args)]
struct AddArgs {
    /// Name to use in scripts: letters, digits, - and _
    name: String,
    /// Recording of the voice, 5 to 30 seconds of clean speech
    #[arg(long = "ref", conflicts_with = "design")]
    reference: Option<PathBuf>,
    /// What is said in the recording, word for word (default: transcribed locally)
    #[arg(long, conflicts_with = "ref_text_file")]
    ref_text: Option<String>,
    /// File with the text of the recording
    #[arg(long)]
    ref_text_file: Option<PathBuf>,
    /// Describe a new voice instead, e.g. "ältere Frau, warm, ruhig, etwas rau"
    #[arg(long)]
    design: Option<String>,
    /// Text the designed voice speaks as its reference
    #[arg(long, requires = "design")]
    sample_text: Option<String>,
    /// Language of the voice: de or en
    #[arg(long, default_value = "de")]
    language: String,
    /// Direction this voice uses when a script gives none
    #[arg(long)]
    style: Option<String>,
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

fn add(args: &AddArgs, json: bool) -> CliResult<()> {
    let name = args.name.to_lowercase();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return Err(other("voice names use letters, digits, - and _"));
    }
    let language = script::normalize_language(&args.language)
        .ok_or_else(|| other("--language must be de or en"))?;
    let dir = config::voices_dir().join(&name);
    if dir.join("voice.toml").exists() && !args.force {
        return Err(other(format!(
            "voice '{name}' exists. Use --force to replace it."
        )));
    }
    if args.reference.is_none() && args.design.is_none() {
        return Err(other(
            "give a recording with --ref or a description with --design",
        ));
    }
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    let target = dir.join("reference.wav");
    let config = Config::load()?;
    let mut notes = Vec::new();
    let (ref_text, design) = if let Some(description) = &args.design {
        let sample = args.sample_text.clone().unwrap_or_else(|| {
            if language == "en" {
                SAMPLE_EN
            } else {
                SAMPLE_DE
            }
            .to_owned()
        });
        let mut engine = crate::engine(&config)?;
        // The description goes in once; from now on the voice is this recording.
        engine.design(description, &sample, language, 20_261_113, &target)?;
        audio::normalize_clip(&target)?;
        drop(engine);
        // Listening runs in its own worker; see `Studio` for the reason.
        if let Ok(heard) =
            crate::engine(&config).and_then(|mut ear| ear.transcribe(&target, language))
        {
            let check = symvoice_core::verify::compare(&sample, &heard);
            if check.errors() > 0 {
                notes.push(format!(
                    "the reference does not match its text exactly (heard: \"{heard}\"). Run the command again with --force for another attempt."
                ));
            }
        }
        (sample, Some(description.clone()))
    } else {
        let source = args
            .reference
            .as_ref()
            .ok_or_else(|| other("--ref is required"))?;
        if !source.is_file() {
            return Err(other(format!("{} not found", source.display())));
        }
        audio::convert_to_clip(source, &target)?;
        let text = match (&args.ref_text, &args.ref_text_file) {
            (Some(text), _) => text.clone(),
            (None, Some(file)) => std::fs::read_to_string(file).map_err(|e| Error::io(file, e))?,
            (None, None) => {
                let heard = crate::engine(&config)?.transcribe(&target, language)?;
                notes.push("the text of the recording was transcribed automatically; correct it in voice.toml if a word is wrong".to_owned());
                heard
            }
        };
        (text.split_whitespace().collect::<Vec<_>>().join(" "), None)
    };
    if ref_text.is_empty() {
        return Err(other("the text of the recording is empty"));
    }
    let length = seconds(&target)?;
    if length < 3.0 {
        notes.push(format!(
            "the recording is only {length:.1} s long; 5 to 30 s give a more stable voice"
        ));
    } else if length > 30.0 {
        notes.push(format!("the recording is {length:.0} s long; every sentence gets slower with it. 5 to 30 s are enough"));
    }
    let def = VoiceDef {
        reference: Some("reference.wav".to_owned()),
        ref_text: Some(ref_text.clone()),
        design,
        style: args.style.clone(),
        language: Some(language.to_owned()),
        ..VoiceDef::default()
    };
    let text = toml::to_string_pretty(&def).map_err(|e| other(e.to_string()))?;
    let path = dir.join("voice.toml");
    std::fs::write(&path, text).map_err(|e| Error::io(&path, e))?;
    // Prove the stored voice resolves before reporting success.
    voice::resolve(&name, &def, &dir, &config)?;
    if json {
        print_json(
            &json!({"result": "voice_added", "name": name, "dir": dir, "seconds": length, "ref_text": ref_text, "notes": notes}),
        );
    } else {
        println!(
            "voice '{name}' added ({length:.1} s reference): {}",
            dir.display()
        );
        println!("reference text: {ref_text}");
        for note in &notes {
            println!("note: {note}");
        }
        println!("Try it: symvoice speak \"Guten Tag, das ist ein Test.\" --voice {name} --play");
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
            .map(|(name, def, state)| json!({"name": name, "language": def.language, "design": def.design, "description": state, "default": config.defaults.voice.as_deref() == Some(name)}))
            .collect();
        print_json(&json!({"result": "voices", "dir": dir, "voices": voices}));
        return Ok(());
    }
    if rows.is_empty() {
        println!("No voices yet in {}.", dir.display());
        println!(
            "Add one: symvoice voice add <name> --ref recording.wav   or   --design \"warm, ruhig\""
        );
        return Ok(());
    }
    for (name, def, state) in &rows {
        let mark = if config.defaults.voice.as_deref() == Some(name) {
            " (default)"
        } else {
            ""
        };
        println!(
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
        println!("{}", dir.display());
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
        println!("voice '{name}' removed");
    }
    Ok(())
}

pub fn run(args: &VoiceArgs, json: bool) -> CliResult<()> {
    match &args.what {
        VoiceWhat::List => list(json),
        VoiceWhat::Show { name } => show(name, json),
        VoiceWhat::Add(add_args) => add(add_args, json),
        VoiceWhat::Remove { name } => remove(name, json),
    }
}
