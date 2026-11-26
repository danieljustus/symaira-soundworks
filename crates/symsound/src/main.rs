//! `symsound`: audiobooks, podcasts, speech, music and sound effects from text.
//!
//! Every command prints text for people by default and JSON with `--json`.
//! The app drives exactly these commands; nothing it does is hidden from the
//! command line.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};

use symsound_core::config::{self, Config};
use symsound_core::engine::EngineClient;
use symsound_core::export::{self, ExportOptions, Format};
use symsound_core::plan::{self, Plan};
use symsound_core::prepare::{self, LlmChat, Mode};
use symsound_core::render::{self, Event, Project, RenderOptions, Status, Workspace};
use symsound_core::script::{self, Emphasis, Script};
use symsound_core::synth::Studio;
use symsound_core::voice::{self, VoiceBook, VoiceDef};
use symsound_core::{Error, edit, import};

/// `println!` that ends the program quietly when nobody reads any more
/// (`symsound check book.voice.md | head`) instead of panicking.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        if writeln!(std::io::stdout(), $($arg)*).is_err() {
            std::process::exit(0);
        }
    }};
}

mod compose;
mod doctor;
mod voices;

#[derive(Parser)]
#[command(
    name = "symsound",
    version,
    about = "Speech, music and sound effects from text, on this Mac",
    max_term_width = 100
)]
struct Cli {
    /// Print JSON instead of text (one object per line while rendering)
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Speak a text right away
    Speak(SpeakArgs),
    /// Make a sound effect from a description (Stable Audio 3, on this Mac)
    Sfx(compose::SoundArgs),
    /// Make music from a description, optionally as a seamless loop
    Music(compose::SoundArgs),
    /// Turn a script into audio: synthesise, check, export
    Render(RenderArgs),
    /// Lay out what is already rendered, without synthesising anything
    Layout(LayoutArgs),
    /// Read a script and show what it will become
    Check(ScriptArgs),
    /// Export rendered chapters again, e.g. in another format
    Export(ExportCmd),
    /// Start a new script, empty or with text from standard input
    New(NewArgs),
    /// Who speaks in a script and which voice each speaker gets
    Cast(CastArgs),
    /// Replace the whole text of a script, as an editor saves it
    Write(WriteArgs),
    /// Turn a document (txt, md, html, docx, rtf, odt, epub, pdf) into a script
    Import(ImportArgs),
    /// Let a language model make a script easier to speak, with checks
    Prepare(PrepareArgs),
    /// Change one pause, emphasis, direction, sentence or speaker in a script
    Edit(EditArgs),
    /// Record a segment again with a different take
    Retake(RetakeArgs),
    /// Manage the voice library
    Voice(voices::VoiceArgs),
    /// Find where each word of a rendered segment is spoken
    Align(SegmentArgs),
    /// List, or with --yes remove, clips the script no longer uses
    Clean(CleanArgs),
    /// Check that everything needed is in place
    Doctor,
    /// Print the version
    Version,
}

#[derive(Args, Clone)]
struct ScriptArgs {
    /// Script file (.voice.md, .md or .txt)
    script: PathBuf,
    /// Voice for everything without a speaker mark (overrides the script)
    #[arg(long)]
    voice: Option<String>,
    /// Workspace directory (default: <script name>.symsound next to the script)
    #[arg(long)]
    work: Option<PathBuf>,
}

#[derive(Args)]
struct CleanArgs {
    /// Give the same --voice as for rendering, or every clip counts as unused.
    #[command(flatten)]
    script: ScriptArgs,
    /// Remove them. Undoing an edit afterwards means synthesising that sentence again.
    #[arg(long)]
    yes: bool,
}

#[derive(Args, Clone)]
struct LayoutArgs {
    #[command(flatten)]
    script: ScriptArgs,
    /// Chapters to lay out, e.g. 1,3-5 (default: all)
    #[arg(long)]
    chapters: Option<String>,
}

#[derive(Args, Clone)]
struct OutputArgs {
    /// Output file, or directory with --split (default: next to the script)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// File format (default: from the output name, else m4a)
    #[arg(long, value_enum)]
    format: Option<FormatArg>,
    /// One file per chapter instead of one file with chapter marks
    #[arg(long)]
    split: bool,
    /// Bit rate in kbit/s for m4a, m4b and mp3 (default 96, 192 with --acx)
    #[arg(long)]
    bitrate: Option<u32>,
    /// Loudness target in LUFS, e.g. -16 for podcasts (needs FFmpeg)
    #[arg(long, allow_hyphen_values = true)]
    lufs: Option<f32>,
    /// Highest true peak in dBTP with --lufs
    #[arg(long, allow_hyphen_values = true, default_value_t = export::DEFAULT_PEAK)]
    peak: f32,
    /// What Audible (ACX) asks for: one MP3 per chapter, 192 kbit/s, 44.1 kHz, -20 LUFS,
    /// peaks below -3 dB. --format, --bitrate, --lufs and --peak still change it.
    #[arg(long)]
    acx: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    M4a,
    M4b,
    Mp3,
    Wav,
}

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::M4a => Self::M4a,
            FormatArg::M4b => Self::M4b,
            FormatArg::Mp3 => Self::Mp3,
            FormatArg::Wav => Self::Wav,
        }
    }
}

#[derive(Args)]
struct RenderArgs {
    #[command(flatten)]
    script: ScriptArgs,
    #[command(flatten)]
    output: OutputArgs,
    /// Chapters to render, e.g. 1,3-5 (default: all)
    #[arg(long)]
    chapters: Option<String>,
    /// Do not listen to new clips to compare them with the text
    #[arg(long)]
    no_verify: bool,
    /// Extra attempts for a clip that does not match its text
    #[arg(long, default_value_t = 2)]
    retries: u32,
    /// Stop after this many new clips (for a quick preview)
    #[arg(long)]
    limit: Option<usize>,
    /// Render only; do not write an output file
    #[arg(long)]
    no_export: bool,
}

#[derive(Args)]
struct ExportCmd {
    #[command(flatten)]
    script: ScriptArgs,
    #[command(flatten)]
    output: OutputArgs,
    /// Chapters to export, e.g. 1,3-5 (default: all)
    #[arg(long)]
    chapters: Option<String>,
}

#[derive(Args)]
struct SpeakArgs {
    /// Text to speak, or - to read it from standard input
    text: String,
    /// Output file (wav, m4a or mp3). Default: speech.wav
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Voice from the library (default: the configured default voice)
    #[arg(long)]
    voice: Option<String>,
    /// A voice folder that is not in the library, e.g. a draft of `voice design` or `voice clone`
    #[arg(long, conflicts_with = "voice")]
    voice_dir: Option<PathBuf>,
    /// Language of the text: de or en
    #[arg(long, default_value = "de")]
    lang: String,
    /// Direction for the delivery, e.g. "ruhig, langsam"
    #[arg(long)]
    style: Option<String>,
    /// Play the result
    #[arg(long)]
    play: bool,
    /// Do not listen to the clips to compare them with the text
    #[arg(long)]
    no_verify: bool,
}

#[derive(Args)]
struct ImportArgs {
    /// Document to read
    document: PathBuf,
    /// Script to write (default: <document name>.voice.md next to the document)
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Voice to enter in the script
    #[arg(long)]
    voice: Option<String>,
    /// Overwrite an existing script
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct WriteArgs {
    /// Script file
    script: PathBuf,
    /// The new text, from a file or `-` for standard input
    #[arg(long, value_name = "FILE")]
    from: PathBuf,
}

#[derive(Args)]
struct CastArgs {
    /// Script file
    script: PathBuf,
}

#[derive(Args)]
struct NewArgs {
    /// Script to write, e.g. folge-1.voice.md
    script: PathBuf,
    /// Title (default: from the file name)
    #[arg(long)]
    title: Option<String>,
    /// Voice for everything without a speaker mark (default: from the configuration)
    #[arg(long)]
    voice: Option<String>,
    /// de or en (default: guessed from the text, else de)
    #[arg(long)]
    lang: Option<String>,
    /// Text of the script, e.g. pasted text, from a file or `-` for standard input
    #[arg(long, value_name = "FILE")]
    from: Option<PathBuf>,
    /// Overwrite an existing script
    #[arg(long)]
    force: bool,
}

#[derive(Args)]
struct PrepareArgs {
    /// Script to prepare
    script: PathBuf,
    /// Write out numbers, dates, abbreviations and symbols as words
    #[arg(long)]
    expand: bool,
    /// Add directions, emphasis and pauses without changing a word
    #[arg(long)]
    direct: bool,
    /// Add @name: to pure dialogue, checked like --direct
    #[arg(long)]
    cast: bool,
    /// Where to write the result (default: <name>.prepared.voice.md)
    #[arg(short, long, conflicts_with = "in_place")]
    output: Option<PathBuf>,
    /// Change the script itself
    #[arg(long)]
    in_place: bool,
    /// LLM provider: ollama (local, default), openai, anthropic, openrouter, mistral, custom, …
    #[arg(long)]
    provider: Option<String>,
    /// Model name at the provider
    #[arg(long)]
    model: Option<String>,
}

#[derive(Args)]
struct EditArgs {
    #[command(subcommand)]
    what: EditWhat,
}

#[derive(Args, Clone)]
struct SegmentArgs {
    #[command(flatten)]
    script: ScriptArgs,
    /// Number of the segment, as shown by `check`
    #[arg(long)]
    segment: usize,
}

#[derive(Subcommand)]
enum EditWhat {
    /// Set the pause after a segment
    Pause {
        #[command(flatten)]
        at: SegmentArgs,
        /// Length such as 600ms or 1.5s, or `default` to remove the mark
        #[arg(long)]
        length: String,
    },
    /// Stress a word of a segment
    Emphasis {
        #[command(flatten)]
        at: SegmentArgs,
        /// Number of the word within the segment, starting at 1
        #[arg(long)]
        word: usize,
        #[arg(long, value_enum)]
        level: LevelArg,
    },
    /// Set the direction that starts at a segment
    Style {
        #[command(flatten)]
        at: SegmentArgs,
        /// Direction such as "leise, besorgt". Leave out to end the direction
        #[arg(long)]
        style: Option<String>,
    },
    /// Replace the text of a segment
    Text {
        #[command(flatten)]
        at: SegmentArgs,
        #[arg(long)]
        text: String,
    },
    /// Set who speaks the paragraph of a segment
    Speaker {
        #[command(flatten)]
        at: SegmentArgs,
        /// Voice name. Leave out to hand the paragraph back to the default voice
        #[arg(long)]
        speaker: Option<String>,
    },
    /// Change or remove a sound mark ([music: …], [ambience: …], [sfx: …])
    Sound {
        #[command(flatten)]
        script: ScriptArgs,
        /// Number of the sound mark, as shown by `check`
        #[arg(long)]
        sound: usize,
        /// What it should sound like, or `stop` to end a bed
        #[arg(long)]
        description: Option<String>,
        /// Length such as 4s, or `default`
        #[arg(long)]
        seconds: Option<String>,
        /// Level against the usual level, such as -6dB, or `default`
        #[arg(long, allow_hyphen_values = true)]
        level: Option<String>,
        /// Version of the sound, 1 for the first, or `default`
        #[arg(long)]
        take: Option<String>,
        /// A sound effect lies under the next sentence instead of being waited for
        #[arg(long, conflicts_with = "wait")]
        under: bool,
        /// The speech waits for the sound effect
        #[arg(long)]
        wait: bool,
        /// Remove the mark and its line
        #[arg(long)]
        remove: bool,
    },
    /// Put a new sound mark before the paragraph of a segment, or at the end
    AddSound {
        #[command(flatten)]
        script: ScriptArgs,
        /// music, ambience or sfx
        #[arg(long, value_enum)]
        layer: LayerArg,
        /// What it should sound like, in English, or `stop` to end a bed
        #[arg(long)]
        description: String,
        /// Before the paragraph of this segment (default: at the end of the script)
        #[arg(long)]
        before: Option<usize>,
        /// Length such as 4s
        #[arg(long)]
        seconds: Option<String>,
        /// Level against the usual level, such as -6dB
        #[arg(long, allow_hyphen_values = true)]
        level: Option<String>,
        /// Version of the sound, 1 for the first
        #[arg(long)]
        take: Option<u32>,
        /// A sound effect lies under the next sentence instead of being waited for
        #[arg(long)]
        under: bool,
    },
    /// Give a speaker name a voice of the library, in the head of the script
    Cast {
        /// Script file
        script: PathBuf,
        /// Speaker name as used after @ in the script
        #[arg(long)]
        name: String,
        /// Library voice. Leave out to remove the entry
        #[arg(long)]
        voice: Option<String>,
    },
    /// Set the cover image or the narrator in the head of the script; an empty value removes it
    Head {
        /// Script file
        script: PathBuf,
        /// Image for exports, relative to the script or absolute
        #[arg(long)]
        cover: Option<String>,
        /// Narrator, written as album artist and composer in exports
        #[arg(long)]
        narrator: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum LayerArg {
    Music,
    Ambience,
    Sfx,
}

impl From<LayerArg> for script::SoundLayer {
    fn from(value: LayerArg) -> Self {
        match value {
            LayerArg::Music => Self::Music,
            LayerArg::Ambience => Self::Ambience,
            LayerArg::Sfx => Self::Sfx,
        }
    }
}

/// `4s` or `default` into seconds; `None` for default.
fn seconds_arg(text: &str) -> CliResult<Option<f32>> {
    if text.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    let ms = script::parse_duration(text)
        .ok_or_else(|| other("--seconds is e.g. 4s, 1.5s or default"))?;
    Ok(Some(ms as f32 / 1000.0))
}

/// `-6dB`, `-6` or `default` into dB; `None` for default.
fn level_arg(text: &str) -> CliResult<Option<f32>> {
    if text.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    let number = text
        .trim()
        .trim_end_matches(['B', 'b'])
        .trim_end_matches(['d', 'D'])
        .trim();
    number
        .replace(',', ".")
        .parse::<f32>()
        .map(Some)
        .map_err(|_| other("--level is e.g. -6dB or default"))
}

#[derive(Clone, Copy, ValueEnum)]
enum LevelArg {
    None,
    Moderate,
    Strong,
}

#[derive(Args)]
struct RetakeArgs {
    #[command(flatten)]
    at: SegmentArgs,
    /// Go back to the first take instead of making a new one
    #[arg(long)]
    reset: bool,
}

type CliResult<T> = Result<T, Error>;

fn other(message: impl Into<String>) -> Error {
    Error::Other(message.into())
}

/// A script with everything derived from it.
struct Loaded {
    path: PathBuf,
    source: String,
    script: Script,
    plan: Plan,
    ws: Workspace,
    config: Config,
}

fn load(args: &ScriptArgs) -> CliResult<Loaded> {
    let path = args.script.clone();
    let source = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
    load_source(
        &path,
        source,
        args.voice.as_deref(),
        None,
        args.work.as_deref(),
    )
}

/// `draft` is a voice outside the library that speaks everything, with absolute paths.
fn load_source(
    path: &Path,
    source: String,
    voice: Option<&str>,
    draft: Option<&VoiceDef>,
    work: Option<&Path>,
) -> CliResult<Loaded> {
    let config = Config::load()?;
    let script = script::parse(&source)?;
    let ws = work.map_or_else(|| Workspace::for_script(path), Workspace::at);
    let takes = ws.takes()?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let plan = {
        let mut for_plan = script.clone();
        if let Some(voice) = voice {
            for_plan.meta.voice = Some(voice.to_owned());
        }
        if let Some(def) = draft {
            for_plan.meta.voices.insert(
                "draft".to_owned(),
                voice::VoiceSpec::Inline(Box::new(def.clone())),
            );
            for_plan.meta.voice = Some("draft".to_owned());
        }
        let voices_dir = config::voices_dir();
        let mut book = VoiceBook::new(&for_plan.meta.voices, dir, &voices_dir, &config);
        plan::build(
            &for_plan,
            &mut book,
            config.defaults.voice.as_deref(),
            &takes,
        )?
    };
    Ok(Loaded {
        path: path.to_owned(),
        source,
        script,
        plan,
        ws,
        config,
    })
}

/// Parses `1,3-5` into zero based chapter indexes.
fn chapter_list(text: &str, count: usize) -> CliResult<Vec<usize>> {
    let mut out = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (from, to) = part.split_once('-').unwrap_or((part, part));
        let parse = |s: &str| {
            s.trim()
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=count).contains(n))
        };
        match (parse(from), parse(to)) {
            (Some(from), Some(to)) if from <= to => out.extend(from - 1..to),
            _ => {
                return Err(other(format!(
                    "--chapters: '{part}' is not a chapter between 1 and {count}"
                )));
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

fn clock(seconds: f64) -> String {
    let total = seconds.round() as u64;
    if total >= 3600 {
        format!("{}:{:02}:{:02}", total / 3600, total / 60 % 60, total % 60)
    } else {
        format!("{}:{:02}", total / 60, total % 60)
    }
}

fn print_json(value: &Value) {
    out!("{value}");
}

fn status_word(status: Status) -> &'static str {
    match status {
        Status::Ok => "ok",
        Status::Review => "REVIEW",
        Status::Bad => "BAD",
        Status::Missing => "missing",
    }
}

fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(max - 1).collect::<String>())
    }
}

fn summary(project: &Project) -> String {
    let c = &project.counts;
    let mut parts = vec![format!("{} segments", c.segments), format!("{} ok", c.ok)];
    for (count, label) in [
        (c.review, "to review"),
        (c.bad, "broken"),
        (c.missing, "missing"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }
    format!("{} of audio, {}", clock(project.seconds), parts.join(", "))
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// The `cover:` head key names a file next to the script, not next to the workspace.
fn cover_path(loaded: &Loaded) -> Option<PathBuf> {
    let name = loaded.script.meta.cover.as_ref()?;
    let dir = loaded
        .path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Some(absolute(&dir.join(name)))
}

/// Plan warnings plus a bad cover, for `check`, `render` and the export that follows.
fn all_warnings(loaded: &Loaded) -> Vec<script::Warning> {
    let mut warnings = loaded.plan.warnings.clone();
    if let Some(path) = cover_path(loaded)
        && let Some(message) = export::cover_problem(&path)
    {
        warnings.push(script::Warning { line: 0, message });
    }
    warnings
}

fn project_json(loaded: &Loaded, project: &Project) -> Value {
    json!({
        "script": absolute(&loaded.path),
        "workspace": absolute(loaded.ws.root()),
        "project": project,
    })
}

fn output_options(
    loaded: &Loaded,
    output: &OutputArgs,
    chapters: Option<Vec<usize>>,
) -> CliResult<(PathBuf, ExportOptions)> {
    let from_name = output
        .output
        .as_ref()
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .and_then(Format::from_extension);
    let base = if output.acx {
        export::ACX
    } else {
        ExportOptions::default()
    };
    let format = output
        .format
        .map(Format::from)
        .or(from_name)
        .unwrap_or(base.format);
    let split = output.split || base.split;
    let stem = loaded.ws.root().with_extension("");
    let path = match (&output.output, split) {
        (Some(path), _) => path.clone(),
        (None, true) => stem,
        (None, false) => stem.with_extension(format.extension()),
    };
    let bitrate = output.bitrate.unwrap_or(base.bitrate);
    if !(16..=320).contains(&bitrate) {
        return Err(other("--bitrate must be between 16 and 320"));
    }
    if !(-9.0..=0.0).contains(&output.peak) {
        return Err(other("--peak must be between -9 and 0 dBTP"));
    }
    Ok((
        path,
        ExportOptions {
            format,
            bitrate,
            split,
            lufs: output.lufs.or(base.lufs),
            peak: if output.acx && output.peak == export::DEFAULT_PEAK {
                base.peak
            } else {
                output.peak
            },
            sample_rate: base.sample_rate,
            chapters,
            ..base
        },
    ))
}

/// What ACX asks for beyond the levels, checked against the script and the chapters.
fn acx_notes(pauses: &script::Pauses, project: &Project) -> Vec<String> {
    let mut notes = Vec::new();
    if !(500..=1000).contains(&pauses.start) || !(1000..=5000).contains(&pauses.end) {
        notes.push(format!(
            "ACX asks for 0.5 to 1 s of room tone at the start of each file and 1 to 5 s at the end; \
             this script has {} ms and {} ms. Set `pause: start: 700ms` and `end: 2s` in its head.",
            pauses.start, pauses.end
        ));
    }
    for chapter in &project.chapters {
        if chapter.seconds > 120.0 * 60.0 {
            notes.push(format!(
                "ACX allows at most 120 minutes per file; chapter {} \"{}\" is {:.0} minutes.",
                chapter.index + 1,
                chapter.title,
                chapter.seconds / 60.0
            ));
        }
    }
    notes
}

fn do_export(
    loaded: &Loaded,
    project: &Project,
    output: &OutputArgs,
    chapters: Option<Vec<usize>>,
    json: bool,
) -> CliResult<()> {
    let (path, mut options) = output_options(loaded, output, chapters)?;
    // ACX takes its cover separately; leave that export exactly as it was.
    if !output.acx {
        options.cover = cover_path(loaded);
        options.narrator = loaded.script.meta.narrator.clone();
    }
    let mut exported = export::export(project, &loaded.ws, &path, &options)?;
    if output.acx {
        exported
            .notes
            .extend(acx_notes(&loaded.script.meta.pauses, project));
    }
    if json {
        print_json(&json!({"result": "exported", "export": exported}));
    } else {
        for file in &exported.files {
            out!("wrote {}", file.display());
        }
        if let Some(chapters) = &exported.chapters_json {
            out!("wrote {} (podcast chapters)", chapters.display());
        }
        for note in &exported.notes {
            out!("note: {note}");
        }
    }
    Ok(())
}

fn warning_text(warning: &script::Warning) -> String {
    if warning.line > 0 {
        format!("line {}: {}", warning.line, warning.message)
    } else {
        warning.message.clone()
    }
}

fn render_cmd(args: &RenderArgs, json: bool) -> CliResult<()> {
    let loaded = load(&args.script)?;
    let chapters = args
        .chapters
        .as_deref()
        .map(|t| chapter_list(t, loaded.plan.chapters.len()))
        .transpose()?;
    let options = RenderOptions {
        synth: true,
        verify: !args.no_verify,
        retries: args.retries,
        chapters: chapters.clone(),
        limit: args.limit,
    };
    if !json {
        for warning in &all_warnings(&loaded) {
            eprintln!("warning: {}", warning_text(warning));
        }
    }
    let project = run_render(&loaded, &options, json)?;
    if json {
        print_json(&json!({"result": "rendered", "render": project_json(&loaded, &project)}));
    } else {
        out!("{}", summary(&project));
        if project.counts.review + project.counts.bad > 0 {
            out!(
                "Listen to the marked segments, then `symsound retake` or edit them. `symsound check` lists them."
            );
        }
    }
    if args.no_export {
        return Ok(());
    }
    let selected = || {
        project
            .chapters
            .iter()
            .filter(|c| chapters.as_ref().is_none_or(|list| list.contains(&c.index)))
    };
    let missing: usize = selected().map(|c| c.counts.missing).sum();
    let sounds_missing: usize = selected().map(|c| c.counts.sounds_missing).sum();
    if missing + sounds_missing > 0 {
        if !json {
            if missing > 0 {
                out!("No file written: {missing} segment(s) have no audio yet.");
            } else {
                out!("No file written: {sounds_missing} sound mark(s) have no clip yet.");
            }
        }
        return Ok(());
    }
    do_export(&loaded, &project, &args.output, chapters, json)
}

fn run_render(loaded: &Loaded, options: &RenderOptions, json: bool) -> CliResult<Project> {
    let mut studio = Studio::new(loaded.config.clone(), Some(loaded.ws.engine_log()));
    let started = std::time::Instant::now();
    let mut on_event = |event: &Event| {
        if json {
            print_json(&serde_json::to_value(event).unwrap_or(Value::Null));
            let _ = std::io::stdout().flush();
            return;
        }
        match event {
            Event::Start {
                segments,
                to_synthesise,
                chapters,
                sounds_to_make,
            } => {
                out!("{segments} segments in {chapters} chapter(s), {to_synthesise} to synthesise");
                if *sounds_to_make > 0 {
                    out!("{sounds_to_make} sound(s) to make after the speech");
                }
            }
            Event::Sound {
                done,
                of,
                seconds,
                synth_ms,
                description,
                ..
            } => {
                out!(
                    "[sound {done}/{of}] {:>4.1}s in {:>4.1}s  {}",
                    seconds,
                    *synth_ms as f64 / 1000.0,
                    shorten(description, 56)
                );
            }
            Event::SoundFailed { index, message } => eprintln!("sound {index} failed: {message}"),
            Event::Clip {
                done,
                of,
                seconds,
                synth_ms,
                attempts,
                status,
                text,
                ..
            } => {
                let elapsed = started.elapsed().as_secs_f64();
                let remaining = elapsed / *done as f64 * (*of - *done) as f64;
                let again = if *attempts > 1 {
                    format!(" ({attempts} attempts)")
                } else {
                    String::new()
                };
                out!(
                    "[{done}/{of}] {:>6} {:>4.1}s audio in {:>4.1}s{again}  {}  (about {} left)",
                    status_word(*status),
                    seconds,
                    *synth_ms as f64 / 1000.0,
                    shorten(text, 48),
                    clock(remaining),
                );
            }
            Event::Failed { index, message } => eprintln!("segment {index} failed: {message}"),
            Event::Chapter {
                index,
                title,
                seconds,
                ..
            } => {
                out!("chapter {} \"{}\": {}", index + 1, title, clock(*seconds));
            }
        }
    };
    render::render(
        &loaded.plan,
        &loaded.ws,
        &mut studio,
        options,
        &mut on_event,
    )
}

/// Layout and export never synthesise; this makes that a fact, not a promise.
struct NoStudio;

impl symsound_core::synth::Synth for NoStudio {
    fn synth(
        &mut self,
        _request: &symsound_core::synth::SynthRequest<'_>,
    ) -> symsound_core::Result<u64> {
        Err(other("this command does not synthesise"))
    }
}

fn layout(loaded: &Loaded, chapters: Option<Vec<usize>>) -> CliResult<Project> {
    let options = RenderOptions {
        synth: false,
        chapters,
        ..RenderOptions::default()
    };
    render::render(
        &loaded.plan,
        &loaded.ws,
        &mut NoStudio,
        &options,
        &mut |_| {},
    )
}

fn layout_cmd(args: &LayoutArgs, json: bool) -> CliResult<()> {
    let loaded = load(&args.script)?;
    let chapters = args
        .chapters
        .as_deref()
        .map(|t| chapter_list(t, loaded.plan.chapters.len()))
        .transpose()?;
    let project = layout(&loaded, chapters)?;
    if json {
        print_json(&json!({"result": "layout", "render": project_json(&loaded, &project)}));
    } else {
        out!("{}", summary(&project));
        out!("workspace: {}", loaded.ws.root().display());
    }
    Ok(())
}

fn clean_cmd(args: &CleanArgs, json: bool) -> CliResult<()> {
    let loaded = load(&args.script)?;
    let mut unused = render::unused_clips(&loaded.plan, &loaded.ws)?;
    unused.extend(render::unused_sounds(&loaded.plan, &loaded.ws)?);
    let bytes: u64 = unused
        .iter()
        .filter_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    if args.yes {
        for path in &unused {
            std::fs::remove_file(path).map_err(|e| Error::io(path, e))?;
        }
    }
    let clips = unused
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "wav"))
        .count();
    if json {
        print_json(&json!({
            "result": if args.yes { "removed" } else { "unused" },
            "files": unused.len(),
            "clips": clips,
            "bytes": bytes,
        }));
    } else if unused.is_empty() {
        out!("every clip is in use");
    } else {
        let size = bytes as f64 / 1_000_000.0;
        if args.yes {
            out!("removed {clips} unused clip(s), {size:.1} MB");
        } else {
            out!("{clips} unused clip(s), {size:.1} MB. Run again with --yes to remove them.");
        }
    }
    Ok(())
}

fn check_cmd(args: &ScriptArgs, json: bool) -> CliResult<()> {
    let loaded = load(args)?;
    let plan = &loaded.plan;
    let warnings = all_warnings(&loaded);
    let existing = |key: &str| loaded.ws.clip(key).is_file();
    if json {
        let chapters: Vec<Value> = plan
            .chapters
            .iter()
            .map(|c| json!({"index": c.index, "title": c.title, "items": c.items}))
            .collect();
        print_json(&json!({
            "result": "plan",
            "title": plan.title,
            "language": plan.language,
            "chapters": chapters,
            "voices": plan.voices.values().map(|v| json!({"key": v.key, "description": v.describe()})).collect::<Vec<_>>(),
            "warnings": warnings,
            "rendered": plan.segments().filter(|s| existing(&s.key)).count(),
            "sounds": plan.cues().filter(|c| !c.stop).count(),
            "sounds_made": plan.cues().filter(|c| !c.stop && loaded.ws.sound(&c.key).is_file()).count(),
            "findings": render::findings(plan, &loaded.ws),
        }));
        return Ok(());
    }
    let segments = plan.segments().count();
    let characters: usize = plan.segments().map(|s| s.spoken.chars().count()).sum();
    out!(
        "{}: {} chapter(s), {} segments, {} characters, language {}",
        plan.title.as_deref().unwrap_or("(untitled)"),
        plan.chapters.len(),
        segments,
        characters,
        plan.language
    );
    for voice in plan.voices.values() {
        let used = plan.segments().filter(|s| s.voice == voice.key).count();
        out!(
            "  voice {}: {} ({} segments)",
            voice.key,
            voice.describe(),
            used
        );
    }
    for chapter in &plan.chapters {
        let total = chapter.segments().count();
        let done = chapter.segments().filter(|s| existing(&s.key)).count();
        out!(
            "  {:>3}. {}  ({done}/{total} rendered)",
            chapter.index + 1,
            chapter.title
        );
        for cue in chapter.cues() {
            let state = if cue.stop {
                String::new()
            } else if loaded.ws.sound(&cue.key).is_file() {
                ", made".to_owned()
            } else {
                ", not made yet".to_owned()
            };
            let what = if cue.stop {
                "stop".to_owned()
            } else {
                let mut settings = vec![format!("{} s", cue.seconds)];
                if cue.gain_db != 0.0 {
                    settings.push(format!("{:+} dB", cue.gain_db));
                }
                if cue.take > 1 {
                    settings.push(format!("take {}", cue.take));
                }
                if cue.under {
                    settings.push("under the next sentence".to_owned());
                }
                format!(
                    "{} ({})",
                    shorten(&cue.description, 60),
                    settings.join(", ")
                )
            };
            out!(
                "       sound {} {}: {what}{state}",
                cue.index,
                cue.layer.word()
            );
        }
    }
    // What an earlier render left to listen to again.
    let findings = render::findings(plan, &loaded.ws);
    for finding in &findings {
        let check = finding.check.as_ref().filter(|c| c.errors() > 0);
        match (finding.status, check) {
            (_, Some(check)) => {
                out!(
                    "  segment {}: heard \"{}\"",
                    finding.index,
                    shorten(&check.heard, 70)
                );
                if !check.missing.is_empty() {
                    out!("      not heard: {}", check.missing.join(" "));
                }
                if !check.extra.is_empty() {
                    out!("      heard instead: {}", check.extra.join(" "));
                }
            }
            (render::Status::Bad, None) => {
                out!("  segment {}: no speech in the clip", finding.index);
            }
            (_, None) => match (finding.pace, finding.usual_pace) {
                (Some(pace), Some(usual)) => out!(
                    "  segment {}: unusual pace, {:.0} % {} than this voice usually reads",
                    finding.index,
                    (pace / usual - 1.0).abs() * 100.0,
                    if pace > usual { "slower" } else { "faster" }
                ),
                _ => out!("  segment {}: worth a second listen", finding.index),
            },
        }
    }
    if !findings.is_empty() {
        out!(
            "{} segment(s) to listen to again (symsound retake <script> --segment <number>).",
            findings.len()
        );
    }
    for warning in &warnings {
        out!("warning: {}", warning_text(warning));
    }
    Ok(())
}

fn export_cmd(args: &ExportCmd, json: bool) -> CliResult<()> {
    let loaded = load(&args.script)?;
    let chapters = args
        .chapters
        .as_deref()
        .map(|t| chapter_list(t, loaded.plan.chapters.len()))
        .transpose()?;
    // Lay out again, so the export always matches the script as it is now.
    let project = layout(&loaded, None)?;
    do_export(&loaded, &project, &args.output, chapters, json)
}

fn speak_cmd(args: &SpeakArgs, json: bool) -> CliResult<()> {
    let mut text = args.text.clone();
    if text == "-" {
        text.clear();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| Error::io("-", e))?;
    }
    if text.trim().is_empty() {
        return Err(other("nothing to speak"));
    }
    let language =
        script::normalize_language(&args.lang).ok_or_else(|| other("--lang must be de or en"))?;
    let body = match &args.style {
        Some(style) if !style.contains(['{', '}']) => format!("{{{style}}} {text}"),
        Some(_) => return Err(other("--style cannot contain braces")),
        None => text,
    };
    let out = args
        .output
        .clone()
        .unwrap_or_else(|| PathBuf::from("speech.wav"));
    let format = out
        .extension()
        .and_then(|e| e.to_str())
        .and_then(Format::from_extension)
        .ok_or_else(|| other("the output name must end in .wav, .m4a, .m4b or .mp3"))?;
    // A one-off script in a scratch workspace: the same pipeline as a book.
    let scratch = std::env::temp_dir().join(format!("symsound-speak-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).map_err(|e| Error::io(&scratch, e))?;
    let source = format!(
        "---\nlanguage: {language}\nspeak_headings: false\npause:\n  start: 0ms\n  end: 0ms\n---\n\n{body}\n"
    );
    let result = (|| -> CliResult<()> {
        let draft = args
            .voice_dir
            .as_deref()
            .map(voices::folder_voice)
            .transpose()?;
        let loaded = load_source(
            &scratch.join("speak.voice.md"),
            source,
            args.voice.as_deref(),
            draft.as_ref(),
            None,
        )?;
        let options = RenderOptions {
            verify: !args.no_verify,
            ..RenderOptions::default()
        };
        let project = run_render(&loaded, &options, json)?;
        if project.counts.missing > 0 {
            return Err(other("not every sentence could be synthesised"));
        }
        let options = ExportOptions {
            format,
            ..ExportOptions::default()
        };
        let exported = export::export(&project, &loaded.ws, &out, &options)?;
        if json {
            print_json(&json!({"result": "spoken", "export": exported, "counts": project.counts}));
        } else {
            out!("wrote {} ({})", out.display(), summary(&project));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    if args.play {
        symsound_core::audio::run("/usr/bin/afplay", &[out.as_os_str()])?;
    }
    Ok(())
}

fn import_cmd(args: &ImportArgs, json: bool) -> CliResult<()> {
    let imported = import::import(&args.document)?;
    let out = args.output.clone().unwrap_or_else(|| {
        let stem = args
            .document
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("script");
        args.document
            .with_file_name(format!("{}.voice.md", stem.trim_end_matches(".voice")))
    });
    if out == args.document {
        return Err(other("the document is already a script; nothing to import"));
    }
    if out.exists() && !args.force {
        return Err(other(format!(
            "{} exists. Use --force to overwrite it.",
            out.display()
        )));
    }
    let voice = args
        .voice
        .clone()
        .or_else(|| Config::load().ok().and_then(|c| c.defaults.voice));
    let text = imported.script(voice.as_deref());
    let parsed = script::parse(&text)?;
    std::fs::write(&out, &text).map_err(|e| Error::io(&out, e))?;
    let paragraphs = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b, script::Block::Paragraph(_)))
        .count();
    let headings = parsed
        .blocks
        .iter()
        .filter(|b| matches!(b, script::Block::Heading { .. }))
        .count();
    if json {
        print_json(&json!({
            "result": "imported", "script": out, "title": imported.title, "language": imported.language,
            "paragraphs": paragraphs, "headings": headings, "note": imported.note,
        }));
    } else {
        out!(
            "wrote {} ({paragraphs} paragraphs, {headings} headings, language {})",
            out.display(),
            imported.language
        );
        out!("note: {}", imported.note);
        out!(
            "Read it through, then: symsound render \"{}\"",
            out.display()
        );
    }
    Ok(())
}

/// Reads only the script, so it answers even while a speaker has no voice yet.
fn cast_cmd(args: &CastArgs, json: bool) -> CliResult<()> {
    let path = &args.script;
    let source = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let parsed = script::parse(&source)?;
    let library = symsound_core::voice::library_names(&symsound_core::config::voices_dir())?;
    let in_library = |name: &str| library.iter().any(|l| l.eq_ignore_ascii_case(name));
    let mut names: Vec<String> = Vec::new();
    for block in &parsed.blocks {
        if let script::Block::Paragraph(para) | script::Block::Heading { para, .. } = block
            && let Some(speaker) = &para.speaker
            && !names.iter().any(|n| n.eq_ignore_ascii_case(&speaker.name))
        {
            names.push(speaker.name.clone());
        }
    }
    for name in parsed.meta.voices.keys() {
        if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
            names.push(name.clone());
        }
    }
    let speakers: Vec<serde_json::Value> = names
        .iter()
        .map(|name| {
            let spec = parsed
                .meta
                .voices
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, v)| v);
            let (voice, source) = match spec {
                Some(symsound_core::voice::VoiceSpec::Library(voice)) => {
                    (Some(voice.clone()), "head")
                }
                Some(symsound_core::voice::VoiceSpec::Inline(_)) => (None, "inline"),
                None if in_library(name) => (Some(name.to_lowercase()), "library"),
                None => (None, "missing"),
            };
            let ready = source == "inline" || voice.as_deref().is_some_and(in_library);
            json!({"name": name, "voice": voice, "source": source, "ready": ready})
        })
        .collect();
    let default = parsed
        .meta
        .voice
        .clone()
        .or_else(|| Config::load().ok().and_then(|c| c.defaults.voice));
    if json {
        print_json(&json!({
            "result": "cast", "script": absolute(path), "default": default,
            "speakers": speakers, "library": library,
        }));
    } else {
        out!("default voice: {}", default.as_deref().unwrap_or("(none)"));
        for s in &speakers {
            out!(
                "@{}: {} ({})",
                s["name"].as_str().unwrap_or(""),
                s["voice"].as_str().unwrap_or("-"),
                s["source"].as_str().unwrap_or("")
            );
        }
    }
    Ok(())
}

/// Text from a file, or from standard input for `-`, with Unix line ends.
fn read_text(from: &Path) -> CliResult<String> {
    let text = if from.as_os_str() == "-" {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut text)
            .map_err(|e| other(format!("standard input: {e}")))?;
        text
    } else {
        std::fs::read_to_string(from).map_err(|e| Error::io(from, e))?
    };
    Ok(text.replace("\r\n", "\n"))
}

/// Replaces the whole text of a script, as an editor saves it. The text must be a
/// script; speakers may still lack a voice, `cast` shows which.
fn write_cmd(args: &WriteArgs, json: bool) -> CliResult<()> {
    let path = &args.script;
    let source = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
    let text = read_text(&args.from)?;
    script::parse(&text)?;
    write_edit(path, &source, &text, json)
}

fn new_cmd(args: &NewArgs, json: bool) -> CliResult<()> {
    let out = &args.script;
    let name = out.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !name.ends_with(".md") {
        return Err(other("a script is a .voice.md file, e.g. folge-1.voice.md"));
    }
    if out.exists() && !args.force {
        return Err(other(format!(
            "{} exists. Use --force to overwrite it.",
            out.display()
        )));
    }
    let body = match &args.from {
        Some(from) => read_text(from)?,
        None => String::new(),
    };
    let language = match &args.lang {
        Some(lang) => script::normalize_language(lang)
            .ok_or_else(|| other(format!("language '{lang}' is not supported, use de or en")))?,
        None if body.trim().is_empty() => "de",
        None => import::guess_language(&body),
    };
    let title = args.title.clone().unwrap_or_else(|| {
        name.trim_end_matches(".md")
            .trim_end_matches(".voice")
            .replace(['_', '-'], " ")
    });
    let voice = args
        .voice
        .clone()
        .or_else(|| Config::load().ok().and_then(|c| c.defaults.voice));
    let text = import::Imported {
        title,
        language,
        body,
        note: String::new(),
    }
    .script(voice.as_deref());
    let parsed = script::parse(&text)?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    }
    std::fs::write(out, &text).map_err(|e| Error::io(out, e))?;
    let paragraphs = parsed
        .blocks
        .iter()
        .filter(|b| {
            matches!(
                b,
                script::Block::Paragraph(_) | script::Block::Heading { .. }
            )
        })
        .count();
    if json {
        print_json(&json!({
            "result": "created", "script": absolute(out), "language": language, "paragraphs": paragraphs,
        }));
    } else {
        out!("wrote {} ({paragraphs} paragraphs)", out.display());
    }
    Ok(())
}

fn prepare_cmd(args: &PrepareArgs, json: bool) -> CliResult<()> {
    if !args.expand && !args.direct && !args.cast {
        return Err(other(
            "choose --expand (write out numbers and abbreviations), --direct (add directions), --cast (add speaker marks), or a combination",
        ));
    }
    let config = Config::load()?;
    let mut text = std::fs::read_to_string(&args.script).map_err(|e| Error::io(&args.script, e))?;
    let mut chat = LlmChat::new(&config.llm, args.provider.as_deref(), args.model.as_deref())?;
    let mut reports = Vec::new();
    for (enabled, mode, name) in [
        (args.expand, Mode::Expand, "expand"),
        (args.direct, Mode::Direct, "direct"),
        (args.cast, Mode::Cast, "cast"),
    ] {
        if !enabled {
            continue;
        }
        let show = !json && std::io::stderr().is_terminal();
        let outcome = prepare::prepare(&text, mode, &mut chat, &mut |done, of| {
            if show {
                eprint!("\r{name}: {done}/{of} paragraphs");
            }
        })?;
        if show {
            eprintln!();
        }
        text.clone_from(&outcome.text);
        reports.push((name, outcome));
    }
    script::parse(&text)?;
    let out = if args.in_place {
        args.script.clone()
    } else {
        args.output.clone().unwrap_or_else(|| {
            let name = args
                .script
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("script.voice.md");
            let stem = name
                .strip_suffix(".voice.md")
                .or_else(|| name.strip_suffix(".md"))
                .unwrap_or(name);
            args.script
                .with_file_name(format!("{stem}.prepared.voice.md"))
        })
    };
    std::fs::write(&out, &text).map_err(|e| Error::io(&out, e))?;
    if json {
        let passes: Vec<Value> = reports
            .iter()
            .map(|(name, o)| {
                let mut pass = json!({"pass": name, "paragraphs": o.paragraphs, "changed": o.changed, "rejected": o.rejected});
                if *name == "cast" {
                    pass["names"] = json!(o.names);
                    pass["unattributed"] = json!(o.unattributed);
                }
                pass
            })
            .collect();
        print_json(&json!({"result": "prepared", "script": out, "passes": passes}));
    } else {
        for (name, outcome) in &reports {
            out!(
                "{name}: {} of {} paragraphs changed, {} kept because the model changed the wording",
                outcome.changed,
                outcome.paragraphs,
                outcome.rejected.len()
            );
            for rejected in &outcome.rejected {
                out!("  line {}: {}", rejected.line, rejected.reason);
            }
            if *name == "cast" {
                out!("  speakers: {}", outcome.names.join(", "));
                for line in &outcome.unattributed {
                    out!("  line {line}: no speaker mark");
                }
            }
        }
        out!("wrote {}", out.display());
    }
    Ok(())
}

/// `edit sound` and `edit add-sound`: the mark is addressed by its own number.
fn edit_sound_cmd(what: &EditWhat, json: bool) -> CliResult<()> {
    let script_args = match what {
        EditWhat::Sound { script, .. } | EditWhat::AddSound { script, .. } => script,
        _ => unreachable!("only sound edits come here"),
    };
    let loaded = load(script_args)?;
    let (source, script, plan) = (&loaded.source, &loaded.script, &loaded.plan);
    let edited = match what {
        EditWhat::Sound {
            sound,
            description,
            seconds,
            level,
            take,
            under,
            wait,
            remove,
            ..
        } => {
            let take = take
                .as_deref()
                .map(|t| {
                    if t.eq_ignore_ascii_case("default") {
                        Ok(None)
                    } else {
                        t.parse::<u32>()
                            .map(Some)
                            .map_err(|_| other("--take is a number or default"))
                    }
                })
                .transpose()?;
            let change = edit::SoundChange {
                description: description.clone(),
                seconds: seconds.as_deref().map(seconds_arg).transpose()?,
                gain_db: level.as_deref().map(level_arg).transpose()?,
                take,
                under: if *under {
                    Some(true)
                } else if *wait {
                    Some(false)
                } else {
                    None
                },
                remove: *remove,
            };
            edit::set_sound(source, script, plan, *sound, &change)?
        }
        EditWhat::AddSound {
            layer,
            description,
            before,
            seconds,
            level,
            take,
            under,
            ..
        } => {
            let stop = description.trim().eq_ignore_ascii_case("stop");
            let mark = script::SoundMark {
                layer: (*layer).into(),
                description: if stop {
                    String::new()
                } else {
                    description.trim().to_owned()
                },
                stop,
                under: *under,
                seconds: seconds.as_deref().map(seconds_arg).transpose()?.flatten(),
                gain_db: level.as_deref().map(level_arg).transpose()?.flatten(),
                take: *take,
                span: script::Span::new(0, 0),
            };
            edit::add_sound(source, script, plan, *before, &mark)?
        }
        _ => unreachable!("only sound edits come here"),
    };
    if edited != *source {
        load_source(
            &loaded.path,
            edited.clone(),
            script_args.voice.as_deref(),
            None,
            script_args.work.as_deref(),
        )?;
    }
    write_edit(&loaded.path, source, &edited, json)
}

fn edit_cmd(args: &EditArgs, json: bool) -> CliResult<()> {
    if matches!(
        args.what,
        EditWhat::Sound { .. } | EditWhat::AddSound { .. }
    ) {
        return edit_sound_cmd(&args.what, json);
    }
    let script_args = match &args.what {
        EditWhat::Pause { at, .. }
        | EditWhat::Emphasis { at, .. }
        | EditWhat::Style { at, .. }
        | EditWhat::Text { at, .. }
        | EditWhat::Speaker { at, .. } => &at.script,
        EditWhat::Cast {
            script: path,
            name,
            voice,
        } => {
            // A script whose speakers cannot all be resolved yet must still be fixable here.
            let source = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
            let edited = edit::set_cast(&source, name, voice.as_deref())?;
            script::parse(&edited)?;
            return write_edit(path, &source, &edited, json);
        }
        EditWhat::Head {
            script: path,
            cover,
            narrator,
        } => {
            if cover.is_none() && narrator.is_none() {
                return Err(other("give --cover, --narrator or both"));
            }
            let source = std::fs::read_to_string(path).map_err(|e| Error::io(path, e))?;
            let mut edited = source.clone();
            for (key, value) in [("cover", cover), ("narrator", narrator)] {
                if let Some(value) = value {
                    edited = edit::set_head(&edited, key, Some(value))?;
                }
            }
            script::parse(&edited)?;
            return write_edit(path, &source, &edited, json);
        }
        EditWhat::Sound { .. } | EditWhat::AddSound { .. } => unreachable!("handled above"),
    };
    let segment_of = |what: &EditWhat| match what {
        EditWhat::Pause { at, .. }
        | EditWhat::Emphasis { at, .. }
        | EditWhat::Style { at, .. }
        | EditWhat::Text { at, .. }
        | EditWhat::Speaker { at, .. } => at.segment,
        EditWhat::Cast { .. }
        | EditWhat::Head { .. }
        | EditWhat::Sound { .. }
        | EditWhat::AddSound { .. } => {
            unreachable!("handled above")
        }
    };
    let at = SegmentArgs {
        script: script_args.clone(),
        segment: segment_of(&args.what),
    };
    let loaded = load(&at.script)?;
    let (source, script, plan) = (&loaded.source, &loaded.script, &loaded.plan);
    let edited = match &args.what {
        EditWhat::Pause { length, .. } => {
            let ms = if length.eq_ignore_ascii_case("default") {
                None
            } else {
                Some(
                    script::parse_duration(length)
                        .ok_or_else(|| other("--length is e.g. 600ms, 1.5s or default"))?,
                )
            };
            edit::set_pause(source, plan, at.segment, ms)?
        }
        EditWhat::Emphasis { word, level, .. } => {
            let level = match level {
                LevelArg::None => Emphasis::None,
                LevelArg::Moderate => Emphasis::Moderate,
                LevelArg::Strong => Emphasis::Strong,
            };
            edit::set_emphasis(source, script, plan, at.segment, *word, level)?
        }
        EditWhat::Style { style, .. } => {
            edit::set_style(source, script, plan, at.segment, style.as_deref())?
        }
        EditWhat::Text { text, .. } => edit::set_text(source, plan, at.segment, text)?,
        EditWhat::Speaker { speaker, .. } => {
            edit::set_speaker(source, script, plan, at.segment, speaker.as_deref())?
        }
        EditWhat::Cast { .. }
        | EditWhat::Head { .. }
        | EditWhat::Sound { .. }
        | EditWhat::AddSound { .. } => {
            unreachable!("handled above")
        }
    };
    if edited != *source {
        // The edited script must still be a script the same voices can read.
        load_source(
            &loaded.path,
            edited.clone(),
            at.script.voice.as_deref(),
            None,
            at.script.work.as_deref(),
        )?;
    }
    write_edit(&loaded.path, source, &edited, json)
}

/// Writes an edited script in one step (never half a file) and reports it.
fn write_edit(path: &Path, source: &str, edited: &str, json: bool) -> CliResult<()> {
    let changed = edited != source;
    if changed {
        let partial = path.with_extension("md.partial");
        std::fs::write(&partial, edited).map_err(|e| Error::io(&partial, e))?;
        std::fs::rename(&partial, path).map_err(|e| Error::io(path, e))?;
    }
    if json {
        print_json(&json!({"result": "edited", "script": absolute(path), "changed": changed}));
    } else if changed {
        out!("changed {}", path.display());
    } else {
        out!("nothing to change");
    }
    Ok(())
}

fn find_segment(loaded: &Loaded, index: usize) -> CliResult<&plan::Segment> {
    loaded
        .plan
        .segments()
        .find(|s| s.index == index)
        .ok_or_else(|| {
            other(format!(
                "there is no segment {index} (the script has {})",
                loaded.plan.segments().count()
            ))
        })
}

fn retake_cmd(args: &RetakeArgs, json: bool) -> CliResult<()> {
    let loaded = load(&args.at.script)?;
    let segment = find_segment(&loaded, args.at.segment)?;
    let mut takes = loaded.ws.takes()?;
    let take = if args.reset { 0 } else { segment.take + 1 };
    if take == 0 {
        takes.remove(&segment.base_key);
    } else {
        takes.insert(segment.base_key.clone(), take);
    }
    loaded.ws.save_takes(&takes)?;
    if json {
        print_json(&json!({"result": "retake", "segment": segment.index, "take": take}));
    } else {
        out!(
            "segment {} now uses take {}. Run `symsound render` to record it.",
            segment.index,
            take + 1
        );
    }
    Ok(())
}

fn align_cmd(args: &SegmentArgs, json: bool) -> CliResult<()> {
    let loaded = load(&args.script)?;
    let segment = find_segment(&loaded, args.segment)?;
    let clip = loaded.ws.clip(&segment.key);
    if !clip.is_file() {
        return Err(other(format!(
            "segment {} is not rendered yet",
            segment.index
        )));
    }
    let mut studio = Studio::new(loaded.config.clone(), Some(loaded.ws.engine_log()));
    let words = studio
        .ear()?
        .align(&clip, &segment.text, &segment.language)?;
    if json {
        print_json(&json!({"result": "aligned", "segment": segment.index, "words": words}));
    } else {
        for word in &words {
            out!("{:>7.2} {:>7.2}  {}", word.start, word.end, word.text);
        }
    }
    Ok(())
}

fn version_cmd(json: bool) -> CliResult<()> {
    let info = symaira_core_version::new(
        "symsound",
        env!("CARGO_PKG_VERSION"),
        symsound_core::SCHEMA_VERSION as i32,
    );
    if json {
        info.write(std::io::stdout())
            .map_err(|e| other(e.to_string()))
    } else {
        match env!("SYMSOUND_GIT_DESCRIBE") {
            "" => out!("symsound {}", info.version),
            build => out!("symsound {} ({build})", info.version),
        }
        Ok(())
    }
}

fn run(cli: &Cli) -> CliResult<()> {
    let json = cli.json;
    match &cli.command {
        Command::Speak(args) => speak_cmd(args, json),
        Command::Sfx(args) => compose::run(symsound_core::sound::Kind::Sfx, args, json),
        Command::Music(args) => compose::run(symsound_core::sound::Kind::Music, args, json),
        Command::Render(args) => render_cmd(args, json),
        Command::Layout(args) => layout_cmd(args, json),
        Command::Check(args) => check_cmd(args, json),
        Command::Export(args) => export_cmd(args, json),
        Command::New(args) => new_cmd(args, json),
        Command::Cast(args) => cast_cmd(args, json),
        Command::Write(args) => write_cmd(args, json),
        Command::Import(args) => import_cmd(args, json),
        Command::Prepare(args) => prepare_cmd(args, json),
        Command::Edit(args) => edit_cmd(args, json),
        Command::Retake(args) => retake_cmd(args, json),
        Command::Voice(args) => voices::run(args, json),
        Command::Align(args) => align_cmd(args, json),
        Command::Clean(args) => clean_cmd(args, json),
        Command::Doctor => doctor::run(json),
        Command::Version => version_cmd(json),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if cli.json {
                print_json(&json!({"result": "error", "error": error.to_string()}));
            } else {
                eprintln!("symsound: {error}");
            }
            ExitCode::FAILURE
        }
    }
}

/// Starts the worker for commands that talk to it directly.
pub(crate) fn engine(config: &Config) -> CliResult<EngineClient> {
    let path = EngineClient::locate(config)?;
    EngineClient::start(&path, None)
}

pub(crate) fn library_def(name: &str) -> CliResult<(VoiceDef, PathBuf)> {
    voice::load_library_def(name, &config::voices_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapter_lists() {
        assert_eq!(chapter_list("1,3-5", 6).unwrap(), [0, 2, 3, 4]);
        assert_eq!(chapter_list("2, 2 ,1", 3).unwrap(), [0, 1]);
        assert!(chapter_list("0", 3).is_err());
        assert!(chapter_list("4", 3).is_err());
        assert!(chapter_list("3-1", 3).is_err());
    }

    #[test]
    fn clocks_and_shortening() {
        assert_eq!(clock(59.6), "1:00");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(shorten("kurz", 10), "kurz");
        assert_eq!(shorten("ein langer Satz", 8), "ein lan…");
    }

    #[test]
    fn command_line_is_consistent() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
