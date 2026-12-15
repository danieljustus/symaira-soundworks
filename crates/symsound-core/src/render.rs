//! Rendering: synthesise what is missing, check it, lay out the timeline.
//!
//! A workspace is a directory next to the script (`<name>.symsound/`):
//!
//! ```text
//! clips/<key>.wav      one immutable clip per segment, with <key>.json beside it
//! sounds/<key>.wav     one clip per sound mark (48 kHz float stereo)
//! chapters/001/        mix.wav (speech), mix.pk (peaks) and timeline.json per chapter;
//!                      full.wav, the stereo mix with the sounds, when the script has any;
//!                      audio.json, what those mixes were made from
//! project.json         overview of all chapters
//! takes.json           which take of a segment is in use
//! ```
//!
//! Deleting the workspace loses nothing but computing time.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::audio::{self, MixWriter};
use crate::engine::ComposeRequest;
use crate::plan::{Chapter, Cue, Item, Pause, Plan, Segment, Takes, uses_prompt};
use crate::script::Warning;
use crate::sound;
use crate::soundmix::{self, Placed};
use crate::synth::{Synth, SynthRequest};
use crate::verify::{self, Check};
use crate::words::{self, WordTime};
use crate::{Error, Result, SAMPLE_RATE, SCHEMA_VERSION, ms_to_samples, samples_to_seconds};

/// A sentence is only judged by its pace when it has at least this many letters.
const PACE_MIN_LETTERS: usize = 30;
/// Deviation from the usual pace of a voice that makes a clip worth a look.
const PACE_TOLERANCE: f64 = 0.35;
/// Share of wrong words above which a clip counts as broken.
const BAD_WORD_ERROR: f64 = 0.34;

#[derive(Clone, Debug)]
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// The workspace that belongs to a script: `buch.voice.md` gets `buch.symsound/`, or the
    /// `buch.symvoice/` an earlier version made, so its clips are not rendered again.
    #[must_use]
    pub fn for_script(script: &Path) -> Self {
        let name = script
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("script");
        let stem = [".voice.md", ".md", ".markdown", ".txt"]
            .iter()
            .find_map(|ext| name.strip_suffix(ext))
            .unwrap_or(name);
        Self {
            root: crate::config::current_or_former(
                &script.with_file_name(format!("{stem}.symsound")),
                &script.with_file_name(format!("{stem}.symvoice")),
            ),
        }
    }

    /// A workspace at `root`, spelled without `.` parts and a trailing separator: looking at
    /// `link/` or `link/.` follows the link, so [`Workspace::check`] would see the folder behind
    /// it instead of the link itself. A `..` after a name stays and is refused by the check.
    #[must_use]
    pub fn at(root: &Path) -> Self {
        Self {
            root: root.components().collect(),
        }
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Refuses a workspace that is or holds a link. symsound makes only plain folders and files
    /// here; a link, in a script folder someone else made, would take writes, reads and `clean`
    /// to files outside the workspace. Looks as deep as the workspace goes (`chapters/001/`).
    ///
    /// # Errors
    /// Returns an error naming the first link found, or when the workspace cannot be read.
    pub fn check(&self) -> Result<()> {
        fn refuse(path: &Path) -> Error {
            Error::Other(format!(
                "{} is a link; a workspace holds only the folders and files symsound makes. \
                 Remove the link or put the real folder in its place.",
                path.display()
            ))
        }
        fn walk(dir: &Path, depth: u8) -> Result<()> {
            for entry in std::fs::read_dir(dir).map_err(|e| Error::io(dir, e))? {
                let entry = entry.map_err(|e| Error::io(dir, e))?;
                let kind = entry.file_type().map_err(|e| Error::io(dir, e))?;
                if kind.is_symlink() {
                    return Err(refuse(&entry.path()));
                }
                if kind.is_dir() && depth > 1 {
                    walk(&entry.path(), depth - 1)?;
                }
            }
            Ok(())
        }
        // `name/..` goes to the parent of whatever `name` is, a link's target included, so the
        // folder it means cannot be told from the letters. Only leading `..` parts are clear.
        let parts = self.root.components();
        if parts
            .skip_while(|part| matches!(part, Component::ParentDir))
            .any(|part| part == Component::ParentDir)
        {
            return Err(Error::Other(format!(
                "{}: a workspace path must not go back up with `..` after a folder name. \
                 Give the workspace folder itself.",
                self.root.display()
            )));
        }
        match std::fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.file_type().is_symlink() => Err(refuse(&self.root)),
            Ok(meta) if meta.is_dir() => walk(&self.root, 3),
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(Error::io(&self.root, e)),
            _ => Ok(()),
        }
    }

    #[must_use]
    pub fn clip(&self, key: &str) -> PathBuf {
        self.root.join("clips").join(format!("{key}.wav"))
    }

    /// A clip of music or a sound effect: `sounds/<key>.wav`.
    #[must_use]
    pub fn sound(&self, key: &str) -> PathBuf {
        self.root.join("sounds").join(format!("{key}.wav"))
    }

    #[must_use]
    pub fn clip_meta(&self, key: &str) -> PathBuf {
        self.root.join("clips").join(format!("{key}.json"))
    }

    #[must_use]
    pub fn chapter_dir(&self, index: usize) -> PathBuf {
        self.root.join("chapters").join(format!("{:03}", index + 1))
    }

    #[must_use]
    pub fn engine_log(&self) -> PathBuf {
        self.root.join("engine.log")
    }

    /// # Errors
    /// Returns an error when the takes file exists but is invalid.
    pub fn takes(&self) -> Result<Takes> {
        let path = self.root.join("takes.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|e| Error::Other(format!("{}: {e}", path.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Takes::new()),
            Err(e) => Err(Error::io(&path, e)),
        }
    }

    /// # Errors
    /// Returns an error when the file cannot be written.
    pub fn save_takes(&self, takes: &Takes) -> Result<()> {
        write_json(&self.root.join("takes.json"), takes)
    }

    fn read_meta(&self, key: &str) -> Option<ClipMeta> {
        let text = std::fs::read_to_string(self.clip_meta(key)).ok()?;
        serde_json::from_str(&text).ok()
    }
}

pub(crate) fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    }
    let mut text = serde_json::to_string_pretty(value).map_err(|e| Error::Other(e.to_string()))?;
    text.push('\n');
    audio::write_file(path, text)
}

/// What is known about a clip besides its samples.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClipMeta {
    pub key: String,
    pub text: String,
    pub voice: String,
    pub samples: u64,
    /// Silent samples at the start and at the end.
    pub lead: u64,
    pub trail: u64,
    pub words: usize,
    pub synth_ms: u64,
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
}

impl ClipMeta {
    /// Seconds of speech per letter, when the clip is long enough to judge.
    #[must_use]
    pub fn pace(&self) -> Option<f64> {
        let speech = self.samples.saturating_sub(self.lead + self.trail);
        let letters = verify::letters(&self.text);
        (letters >= PACE_MIN_LETTERS && speech > 0)
            .then(|| samples_to_seconds(speech) / letters as f64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// Worth listening to: a word differs or the pace is unusual.
    Review,
    /// Clearly not the text.
    Bad,
    /// Not synthesised yet.
    Missing,
}

fn status_of(meta: &ClipMeta, usual_pace: Option<f64>) -> Status {
    if meta.samples <= meta.lead + meta.trail {
        return Status::Bad;
    }
    if let Some(check) = &meta.check {
        if check.word_error > BAD_WORD_ERROR {
            return Status::Bad;
        }
        if check.errors() > 0 {
            return Status::Review;
        }
    }
    if pace_off(meta, usual_pace).is_some() {
        return Status::Review;
    }
    Status::Ok
}

/// How far a clip is from the usual pace of its voice, when that is far enough
/// to be worth a look: 0.5 is half as slow again, -0.3 is 30 % faster.
fn pace_off(meta: &ClipMeta, usual_pace: Option<f64>) -> Option<f64> {
    let off = meta.pace()? / usual_pace? - 1.0;
    (off.abs() > PACE_TOLERANCE).then_some(off)
}

fn median(values: &[f64]) -> Option<f64> {
    if values.len() < 10 {
        return None;
    }
    let mut recent: Vec<f64> = values.iter().rev().take(200).copied().collect();
    recent.sort_by(f64::total_cmp);
    Some(recent[recent.len() / 2])
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TimelineItem {
    Segment {
        start: u64,
        samples: u64,
        status: Status,
        #[serde(flatten)]
        segment: Box<Segment>,
        /// Silence inside the clip before and after the speech, in samples.
        lead: u64,
        trail: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        check: Option<Check>,
        /// Seconds of speech per letter.
        #[serde(skip_serializing_if = "Option::is_none")]
        pace: Option<f64>,
        /// Set when the pace is unusual for the voice: 0.5 is half as slow
        /// again, -0.3 is 30 % faster.
        #[serde(skip_serializing_if = "Option::is_none")]
        pace_off: Option<f64>,
        /// Where each word is spoken, in samples from the start of the segment.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        words: Vec<WordTime>,
    },
    Pause {
        start: u64,
        samples: u64,
        #[serde(flatten)]
        pause: Pause,
    },
    /// A sound mark. A sound effect the speech waits for takes `samples` of the speech mix
    /// (silence there); a bed covers `samples` of the stereo mix and none of the speech mix.
    Sound {
        start: u64,
        samples: u64,
        status: Status,
        #[serde(flatten)]
        cue: Box<Cue>,
        /// Gain the clip got to reach its level against the speech, in dB.
        #[serde(skip_serializing_if = "Option::is_none")]
        gain_db_applied: Option<f64>,
        /// How long the sound is heard in the stereo mix, in samples from `start`; also set
        /// for an effect under speech, whose `samples` are 0.
        #[serde(default)]
        audible: u64,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Counts {
    pub segments: usize,
    pub ok: usize,
    pub review: usize,
    pub bad: usize,
    pub missing: usize,
    /// Sound marks that need a clip, and how many of them have none yet.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sounds: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub sounds_missing: usize,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Counts {
    fn add(&mut self, status: Status) {
        self.segments += 1;
        match status {
            Status::Ok => self.ok += 1,
            Status::Review => self.review += 1,
            Status::Bad => self.bad += 1,
            Status::Missing => self.missing += 1,
        }
    }

    fn add_sound(&mut self, missing: bool) {
        self.sounds += 1;
        if missing {
            self.sounds_missing += 1;
        }
    }

    fn sum(&mut self, other: &Self) {
        self.segments += other.segments;
        self.ok += other.ok;
        self.review += other.review;
        self.bad += other.bad;
        self.missing += other.missing;
        self.sounds += other.sounds;
        self.sounds_missing += other.sounds_missing;
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Timeline {
    pub schema: u32,
    pub sample_rate: u32,
    pub chapter: usize,
    pub title: String,
    pub samples: u64,
    pub seconds: f64,
    /// File names relative to the chapter directory.
    pub mix: String,
    pub peaks: String,
    pub peak_bucket: u32,
    /// The stereo mix with music and sound effects, when the script has sound marks. It is
    /// what plays and what is exported; `mix` stays the speech alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound_mix: Option<String>,
    pub counts: Counts,
    pub items: Vec<TimelineItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChapterInfo {
    pub index: usize,
    pub title: String,
    /// Directory relative to the workspace.
    pub dir: String,
    pub samples: u64,
    pub seconds: f64,
    pub counts: Counts,
    /// `full.wav` when the chapter is mixed with sounds; the export uses it instead of `mix.wav`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_mix: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VoiceInfo {
    pub key: String,
    pub description: String,
    /// The library voice behind the name; absent for a voice defined in the script.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub schema: u32,
    pub title: Option<String>,
    pub author: Option<String>,
    /// Cover image from the head, as written there (relative to the script).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub narrator: Option<String>,
    pub language: String,
    pub seconds: f64,
    pub counts: Counts,
    pub chapters: Vec<ChapterInfo>,
    pub voices: Vec<VoiceInfo>,
    pub warnings: Vec<Warning>,
}

#[derive(Clone, Debug)]
pub struct RenderOptions {
    /// Synthesise missing clips. Off: only lay out what exists.
    pub synth: bool,
    /// Listen to every new clip and compare it with its text.
    pub verify: bool,
    /// Extra attempts for a clip that does not match its text.
    pub retries: u32,
    /// Chapters to work on (zero based). `None`: all.
    pub chapters: Option<Vec<usize>>,
    /// Stop after this many new clips. For previews.
    pub limit: Option<usize>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            synth: true,
            verify: true,
            retries: 2,
            chapters: None,
            limit: None,
        }
    }
}

/// Progress, one JSON object per line when printed.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Event {
    Start {
        segments: usize,
        to_synthesise: usize,
        chapters: usize,
        /// Clips of music and sound effects still to make.
        #[serde(skip_serializing_if = "is_zero")]
        sounds_to_make: usize,
    },
    /// A clip of music or a sound effect was made.
    Sound {
        index: usize,
        done: usize,
        of: usize,
        seconds: f64,
        synth_ms: u64,
        description: String,
    },
    SoundFailed {
        index: usize,
        message: String,
    },
    Clip {
        index: usize,
        done: usize,
        of: usize,
        seconds: f64,
        synth_ms: u64,
        attempts: u32,
        status: Status,
        text: String,
    },
    Failed {
        index: usize,
        message: String,
    },
    Chapter {
        index: usize,
        title: String,
        seconds: f64,
        mix: String,
    },
}

fn seed(key: &str, attempt: u32) -> u64 {
    let digest = Sha256::digest(format!("{key}/{attempt}").as_bytes());
    u64::from(u32::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3],
    ]))
}

fn word_count(text: &str) -> usize {
    verify::words(text).len().max(1)
}

struct Attempt {
    path: PathBuf,
    meta: ClipMeta,
    /// Lower is better: wrong words first, then distance from the usual pace.
    score: (usize, u64),
}

/// Compares what was heard with the segment, as written and as handed to the
/// engine (a lexicon entry can make the two differ), and keeps the better match.
fn judge(segment: &Segment, heard: &str) -> Check {
    let by_text = verify::compare(&segment.text, heard);
    let by_spoken = verify::compare(&segment.spoken, heard);
    if by_spoken.errors() < by_text.errors() {
        by_spoken
    } else {
        by_text
    }
}

/// The verdict of two listeners: `heard` is the transcript closer to the text,
/// `other` the second one.
fn verdict(first: Check, second: Check) -> Check {
    let (mut best, rest) = if second.errors() < first.errors() {
        (second, first)
    } else {
        (first, second)
    };
    best.other = Some(rest.heard);
    best
}

/// Asks the second listener about a clip the first one did not hear as written.
fn second_opinion(segment: &Segment, first: Check, studio: &mut dyn Synth, wav: &Path) -> Check {
    if first.errors() == 0 || first.other.is_some() {
        return first;
    }
    match studio.second_opinion(wav, &segment.language) {
        Ok(Some(heard)) => verdict(first, judge(segment, &heard)),
        // No second listener, or one that fails, changes nothing.
        _ => first,
    }
}

/// Synthesises one segment, with retries, and stores the best attempt.
fn produce(
    segment: &Segment,
    plan: &Plan,
    ws: &Workspace,
    studio: &mut dyn Synth,
    options: &RenderOptions,
    usual_pace: Option<f64>,
) -> Result<ClipMeta> {
    let voice = plan
        .voices
        .get(&segment.voice)
        .ok_or_else(|| Error::Other(format!("voice '{}' is not resolved", segment.voice)))?;
    let target = ws.clip(&segment.key);
    let dir = target.parent().expect("clip has a directory");
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let mut best: Option<Attempt> = None;
    let mut last_error = None;
    let mut attempts = 0;
    for attempt in 0..=options.retries {
        attempts = attempt + 1;
        let path = dir.join(format!("{}.try{attempt}.wav", segment.key));
        let request = SynthRequest {
            voice,
            text: &segment.spoken,
            language: &segment.language,
            style: segment.instruct.as_deref(),
            prompt: uses_prompt(voice, segment.instruct.as_deref()),
            seed: seed(&segment.key, attempt),
            out: &path,
        };
        let synth_ms = match studio.synth(&request) {
            Ok(ms) => ms,
            Err(e) => {
                last_error = Some(e);
                continue;
            }
        };
        let samples = audio::normalize_clip(&path)?;
        let (lead, trail) = audio::edges(&samples);
        let mut meta = ClipMeta {
            key: segment.key.clone(),
            text: segment.text.clone(),
            voice: segment.voice.clone(),
            samples: samples.len() as u64,
            lead: lead as u64,
            trail: trail as u64,
            words: word_count(&segment.text),
            synth_ms,
            attempts,
            check: None,
        };
        if options.verify && lead < samples.len() {
            // A listener that fails is not a reason to lose the clip.
            if let Ok(Some(heard)) = studio.transcribe(&path, &segment.language) {
                let first = judge(segment, &heard);
                meta.check = Some(second_opinion(segment, first, studio, &path));
            }
        }
        let status = status_of(&meta, usual_pace);
        let errors = match (&meta.check, status) {
            (_, Status::Bad) if meta.check.is_none() => usize::MAX,
            (Some(check), _) => check.errors(),
            (None, _) => 0,
        };
        let off_pace = match (meta.pace(), usual_pace) {
            (Some(pace), Some(usual)) => ((pace - usual).abs() / usual * 1000.0) as u64,
            _ => 0,
        };
        let candidate = Attempt {
            path,
            meta,
            score: (errors, off_pace),
        };
        let better = best.as_ref().is_none_or(|b| candidate.score < b.score);
        if better {
            if let Some(old) = best.replace(candidate) {
                let _ = std::fs::remove_file(old.path);
            }
        } else {
            let _ = std::fs::remove_file(&candidate.path);
        }
        if status == Status::Ok {
            break;
        }
    }
    let Some(mut best) = best else {
        return Err(last_error.unwrap_or_else(|| Error::Other("no audio produced".to_owned())));
    };
    best.meta.attempts = attempts;
    std::fs::rename(&best.path, &target).map_err(|e| Error::io(&target, e))?;
    write_json(&ws.clip_meta(&segment.key), &best.meta)?;
    Ok(best.meta)
}

/// The stored meta data of a clip, with its transcript judged again: the rules
/// of comparison may have improved since the clip was made, the recording has
/// not changed.
fn stored(segment: &Segment, ws: &Workspace) -> Option<ClipMeta> {
    let mut meta = ws.read_meta(&segment.key)?;
    if let Some(check) = &meta.check {
        let first = judge(segment, &check.heard);
        meta.check = Some(match &check.other {
            Some(other) => verdict(first, judge(segment, other)),
            None => first,
        });
    }
    Some(meta)
}

fn unused_in(
    dir: &Path,
    used: &std::collections::BTreeSet<&str>,
    temp_marker: &str,
) -> Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::io(dir, e)),
    };
    let mut unused = Vec::new();
    for entry in entries {
        let path = entry.map_err(|e| Error::io(dir, e))?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `<key>.wav`, `<key>.json`, `<key>.try<n>.wav`, `<key>.raw.wav`: key ends at first dot.
        let key = name.split('.').next().unwrap_or(name);
        if name.contains(temp_marker) || !used.contains(key) {
            unused.push(path);
        }
    }
    unused.sort();
    Ok(unused)
}

/// Files in the clip store that the plan does not use: clips of old wordings and
/// takes, and attempts left behind by a render that was stopped. Undoing an edit
/// after removing them costs a new synthesis.
///
/// # Errors
/// Returns an error when the clip store cannot be read.
pub fn unused_clips(plan: &Plan, ws: &Workspace) -> Result<Vec<PathBuf>> {
    let used = plan.segments().map(|s| s.key.as_str()).collect();
    unused_in(&ws.root().join("clips"), &used, ".try")
}

/// Clips in the sound store that the plan does not use.
///
/// # Errors
/// Returns an error when the store cannot be read.
pub fn unused_sounds(plan: &Plan, ws: &Workspace) -> Result<Vec<PathBuf>> {
    let used = plan.cues().map(|c| c.key.as_str()).collect();
    unused_in(&ws.root().join("sounds"), &used, ".raw")
}

/// Makes the clip of one sound mark and stores it at the workspace's rate.
fn produce_sound(cue: &Cue, ws: &Workspace, studio: &mut dyn Synth) -> Result<u64> {
    let target = ws.sound(&cue.key);
    let dir = target.parent().expect("sound has a directory");
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
    let raw = dir.join(format!("{}.raw.wav", cue.key));
    let synth_ms = studio
        .compose(&ComposeRequest {
            text: &cue.description,
            seconds: cue.make_seconds,
            steps: sound::STEPS,
            cfg: sound::CFG,
            seed: cue.seed,
            out: &raw,
        })?
        .ok_or_else(|| {
            Error::Other("this backend cannot make music or sound effects".to_owned())
        })?;
    let rate = hound::WavReader::open(&raw)
        .map(|r| r.spec().sample_rate)
        .ok();
    let result = if rate == Some(SAMPLE_RATE) {
        std::fs::rename(&raw, &target).map_err(|e| Error::io(&target, e))
    } else {
        sound::convert(&raw, &target, SAMPLE_RATE)
    };
    let _ = std::fs::remove_file(&raw);
    result.map(|()| synth_ms)
}

/// A rendered segment that is worth a second listen.
#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub index: usize,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    /// Seconds of speech per letter, and what is usual for the voice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pace: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usual_pace: Option<f64>,
}

/// The rendered segments of a plan that a render would mark for review, by
/// the same rules. Reads only: nothing is synthesised or written.
#[must_use]
pub fn findings(plan: &Plan, ws: &Workspace) -> Vec<Finding> {
    let mut seen: Vec<(&Segment, ClipMeta)> = Vec::new();
    let mut paces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for segment in plan.segments() {
        if !ws.clip(&segment.key).is_file() {
            continue;
        }
        if let Some(meta) = stored(segment, ws) {
            if let Some(pace) = meta.pace() {
                paces.entry(segment.voice.clone()).or_default().push(pace);
            }
            seen.push((segment, meta));
        }
    }
    seen.into_iter()
        .filter_map(|(segment, meta)| {
            let usual = paces.get(&segment.voice).and_then(|values| median(values));
            let status = status_of(&meta, usual);
            (status != Status::Ok).then(|| Finding {
                index: segment.index,
                status,
                pace: meta.pace(),
                usual_pace: usual,
                check: meta.check,
            })
        })
        .collect()
}

/// Reads the meta data of an existing clip, rebuilding it when the side file
/// is gone.
fn existing(segment: &Segment, ws: &Workspace) -> Result<Option<ClipMeta>> {
    let path = ws.clip(&segment.key);
    if !path.is_file() {
        return Ok(None);
    }
    if let Some(meta) = stored(segment, ws) {
        return Ok(Some(meta));
    }
    let (samples, rate) = audio::read_wav(&path)?;
    if rate != SAMPLE_RATE {
        return Err(Error::Audio {
            path,
            message: format!("clip has {rate} Hz, expected {SAMPLE_RATE}"),
        });
    }
    let (lead, trail) = audio::edges(&samples);
    let meta = ClipMeta {
        key: segment.key.clone(),
        text: segment.text.clone(),
        voice: segment.voice.clone(),
        samples: samples.len() as u64,
        lead: lead as u64,
        trail: trail as u64,
        words: word_count(&segment.text),
        synth_ms: 0,
        attempts: 0,
        check: None,
    };
    write_json(&ws.clip_meta(&segment.key), &meta)?;
    Ok(Some(meta))
}

/// Raise when `assemble` lays out or mixes differently, so that chapters laid out by an
/// earlier build of the same version are mixed again.
const LAYOUT_VERSION: u32 = 1;

fn put(hasher: &mut Sha256, part: &[u8]) {
    hasher.update((part.len() as u64).to_le_bytes());
    hasher.update(part);
}

/// Size and time of change of a file, or nothing when it is not there.
fn stamp(path: &Path) -> Vec<u8> {
    let Some(meta) = std::fs::metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_file)
    else {
        return Vec::new();
    };
    let changed = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    [
        meta.len().to_le_bytes().as_slice(),
        changed.to_le_bytes().as_slice(),
    ]
    .concat()
}

/// What the audio of a chapter is made from: its items, the clips and sounds on disk and how
/// they are cut. Two layouts with the same key write the same `mix.wav`, `mix.pk` and
/// `full.wav`, and the same positions, edges, words and levels into the timeline.
fn audio_key(
    chapter: &Chapter,
    plan: &Plan,
    ws: &Workspace,
    metas: &BTreeMap<String, ClipMeta>,
) -> String {
    let mut h = Sha256::new();
    put(&mut h, env!("CARGO_PKG_VERSION").as_bytes());
    put(&mut h, &LAYOUT_VERSION.to_le_bytes());
    put(&mut h, &[u8::from(plan.trim), u8::from(plan.has_sounds())]);
    for item in &chapter.items {
        match item {
            Item::Pause(pause) => {
                put(&mut h, b"pause");
                put(&mut h, &pause.ms.to_le_bytes());
            }
            Item::Sound(cue) => {
                put(&mut h, b"sound");
                put(&mut h, cue.key.as_bytes());
                put(
                    &mut h,
                    serde_json::to_string(&cue.layer)
                        .unwrap_or_default()
                        .as_bytes(),
                );
                put(&mut h, &[u8::from(cue.stop), u8::from(cue.waits())]);
                put(&mut h, &cue.seconds.to_le_bytes());
                put(&mut h, &cue.gain_db.to_le_bytes());
                put(&mut h, &stamp(&ws.sound(&cue.key)));
            }
            Item::Segment(segment) => {
                put(&mut h, b"segment");
                put(&mut h, segment.key.as_bytes());
                put(&mut h, segment.text.as_bytes());
                // Words are placed by their text; where they stand in the script does not
                // change the sound, so an edit before them leaves the chapter as it is.
                for token in &segment.tokens {
                    put(&mut h, token.text.as_bytes());
                }
                put(&mut h, &stamp(&ws.clip(&segment.key)));
                if let Some(meta) = metas.get(&segment.key) {
                    put(
                        &mut h,
                        &[meta.lead.to_le_bytes(), meta.trail.to_le_bytes()].concat(),
                    );
                }
            }
        }
    }
    hex::encode(h.finalize())
}

/// What an earlier `timeline.json` says that came from the audio.
#[derive(Deserialize)]
struct Laid {
    samples: u64,
    items: Vec<LaidItem>,
}

#[derive(Deserialize)]
struct LaidItem {
    start: u64,
    samples: u64,
    #[serde(default)]
    lead: u64,
    #[serde(default)]
    trail: u64,
    #[serde(default)]
    words: Vec<WordTime>,
    #[serde(default)]
    gain_db_applied: Option<f64>,
    #[serde(default)]
    audible: u64,
}

/// The timeline of a chapter whose audio has not changed since its mixes were written: the
/// numbers that come from the audio are those of the last layout, what comes from the plan and
/// the clip checks (status, pace) is worked out again. Nothing is read from the audio files.
fn reuse(
    chapter: &Chapter,
    plan: &Plan,
    ws: &Workspace,
    metas: &BTreeMap<String, ClipMeta>,
    usual: &BTreeMap<String, f64>,
    key: &str,
) -> Option<Timeline> {
    let dir = ws.chapter_dir(chapter.index);
    let stored: String =
        serde_json::from_str(&std::fs::read_to_string(dir.join("audio.json")).ok()?).ok()?;
    let mixes = ["mix.wav", "mix.pk"]
        .into_iter()
        .chain(plan.has_sounds().then_some("full.wav"));
    if stored != key || !mixes.into_iter().all(|name| dir.join(name).is_file()) {
        return None;
    }
    let laid: Laid =
        serde_json::from_str(&std::fs::read_to_string(dir.join("timeline.json")).ok()?).ok()?;
    if laid.items.len() != chapter.items.len() {
        return None;
    }
    let mut counts = Counts::default();
    let items = chapter
        .items
        .iter()
        .zip(laid.items)
        .map(|(item, laid)| match item {
            Item::Pause(pause) => TimelineItem::Pause {
                start: laid.start,
                samples: laid.samples,
                pause: pause.clone(),
            },
            Item::Sound(cue) => {
                let missing = !cue.stop && !ws.sound(&cue.key).is_file();
                if !cue.stop {
                    counts.add_sound(missing);
                }
                TimelineItem::Sound {
                    start: laid.start,
                    samples: laid.samples,
                    status: if missing { Status::Missing } else { Status::Ok },
                    cue: Box::new(cue.clone()),
                    gain_db_applied: laid.gain_db_applied,
                    audible: laid.audible,
                }
            }
            Item::Segment(segment) => {
                let meta = metas.get(&segment.key);
                let usual_pace = usual.get(&segment.voice).copied();
                let status = meta.map_or(Status::Missing, |m| status_of(m, usual_pace));
                counts.add(status);
                TimelineItem::Segment {
                    start: laid.start,
                    samples: laid.samples,
                    status,
                    segment: Box::new(segment.clone()),
                    lead: laid.lead,
                    trail: laid.trail,
                    check: meta.and_then(|m| m.check.clone()),
                    pace: meta.and_then(ClipMeta::pace),
                    pace_off: meta.and_then(|m| pace_off(m, usual_pace)),
                    words: laid.words,
                }
            }
        })
        .collect();
    Some(timeline(chapter, plan, laid.samples, counts, items))
}

fn timeline(
    chapter: &Chapter,
    plan: &Plan,
    samples: u64,
    counts: Counts,
    items: Vec<TimelineItem>,
) -> Timeline {
    Timeline {
        schema: SCHEMA_VERSION,
        sample_rate: SAMPLE_RATE,
        chapter: chapter.index,
        title: chapter.title.clone(),
        samples,
        seconds: samples_to_seconds(samples),
        mix: "mix.wav".to_owned(),
        peaks: "mix.pk".to_owned(),
        peak_bucket: audio::PEAK_BUCKET,
        sound_mix: plan.has_sounds().then(|| "full.wav".to_owned()),
        counts,
        items,
    }
}

fn assemble(
    chapter: &Chapter,
    plan: &Plan,
    ws: &Workspace,
    metas: &BTreeMap<String, ClipMeta>,
    usual: &BTreeMap<String, f64>,
) -> Result<Timeline> {
    let dir = ws.chapter_dir(chapter.index);
    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, e))?;
    let key = audio_key(chapter, plan, ws, metas);
    if let Some(timeline) = reuse(chapter, plan, ws, metas, usual, &key) {
        write_json(&dir.join("timeline.json"), &timeline)?;
        return Ok(timeline);
    }
    // A layout stopped half way must not leave a key that vouches for its files.
    let key_file = dir.join("audio.json");
    match std::fs::remove_file(&key_file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Error::io(&key_file, e)),
        _ => {}
    }
    let mut mix = MixWriter::create(&dir.join("mix.wav"))?;
    let mut items = Vec::with_capacity(chapter.items.len());
    let mut counts = Counts::default();
    // Sound marks with their clip, laid out once the level of the speech is known.
    let mut sounds: Vec<(usize, Option<sound::Stereo>)> = Vec::new();
    for item in &chapter.items {
        let start = mix.position();
        match item {
            Item::Pause(pause) => {
                let samples = ms_to_samples(pause.ms);
                mix.silence(samples)?;
                items.push(TimelineItem::Pause {
                    start,
                    samples,
                    pause: pause.clone(),
                });
            }
            Item::Sound(cue) => {
                let clip = if cue.stop {
                    None
                } else {
                    let path = ws.sound(&cue.key);
                    path.is_file()
                        .then(|| sound::read_stereo(&path))
                        .transpose()?
                };
                let missing = !cue.stop && clip.is_none();
                if !cue.stop {
                    counts.add_sound(missing);
                }
                let clip = clip.map(|mut audio| {
                    let frames = (f64::from(cue.seconds) * f64::from(audio.rate)).round() as usize;
                    if cue.layer.is_bed() {
                        sound::make_loop(&audio, frames)
                    } else {
                        audio.left.truncate(frames);
                        audio.right.truncate(frames);
                        sound::trim_tail(&mut audio);
                        audio
                    }
                });
                // The speech waits for an effect: its length is silence in the speech mix.
                let samples = if cue.waits() {
                    let samples = clip.as_ref().map_or_else(
                        || (f64::from(cue.seconds) * f64::from(SAMPLE_RATE)) as u64,
                        |audio| audio.frames() as u64,
                    );
                    mix.silence(samples)?;
                    samples
                } else {
                    0
                };
                sounds.push((items.len(), clip));
                items.push(TimelineItem::Sound {
                    start,
                    samples,
                    status: if missing { Status::Missing } else { Status::Ok },
                    cue: Box::new(cue.clone()),
                    gain_db_applied: None,
                    audible: 0,
                });
            }
            Item::Segment(segment) => {
                if let Some(meta) = metas.get(&segment.key) {
                    let (samples, _) = audio::read_wav(&ws.clip(&segment.key))?;
                    let (lead, trail, used): (u64, u64, &[i16]) = if plan.trim {
                        let cut = audio::trimmed(&samples);
                        let (lead, trail) = audio::edges(cut);
                        (lead as u64, trail as u64, cut)
                    } else {
                        (meta.lead, meta.trail, &samples)
                    };
                    mix.clip(used)?;
                    let inner = words::gaps(used, lead as usize, used.len() - trail as usize);
                    let words =
                        words::place(&segment.tokens, used.len() as u64, lead, trail, &inner);
                    let usual_pace = usual.get(&segment.voice).copied();
                    let status = status_of(meta, usual_pace);
                    counts.add(status);
                    items.push(TimelineItem::Segment {
                        start,
                        samples: used.len() as u64,
                        status,
                        segment: Box::new(segment.clone()),
                        lead,
                        trail,
                        check: meta.check.clone(),
                        pace: meta.pace(),
                        pace_off: pace_off(meta, usual_pace),
                        words,
                    });
                } else {
                    // Room for the missing clip, so everything after it keeps a plausible position.
                    let samples =
                        ms_to_samples((segment.text.chars().count() as u32 * 65).max(400));
                    mix.silence(samples)?;
                    counts.add(Status::Missing);
                    items.push(TimelineItem::Segment {
                        start,
                        samples,
                        status: Status::Missing,
                        segment: Box::new(segment.clone()),
                        lead: 0,
                        trail: 0,
                        check: None,
                        pace: None,
                        pace_off: None,
                        words: Vec::new(),
                    });
                }
            }
        }
    }
    let samples = mix.finish(&dir.join("mix.pk"))?;
    if plan.has_sounds() {
        mix_sounds(&dir, samples, &mut items, sounds)?;
    }
    let timeline = timeline(chapter, plan, samples, counts, items);
    write_json(&dir.join("timeline.json"), &timeline)?;
    write_json(&key_file, &key)?;
    Ok(timeline)
}

/// Places the sounds of a chapter at their level against its speech, sets how long each bed
/// lasts in the timeline and writes `full.wav`.
fn mix_sounds(
    dir: &Path,
    total: u64,
    items: &mut [TimelineItem],
    sounds: Vec<(usize, Option<sound::Stereo>)>,
) -> Result<()> {
    let speech_mix = dir.join("mix.wav");
    let speech = soundmix::speech_loudness(&speech_mix)?;
    let spans: Vec<(u64, u64)> = items
        .iter()
        .filter_map(|item| match item {
            TimelineItem::Segment {
                start,
                samples,
                status,
                lead,
                trail,
                ..
            } if *status != Status::Missing => {
                Some((start + lead, (start + samples).saturating_sub(*trail)))
            }
            _ => None,
        })
        .collect();
    // Where each mark sits, to find where a bed ends.
    let marks: Vec<(usize, u64, crate::script::SoundLayer)> = sounds
        .iter()
        .filter_map(|(index, _)| match &items[*index] {
            TimelineItem::Sound { start, cue, .. } => Some((*index, *start, cue.layer)),
            _ => None,
        })
        .collect();
    let mut placed = Vec::new();
    for (index, clip) in sounds {
        let TimelineItem::Sound {
            start,
            samples,
            cue,
            gain_db_applied,
            audible,
            ..
        } = &mut items[index]
        else {
            continue;
        };
        let end = if cue.layer.is_bed() {
            marks
                .iter()
                .find(|(other, at, layer)| *other > index && *layer == cue.layer && *at >= *start)
                .map_or(total, |(_, at, _)| *at)
        } else {
            *start + clip.as_ref().map_or(0, |a| a.frames() as u64)
        };
        if cue.layer.is_bed() && !cue.stop {
            *samples = end.saturating_sub(*start);
        }
        if !cue.stop {
            *audible = end.saturating_sub(*start);
        }
        let Some(mut audio) = clip else { continue };
        let target = speech + soundmix::layer_level(cue.layer) + f64::from(cue.gain_db);
        let level = sound::normalize(&mut audio, target);
        *gain_db_applied = Some(level.gain_db);
        placed.push(Placed {
            layer: cue.layer,
            start: *start,
            end,
            audio,
        });
    }
    soundmix::mixdown(&speech_mix, &dir.join("full.wav"), &spans, &placed)
}

/// Renders a plan into its workspace.
///
/// # Errors
/// Returns an error when nothing can be synthesised at all or a file cannot be
/// written. Single clips that fail are reported as events and stay missing.
pub fn render(
    plan: &Plan,
    ws: &Workspace,
    studio: &mut dyn Synth,
    options: &RenderOptions,
    on_event: &mut dyn FnMut(&Event),
) -> Result<Project> {
    std::fs::create_dir_all(ws.root()).map_err(|e| Error::io(ws.root(), e))?;
    let selected = |chapter: &Chapter| {
        options
            .chapters
            .as_ref()
            .is_none_or(|list| list.contains(&chapter.index))
    };

    // What exists already, and the usual pace of each voice from it.
    let mut metas: BTreeMap<String, ClipMeta> = BTreeMap::new();
    let mut paces: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut todo: Vec<&Segment> = Vec::new();
    for segment in plan
        .chapters
        .iter()
        .filter(|c| selected(c))
        .flat_map(Chapter::segments)
    {
        if metas.contains_key(&segment.key) {
            continue;
        }
        match existing(segment, ws)? {
            Some(mut meta) => {
                // A clip from before there was a second listener gets its
                // second opinion now. The recording is not touched.
                if options.synth
                    && options.verify
                    && let Some(first) = meta.check.take()
                {
                    let asked = first.errors() > 0 && first.other.is_none();
                    let check = second_opinion(segment, first, studio, &ws.clip(&segment.key));
                    let answered = asked && check.other.is_some();
                    meta.check = Some(check);
                    if answered {
                        write_json(&ws.clip_meta(&segment.key), &meta)?;
                    }
                }
                if let Some(pace) = meta.pace() {
                    paces.entry(segment.voice.clone()).or_default().push(pace);
                }
                metas.insert(segment.key.clone(), meta);
            }
            None => {
                if !todo.iter().any(|s| s.key == segment.key) {
                    todo.push(segment);
                }
            }
        }
    }
    if !options.synth {
        todo.clear();
    }
    if let Some(limit) = options.limit {
        todo.truncate(limit);
    }
    // Sounds are made after all speech: the voice worker is gone by then.
    let mut sounds_todo: Vec<&Cue> = Vec::new();
    if options.synth {
        for cue in plan
            .chapters
            .iter()
            .filter(|c| selected(c))
            .flat_map(Chapter::cues)
            .filter(|c| !c.stop)
        {
            if !ws.sound(&cue.key).is_file() && !sounds_todo.iter().any(|c| c.key == cue.key) {
                sounds_todo.push(cue);
            }
        }
    }
    on_event(&Event::Start {
        segments: plan
            .chapters
            .iter()
            .filter(|c| selected(c))
            .map(|c| c.segments().count())
            .sum(),
        to_synthesise: todo.len(),
        chapters: plan.chapters.iter().filter(|c| selected(c)).count(),
        sounds_to_make: sounds_todo.len(),
    });

    let of = todo.len();
    let mut produced = 0;
    let mut failures_in_a_row = 0;
    for (n, segment) in todo.into_iter().enumerate() {
        let usual = paces.get(&segment.voice).and_then(|values| median(values));
        match produce(segment, plan, ws, studio, options, usual) {
            Ok(meta) => {
                produced += 1;
                failures_in_a_row = 0;
                if let Some(pace) = meta.pace() {
                    paces.entry(segment.voice.clone()).or_default().push(pace);
                }
                on_event(&Event::Clip {
                    index: segment.index,
                    done: n + 1,
                    of,
                    seconds: samples_to_seconds(meta.samples),
                    synth_ms: meta.synth_ms,
                    attempts: meta.attempts,
                    status: status_of(&meta, usual),
                    text: segment.text.clone(),
                });
                metas.insert(segment.key.clone(), meta);
            }
            Err(e) => {
                failures_in_a_row += 1;
                // Nothing works at all, or it stopped working: do not grind through the rest.
                if produced == 0 || failures_in_a_row >= 5 {
                    return Err(e);
                }
                on_event(&Event::Failed {
                    index: segment.index,
                    message: e.to_string(),
                });
            }
        }
    }

    let of = sounds_todo.len();
    let mut made = 0;
    let mut failed = 0;
    for (n, cue) in sounds_todo.into_iter().enumerate() {
        match produce_sound(cue, ws, studio) {
            Ok(synth_ms) => {
                made += 1;
                on_event(&Event::Sound {
                    index: cue.index,
                    done: n + 1,
                    of,
                    seconds: f64::from(cue.make_seconds),
                    synth_ms,
                    description: cue.description.clone(),
                });
            }
            Err(e) => {
                failed += 1;
                on_event(&Event::SoundFailed {
                    index: cue.index,
                    message: e.to_string(),
                });
                // The model cannot be had at all: stop asking for every mark. The speech
                // stays rendered; the marks stay missing.
                if made == 0 && failed >= 2 {
                    break;
                }
            }
        }
    }

    let usual: BTreeMap<String, f64> = paces
        .iter()
        .filter_map(|(voice, values)| median(values).map(|m| (voice.clone(), m)))
        .collect();
    let mut chapters = Vec::new();
    let mut totals = Counts::default();
    let mut seconds = 0.0;
    for chapter in &plan.chapters {
        let dir = format!("chapters/{:03}", chapter.index + 1);
        if selected(chapter) {
            let timeline = assemble(chapter, plan, ws, &metas, &usual)?;
            on_event(&Event::Chapter {
                index: chapter.index,
                title: chapter.title.clone(),
                seconds: timeline.seconds,
                mix: ws
                    .chapter_dir(chapter.index)
                    .join("mix.wav")
                    .display()
                    .to_string(),
            });
            chapters.push(ChapterInfo {
                index: chapter.index,
                title: chapter.title.clone(),
                dir,
                samples: timeline.samples,
                seconds: timeline.seconds,
                counts: timeline.counts,
                sound_mix: timeline.sound_mix,
            });
        } else if let Some(previous) = read_chapter_info(ws, chapter, &dir) {
            chapters.push(previous);
        } else {
            let mut counts = Counts::default();
            for _ in chapter.segments() {
                counts.add(Status::Missing);
            }
            for cue in chapter.cues().filter(|c| !c.stop) {
                counts.add_sound(!ws.sound(&cue.key).is_file());
            }
            chapters.push(ChapterInfo {
                index: chapter.index,
                title: chapter.title.clone(),
                dir,
                samples: 0,
                seconds: 0.0,
                counts,
                sound_mix: None,
            });
        }
        let info = chapters.last().expect("just pushed");
        seconds += info.seconds;
        totals.sum(&info.counts);
    }
    let project = Project {
        schema: SCHEMA_VERSION,
        title: plan.title.clone(),
        author: plan.author.clone(),
        cover: plan.cover.clone(),
        narrator: plan.narrator.clone(),
        language: plan.language.clone(),
        seconds,
        counts: totals,
        chapters,
        voices: plan
            .voices
            .values()
            .map(|voice| VoiceInfo {
                key: voice.key.clone(),
                description: voice.describe(),
                library: voice.library.clone(),
            })
            .collect(),
        warnings: plan.warnings.clone(),
    };
    write_json(&ws.root().join("project.json"), &project)?;
    Ok(project)
}

/// Chapter overview from an earlier run, for chapters that were not selected.
fn read_chapter_info(ws: &Workspace, chapter: &Chapter, dir: &str) -> Option<ChapterInfo> {
    #[derive(Deserialize)]
    struct Head {
        samples: u64,
        seconds: f64,
        counts: Counts,
        #[serde(default)]
        sound_mix: Option<String>,
    }
    let text = std::fs::read_to_string(ws.chapter_dir(chapter.index).join("timeline.json")).ok()?;
    let head: Head = serde_json::from_str(&text).ok()?;
    Some(ChapterInfo {
        index: chapter.index,
        title: chapter.title.clone(),
        dir: dir.to_owned(),
        samples: head.samples,
        seconds: head.seconds,
        counts: head.counts,
        sound_mix: head.sound_mix,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Config;
    use crate::script;
    use crate::voice::VoiceBook;

    /// Stand-in for a speech engine in tests: a tone whose length follows the
    /// text, 60 ms per character, with 50 ms of silence at both ends. It can be
    /// told to "say" something else on the first attempts.
    pub(crate) struct Tone {
        pub calls: Vec<String>,
        pub wrong_first: usize,
        /// What the second listener hears in every clip, and how often it was asked.
        pub second: Option<String>,
        pub second_asked: usize,
        heard: BTreeMap<PathBuf, String>,
    }

    impl Tone {
        pub(crate) fn new() -> Self {
            Self {
                calls: Vec::new(),
                wrong_first: 0,
                second: None,
                second_asked: 0,
                heard: BTreeMap::new(),
            }
        }
    }

    impl Synth for Tone {
        fn synth(&mut self, request: &SynthRequest<'_>) -> Result<u64> {
            self.calls.push(request.text.to_owned());
            let said = if self.wrong_first > 0 {
                self.wrong_first -= 1;
                "Etwas ganz anderes".to_owned()
            } else {
                request.text.to_owned()
            };
            let edge = vec![0_i16; 2400];
            let length = request.text.chars().count() * 2880;
            let mut samples = edge.clone();
            samples.extend((0..length).map(|i| ((i as f32 * 0.05).sin() * 9000.0) as i16 + 500));
            samples.extend(edge);
            audio::write_wav(request.out, &samples, SAMPLE_RATE)?;
            self.heard.insert(request.out.to_owned(), said);
            Ok(7)
        }

        fn transcribe(&mut self, wav: &Path, _language: &str) -> Result<Option<String>> {
            Ok(self.heard.get(wav).cloned())
        }

        fn second_opinion(&mut self, _wav: &Path, _language: &str) -> Result<Option<String>> {
            self.second_asked += 1;
            Ok(self.second.clone())
        }

        /// A sound: half of it a tone that is louder on the left, the rest silence.
        fn compose(&mut self, request: &ComposeRequest<'_>) -> Result<Option<u64>> {
            self.calls.push(format!("sound: {}", request.text));
            let frames = (f64::from(request.seconds) * f64::from(SAMPLE_RATE)) as usize;
            let tone = |i: usize, gain: f32| {
                if i < frames / 2 {
                    (i as f32 * 0.03).sin() * gain
                } else {
                    0.0
                }
            };
            let audio = sound::Stereo {
                rate: SAMPLE_RATE,
                left: (0..frames).map(|i| tone(i, 0.4)).collect(),
                right: (0..frames).map(|i| tone(i, 0.2)).collect(),
            };
            sound::write_stereo(request.out, &audio)?;
            Ok(Some(3))
        }
    }

    pub(crate) fn fixture(dir: &Path, source: &str) -> (PathBuf, Plan, Workspace) {
        let voices = dir.join("voices");
        std::fs::create_dir_all(voices.join("yan")).unwrap();
        std::fs::write(voices.join("yan/referenz.wav"), "ref").unwrap();
        std::fs::write(
            voices.join("yan/voice.toml"),
            "ref = \"referenz.wav\"\nref_text = \"Referenz.\"\n",
        )
        .unwrap();
        let path = dir.join("buch.voice.md");
        std::fs::write(&path, source).unwrap();
        let ws = Workspace::for_script(&path);
        let script = script::parse(source).unwrap();
        let config = Config::default();
        let takes = ws.takes().unwrap();
        let mut book = VoiceBook::new(&script.meta.voices, dir, &voices, &config);
        let plan = crate::plan::build(&script, &mut book, Some("yan"), &takes).unwrap();
        (path, plan, ws)
    }

    const SOURCE: &str = "# Eins\n\nErster Satz hier. Zweiter Satz hier. [700ms] Dritter.\n\n# Zwei\n\nErster Satz hier.\n";

    #[test]
    fn renders_resumes_and_reuses_clips() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), SOURCE);
        assert_eq!(ws.root().file_name().unwrap(), "buch.symsound");
        let mut tone = Tone::new();
        let mut events = Vec::new();
        let project = render(&plan, &ws, &mut tone, &RenderOptions::default(), &mut |e| {
            events.push(e.clone())
        })
        .unwrap();
        // "Erster Satz hier." occurs in both chapters and is synthesised once.
        assert_eq!(
            tone.calls,
            [
                "Eins",
                "Erster Satz hier.",
                "Zweiter Satz hier.",
                "Dritter.",
                "Zwei"
            ]
        );
        assert_eq!(project.chapters.len(), 2);
        assert_eq!(project.counts.segments, 6);
        assert_eq!(project.counts.ok, 6);
        assert!(matches!(
            events[0],
            Event::Start {
                segments: 6,
                to_synthesise: 5,
                chapters: 2,
                sounds_to_make: 0
            }
        ));

        // Second run: nothing to do.
        let mut again = Tone::new();
        let project = render(
            &plan,
            &ws,
            &mut again,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert!(again.calls.is_empty());
        assert_eq!(project.counts.ok, 6);

        // The timeline is sample exact: start pause, clip, pause, ...
        let text = std::fs::read_to_string(ws.chapter_dir(0).join("timeline.json")).unwrap();
        let timeline: serde_json::Value = serde_json::from_str(&text).unwrap();
        let items = timeline["items"].as_array().unwrap();
        assert_eq!(items[0]["type"], "pause");
        assert_eq!(items[0]["samples"], 14_400);
        assert_eq!(items[1]["type"], "segment");
        assert_eq!(items[1]["text"], "Eins");
        assert_eq!(items[1]["start"], 14_400);
        assert_eq!(items[1]["samples"], 4 * 2880 + 4800);
        assert_eq!(items[1]["lead"], 2400);
        let explicit = items.iter().find(|i| i["kind"] == "explicit").unwrap();
        assert_eq!(explicit["samples"], 33_600);
        let mut position = 0;
        for item in items {
            assert_eq!(item["start"], position);
            position += item["samples"].as_u64().unwrap();
        }
        assert_eq!(timeline["samples"], position);
        let (mix, _) = audio::read_wav(&ws.chapter_dir(0).join("mix.wav")).unwrap();
        assert_eq!(mix.len() as u64, position);
    }

    #[test]
    fn unused_clips_are_those_the_plan_no_longer_names() {
        let dir = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(dir.path(), "Eins. Zwei.\n");
        let mut tone = Tone::new();
        render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert!(unused_clips(&plan, &ws).unwrap().is_empty());
        let clips = ws.root().join("clips");
        std::fs::write(clips.join("0123abcd.wav"), b"old").unwrap();
        std::fs::write(clips.join("0123abcd.json"), b"{}").unwrap();
        let key = &plan.segments().next().unwrap().key;
        std::fs::write(clips.join(format!("{key}.try1.wav")), b"left over").unwrap();
        let unused = unused_clips(&plan, &ws).unwrap();
        let names: Vec<String> = unused
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "0123abcd.json",
                "0123abcd.wav",
                format!("{key}.try1.wav").as_str()
            ]
        );
    }

    #[test]
    fn a_workspace_with_a_link_anywhere_in_it_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(dir.path(), "Eins. Zwei.\n");
        let mut tone = Tone::new();
        render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        ws.check().unwrap();
        let planted = ws.chapter_dir(0).join("mix.wav.partial");
        std::os::unix::fs::symlink(dir.path().join("elsewhere"), &planted).unwrap();
        let message = ws.check().unwrap_err().to_string();
        assert!(message.contains("mix.wav.partial"), "{message}");
        std::fs::remove_file(&planted).unwrap();
        let linked = dir.path().join("linked.symsound");
        std::os::unix::fs::symlink(ws.root(), &linked).unwrap();
        assert!(Workspace::at(&linked).check().is_err());
        for spelling in ["/", "/."] {
            let mut path = linked.clone().into_os_string();
            path.push(spelling);
            let ws = Workspace::at(Path::new(&path));
            assert_eq!(ws.root(), linked);
            assert!(ws.check().is_err(), "{spelling}");
        }
        for spelling in ["/..", "/chapters/..", "/./chapters/../"] {
            let mut path = linked.clone().into_os_string();
            path.push(spelling);
            let message = Workspace::at(Path::new(&path))
                .check()
                .unwrap_err()
                .to_string();
            assert!(message.contains("`..`"), "{spelling}: {message}");
        }
        let plain = Workspace::at(&ws.root().join("chapters").join(".."));
        assert!(
            plain.check().is_err(),
            "`..` after a plain folder is refused as well"
        );
        assert_eq!(Workspace::at(Path::new("../w/")).root(), Path::new("../w"));
        assert!(Workspace::at(Path::new("../../w")).check().is_ok());
    }

    #[test]
    fn a_wrong_clip_is_retried_and_the_best_attempt_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), "Ein einzelner Satz zum Prüfen.\n");
        let mut tone = Tone::new();
        tone.wrong_first = 1;
        let project = render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(tone.calls.len(), 2);
        assert_eq!(project.counts.ok, 1);
        let key = &plan.segments().next().unwrap().key;
        let meta = ws.read_meta(key).unwrap();
        assert_eq!(meta.attempts, 2);
        assert_eq!(meta.check.unwrap().errors(), 0);
        // No attempt files are left behind.
        let left: Vec<_> = std::fs::read_dir(ws.root().join("clips"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");

        // Always wrong: kept, but marked as broken.
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), "Ein einzelner Satz zum Prüfen.\n");
        let mut tone = Tone::new();
        tone.wrong_first = 9;
        let project = render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(tone.calls.len(), 3);
        assert_eq!(project.counts.bad, 1);
    }

    #[test]
    fn a_second_listener_settles_what_the_first_misheard() {
        const TEXT: &str = "Ein einzelner Satz zum Prüfen.";
        // The first listener is wrong every time, the second hears the text:
        // one attempt is enough, and the clip is fine.
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), TEXT);
        let mut tone = Tone::new();
        tone.wrong_first = 9;
        tone.second = Some(TEXT.to_owned());
        let project = render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(tone.calls.len(), 1);
        assert_eq!(tone.second_asked, 1);
        assert_eq!(project.counts.ok, 1);
        let key = &plan.segments().next().unwrap().key;
        let check = ws.read_meta(key).unwrap().check.unwrap();
        assert_eq!(check.heard, TEXT);
        assert_eq!(check.other.as_deref(), Some("Etwas ganz anderes"));

        // A clip from before there was a second listener is asked about once,
        // on the next render, without being synthesised again.
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), TEXT);
        let mut tone = Tone::new();
        tone.wrong_first = 9;
        let project = render(
            &plan,
            &ws,
            &mut tone,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!((tone.calls.len(), project.counts.bad), (3, 1));
        tone.second = Some(TEXT.to_owned());
        tone.second_asked = 0;
        for _ in 0..2 {
            let project = render(
                &plan,
                &ws,
                &mut tone,
                &RenderOptions::default(),
                &mut |_| {},
            )
            .unwrap();
            assert_eq!((tone.calls.len(), project.counts.ok), (3, 1));
        }
        assert_eq!(tone.second_asked, 1);
        // Laying out asks nobody.
        assert!(findings(&plan, &ws).is_empty());
    }

    #[test]
    fn layout_without_synthesis_marks_missing_clips() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, plan, ws) = fixture(tmp.path(), SOURCE);
        let mut tone = Tone::new();
        let options = RenderOptions {
            synth: false,
            ..RenderOptions::default()
        };
        let project = render(&plan, &ws, &mut tone, &options, &mut |_| {}).unwrap();
        assert!(tone.calls.is_empty());
        assert_eq!(project.counts.missing, 6);
        assert!(ws.chapter_dir(1).join("mix.wav").is_file());

        // Only chapter two, and only one new clip.
        let options = RenderOptions {
            chapters: Some(vec![1]),
            limit: Some(1),
            ..RenderOptions::default()
        };
        let project = render(&plan, &ws, &mut tone, &options, &mut |_| {}).unwrap();
        assert_eq!(tone.calls, ["Zwei"]);
        assert_eq!(project.chapters[1].counts.ok, 1);
        assert_eq!(project.chapters[1].counts.missing, 1);
        assert_eq!(project.chapters[0].counts.missing, 4);
    }

    #[test]
    fn sounds_are_made_after_the_speech_and_mixed_in_stereo() {
        let tmp = tempfile::tempdir().unwrap();
        let source = "# Eins\n\n[music: calm piano {2s}]\n\nErster Satz hier.\n\n[sfx: door creaks {1s}]\n\nZweiter Satz hier.\n";
        let (_, plan, ws) = fixture(tmp.path(), source);
        let mut tone = Tone::new();
        let mut events = Vec::new();
        let project = render(&plan, &ws, &mut tone, &RenderOptions::default(), &mut |e| {
            events.push(e.clone());
        })
        .unwrap();
        assert_eq!(
            tone.calls,
            [
                "Eins",
                "Erster Satz hier.",
                "Zweiter Satz hier.",
                "sound: calm piano",
                "sound: door creaks"
            ]
        );
        assert!(matches!(
            events[0],
            Event::Start {
                sounds_to_make: 2,
                ..
            }
        ));
        assert_eq!(project.counts.sounds, 2);
        assert_eq!(project.counts.sounds_missing, 0);
        assert_eq!(project.chapters[0].sound_mix.as_deref(), Some("full.wav"));

        let text = std::fs::read_to_string(ws.chapter_dir(0).join("timeline.json")).unwrap();
        let timeline: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(timeline["sound_mix"], "full.wav");
        let items = timeline["items"].as_array().unwrap();
        let sounds: Vec<&serde_json::Value> =
            items.iter().filter(|i| i["type"] == "sound").collect();
        assert_eq!(sounds.len(), 2);
        // The bed runs to the end of the chapter; the effect is its clip without the silent half.
        assert_eq!(
            sounds[0]["samples"].as_u64().unwrap(),
            timeline["samples"].as_u64().unwrap() - sounds[0]["start"].as_u64().unwrap()
        );
        let effect = sounds[1]["samples"].as_u64().unwrap();
        assert!(effect > 24_000 && effect < 30_000, "{effect}");
        assert_eq!(sounds[0]["audible"], sounds[0]["samples"]);
        assert_eq!(sounds[1]["audible"].as_u64().unwrap(), effect);
        // The speech mix keeps its positions: items without a bed add up to its length.
        let mut position = 0;
        for item in items {
            assert_eq!(item["start"], position);
            if !(item["type"] == "sound" && item["layer"] == "music") {
                position += item["samples"].as_u64().unwrap();
            }
        }
        let (mix, _) = audio::read_wav(&ws.chapter_dir(0).join("mix.wav")).unwrap();
        assert_eq!(mix.len() as u64, position);
        let full = sound::read_stereo(&ws.chapter_dir(0).join("full.wav")).unwrap();
        assert_eq!(full.frames() as u64, position);
        // The effect is in the stereo mix, louder on the left as it was made.
        let at = sounds[1]["start"].as_u64().unwrap() as usize + 2000;
        let (l, r): (f32, f32) = (
            full.left[at..at + 400].iter().map(|v| v.abs()).sum(),
            full.right[at..at + 400].iter().map(|v| v.abs()).sum(),
        );
        assert!(l > r * 1.5, "{l} {r}");

        // Nothing new the second time; a changed sound is the only new clip.
        let mut again = Tone::new();
        render(
            &plan,
            &ws,
            &mut again,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert!(again.calls.is_empty());
        let (_, changed, _) = fixture(tmp.path(), &source.replace("door creaks", "door slams"));
        let mut third = Tone::new();
        render(
            &changed,
            &ws,
            &mut third,
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(third.calls, ["sound: door slams"]);
        assert_eq!(unused_sounds(&changed, &ws).unwrap().len(), 1);
    }

    #[test]
    fn a_chapter_whose_audio_is_unchanged_is_not_mixed_again() {
        let tmp = tempfile::tempdir().unwrap();
        let source = "# Eins\n\n[music: calm piano {2s}]\n\nErster Satz hier.\n\n[sfx: door creaks {1s}]\n\nZweiter Satz hier.\n\n# Zwei\n\nDritter Satz hier.\n";
        let (_, plan, ws) = fixture(tmp.path(), source);
        render(
            &plan,
            &ws,
            &mut Tone::new(),
            &RenderOptions::default(),
            &mut |_| {},
        )
        .unwrap();
        let layout = RenderOptions {
            synth: false,
            ..RenderOptions::default()
        };
        let files = ["mix.wav", "mix.pk", "full.wav", "timeline.json"];
        let read = |chapter: usize| -> Vec<(Vec<u8>, std::time::SystemTime)> {
            files
                .iter()
                .map(|name| {
                    let path = ws.chapter_dir(chapter).join(name);
                    let changed = std::fs::metadata(&path).unwrap().modified().unwrap();
                    (std::fs::read(&path).unwrap(), changed)
                })
                .collect()
        };
        let before = [read(0), read(1)];

        // Laid out again with nothing changed: the same timeline, and the mixes stay the files
        // they were.
        render(&plan, &ws, &mut Tone::new(), &layout, &mut |_| {}).unwrap();
        let after = [read(0), read(1)];
        for chapter in 0..2 {
            for (name, (old, new)) in files
                .iter()
                .zip(before[chapter].iter().zip(&after[chapter]))
            {
                assert_eq!(old.0, new.0, "chapter {chapter} {name}");
                if *name != "timeline.json" {
                    assert_eq!(old.1, new.1, "chapter {chapter} {name} was written again");
                }
            }
        }

        // A clip that changes on disk mixes its chapter again, and only that one.
        let key = &plan.chapters[0].segments().nth(1).unwrap().key;
        let edge = vec![0_i16; 2400];
        let mut shorter = edge.clone();
        shorter.extend((0..9600).map(|i| ((i as f32 * 0.05).sin() * 9000.0) as i16 + 500));
        shorter.extend(edge);
        audio::write_wav(&ws.clip(key), &shorter, SAMPLE_RATE).unwrap();
        render(&plan, &ws, &mut Tone::new(), &layout, &mut |_| {}).unwrap();
        let changed = [read(0), read(1)];
        assert_ne!(changed[0][0].0, after[0][0].0, "mix.wav of chapter one");
        assert_ne!(changed[0][0].1, after[0][0].1);
        assert_eq!(
            changed[1][0].1, after[1][0].1,
            "chapter two was mixed again"
        );
        let (mix, _) = audio::read_wav(&ws.chapter_dir(0).join("mix.wav")).unwrap();
        let text = std::fs::read_to_string(ws.chapter_dir(0).join("timeline.json")).unwrap();
        let timeline: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(timeline["samples"], mix.len() as u64);

        // A mix that is gone is made again.
        std::fs::remove_file(ws.chapter_dir(1).join("full.wav")).unwrap();
        render(&plan, &ws, &mut Tone::new(), &layout, &mut |_| {}).unwrap();
        assert_eq!(
            std::fs::read(ws.chapter_dir(1).join("full.wav")).unwrap(),
            after[1][2].0
        );

        // Text added in chapter one moves every word after it in the script, but chapter two
        // sounds the same and keeps its mixes; its timeline points at the new places.
        let before = read(1);
        let (_, moved, _) = fixture(
            tmp.path(),
            &source.replace("Erster Satz", "Ganz erster Satz"),
        );
        render(&moved, &ws, &mut Tone::new(), &layout, &mut |_| {}).unwrap();
        let now = read(1);
        for (name, (old, new)) in files.iter().zip(before.iter().zip(&now)).take(3) {
            assert_eq!(old.1, new.1, "chapter two {name} was written again");
        }
        let text = std::fs::read_to_string(ws.chapter_dir(1).join("timeline.json")).unwrap();
        let timeline: serde_json::Value = serde_json::from_str(&text).unwrap();
        let word = moved.chapters[1].segments().last().unwrap().tokens[0]
            .word
            .unwrap();
        let segment = timeline["items"]
            .as_array()
            .unwrap()
            .iter()
            .rfind(|i| i["type"] == "segment");
        assert_eq!(segment.unwrap()["tokens"][0]["word"]["start"], word.start);
    }

    #[test]
    fn a_layout_without_sound_clips_counts_them_missing() {
        let tmp = tempfile::tempdir().unwrap();
        let source = "Ein Satz.\n\n[sfx: door creaks {2s}]\n";
        let (_, plan, ws) = fixture(tmp.path(), source);
        let mut tone = Tone::new();
        let options = RenderOptions {
            synth: false,
            ..RenderOptions::default()
        };
        let project = render(&plan, &ws, &mut tone, &options, &mut |_| {}).unwrap();
        assert_eq!(project.counts.sounds_missing, 1);
        assert!(tone.calls.is_empty());
    }
}
