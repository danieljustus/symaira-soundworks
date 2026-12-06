//! Lists of sounds: every sound of a game or a series in one file, made into a folder.
//!
//! ```markdown
//! ---
//! lufs: -16
//! format: wav
//! ---
//! # Burgdonner
//!
//! - cannon: medieval cannon fires, heavy boom, stone wall crumbles {5s}
//! - door: heavy wooden castle door creaks open slowly {4s, takes 3}
//! - siege.m4a: epic medieval orchestral battle music, war drums {music, 60s, loop}
//! ```
//!
//! Every entry is a line `- name: description {settings}`; everything else is notes. The
//! clips of the model are kept next to the list (`<list>.symsound/sounds/`), named by a hash
//! of what decides their sound, so only new or changed entries are made again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::engine::ComposeRequest;
use crate::render::Workspace;
use crate::script::{Warning, parse_duration, split_front_matter};
use crate::sound::{self, Kind, Stereo};
use crate::synth::Synth;
use crate::{Error, Result};

pub const MANIFEST: &str = "manifest.json";

/// One line of a list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Entry {
    /// File name without the ending.
    pub name: String,
    /// `wav`, `m4a` or `mp3`.
    pub format: String,
    pub kind: Kind,
    pub description: String,
    pub seconds: f32,
    #[serde(rename = "loop")]
    pub looped: bool,
    /// Make this many versions (`name-1`, `name-2`, …).
    pub takes: u32,
    /// Keep only this version, as `name`.
    pub take: Option<u32>,
    pub seed: Option<u64>,
    pub gain_db: f32,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct List {
    pub lufs: f64,
    pub out: Option<PathBuf>,
    pub entries: Vec<Entry>,
    pub warnings: Vec<Warning>,
}

fn front_value(yaml: &str, key: &str) -> Option<String> {
    yaml.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_owned())
    })
}

/// Validates a sound list's `out:` front-matter path: must stay relative to the list folder.
fn check_out_dir(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\\') || raw.chars().any(char::is_control) {
        return Err(Error::FrontMatter(format!(
            "out '{raw}' must be a relative folder inside the list directory"
        )));
    }
    let path = PathBuf::from(raw);
    if path.is_absolute()
        || !path.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err(Error::FrontMatter(format!(
            "out '{raw}' must stay inside the list directory (no absolute path or '..')"
        )));
    }
    Ok(path)
}

/// True when `name` is a single plain file name inside the output folder, never the manifest.
fn is_plain_output_file(name: &str) -> bool {
    if name.is_empty()
        || name == MANIFEST
        || name.starts_with('.')
        || name.contains(['/', '\\'])
        || name.contains("..")
        || name.chars().any(char::is_control)
    {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

/// Reads a list. `kind` is what an entry is when it does not say (`sfx --list`, `music --list`).
///
/// # Errors
/// Returns an error for two entries with the same file name or a bad head.
pub fn parse(source: &str, kind: Kind) -> Result<List> {
    let (yaml, body) = split_front_matter(source);
    let head = yaml.unwrap_or("");
    let lufs = match front_value(head, "lufs") {
        Some(v) => v
            .parse::<f64>()
            .ok()
            .filter(|l| (-40.0..=-6.0).contains(l))
            .ok_or_else(|| Error::FrontMatter(format!("lufs '{v}' is not between -40 and -6")))?,
        None => -16.0,
    };
    let format = front_value(head, "format").unwrap_or_else(|| "wav".to_owned());
    if !["wav", "m4a", "mp3"].contains(&format.as_str()) {
        return Err(Error::FrontMatter(format!(
            "format '{format}' is not wav, m4a or mp3"
        )));
    }
    let out = match front_value(head, "out") {
        Some(v) => Some(check_out_dir(&v)?),
        None => None,
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut warnings = Vec::new();
    let first_line = source[..body].lines().count();
    for (n, line) in source[body..].lines().enumerate() {
        let line_no = first_line + n + 1;
        let Some(rest) = line
            .trim()
            .strip_prefix("- ")
            .or_else(|| line.trim().strip_prefix("* "))
        else {
            continue;
        };
        let mut warn = |message: String| {
            warnings.push(Warning {
                line: line_no,
                message,
            })
        };
        let Some((name, rest)) = rest.split_once(':') else {
            warn("an entry is `- name: description`; this line is left out".to_owned());
            continue;
        };
        let name = name.trim();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if ["wav", "m4a", "mp3"].contains(&ext.to_lowercase().as_str()) => {
                (stem, ext.to_lowercase())
            }
            _ => (name, format.clone()),
        };
        if stem.is_empty()
            || stem.starts_with('.')
            || stem.contains("..")
            || !stem
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            warn(format!(
                "'{name}' is not a file name (letters, digits, - _ .); left out"
            ));
            continue;
        }
        let mut description = rest.trim().to_owned();
        let mut settings = String::new();
        if description.ends_with('}')
            && let Some(open) = description.rfind('{')
        {
            settings = description[open + 1..description.len() - 1].to_owned();
            description = description[..open].trim_end().to_owned();
        }
        if description.is_empty() {
            warn(format!("'{name}' has no description; left out"));
            continue;
        }
        let mut entry = Entry {
            name: stem.to_owned(),
            format: ext,
            kind,
            description,
            seconds: 0.0,
            looped: false,
            takes: 1,
            take: None,
            seed: None,
            gain_db: 0.0,
            line: line_no,
        };
        let mut seconds = None;
        let mut bad = None;
        for item in settings.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let lower = item.to_lowercase();
            let compact = lower.replace(' ', "");
            match compact.as_str() {
                "music" => entry.kind = Kind::Music,
                "sfx" => entry.kind = Kind::Sfx,
                "loop" => entry.looped = true,
                _ if compact.ends_with("db") => match compact.trim_end_matches("db").parse::<f32>()
                {
                    Ok(gain) if (-40.0..=20.0).contains(&gain) => entry.gain_db = gain,
                    _ => bad = Some(item.to_owned()),
                },
                _ if compact.starts_with("takes") => match compact[5..].parse::<u32>() {
                    Ok(takes) if (1..=8).contains(&takes) => entry.takes = takes,
                    _ => bad = Some(item.to_owned()),
                },
                _ if compact.starts_with("take") => match compact[4..].parse::<u32>() {
                    Ok(take) if (1..=99).contains(&take) => entry.take = Some(take),
                    _ => bad = Some(item.to_owned()),
                },
                _ if compact.starts_with("seed") => match compact[4..].parse::<u64>() {
                    Ok(seed) => entry.seed = Some(seed),
                    _ => bad = Some(item.to_owned()),
                },
                _ => match parse_duration(item) {
                    Some(ms) if (500..=380_000).contains(&ms) => seconds = Some(ms as f32 / 1000.0),
                    _ => bad = Some(item.to_owned()),
                },
            }
        }
        if let Some(item) = bad {
            warn(format!(
                "'{name}': unknown setting '{item}' (a length, music, sfx, loop, takes 3, take 2, seed 7, -6dB); left out"
            ));
            continue;
        }
        if entry.take.is_some() && entry.takes > 1 {
            warn(format!("'{name}': take and takes together; take wins"));
            entry.takes = 1;
        }
        entry.seconds = seconds.unwrap_or(match entry.kind {
            Kind::Sfx => 5.0,
            Kind::Music => 30.0,
        });
        if entries
            .iter()
            .any(|e| e.name == entry.name && e.format == entry.format)
        {
            return Err(Error::Other(format!(
                "line {line_no}: '{}.{}' is in the list twice",
                entry.name, entry.format
            )));
        }
        entries.push(entry);
    }
    Ok(List {
        lufs,
        out,
        entries,
        warnings,
    })
}

/// One file the list makes.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Made {
    pub name: String,
    pub take: u32,
    /// Relative to the output folder.
    pub file: String,
    pub kind: Kind,
    pub description: String,
    pub seconds: f64,
    #[serde(rename = "loop")]
    pub looped: bool,
    pub seed: u64,
    pub lufs: Option<f64>,
    pub peak_dbfs: f64,
    /// Clip of the model it was made from.
    pub key: String,
    /// Everything that decides the file beyond the clip; the same value means the same file.
    pub post: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub list: String,
    pub files: Vec<Made>,
}

/// What happened to one file.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum ListEvent {
    Start {
        files: usize,
        to_make: usize,
    },
    /// A clip of the model was made.
    Made {
        file: String,
        done: usize,
        of: usize,
        synth_ms: u64,
    },
    Failed {
        file: String,
        message: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub out: PathBuf,
    pub manifest: PathBuf,
    pub files: Vec<Made>,
    /// Files of an earlier run that the list no longer has.
    pub stale: Vec<PathBuf>,
    /// Clips of the model nothing uses any more.
    pub unused_clips: Vec<PathBuf>,
    pub failed: usize,
    pub warnings: Vec<Warning>,
}

impl sound::Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Sfx => "sfx",
            Self::Music => "music",
        }
    }
}

struct Job {
    entry: usize,
    take: u32,
    seed: u64,
    make_seconds: f32,
    key: String,
    file: String,
}

fn jobs(list: &List) -> Vec<Job> {
    let mut jobs = Vec::new();
    for (index, entry) in list.entries.iter().enumerate() {
        let fade = if entry.looped {
            sound::loop_fade(entry.seconds)
        } else {
            0.0
        };
        let make_seconds = entry.seconds + fade;
        let base = entry
            .seed
            .unwrap_or_else(|| sound::default_seed(&entry.description));
        let takes: Vec<u32> = entry
            .take
            .map_or_else(|| (1..=entry.takes).collect(), |t| vec![t]);
        for take in takes {
            let seed = base.wrapping_add(u64::from(take - 1));
            let file = if entry.takes > 1 {
                format!("{}-{take}.{}", entry.name, entry.format)
            } else {
                format!("{}.{}", entry.name, entry.format)
            };
            jobs.push(Job {
                entry: index,
                take,
                seed,
                make_seconds,
                key: sound::clip_key(&entry.description, make_seconds, seed),
                file,
            });
        }
    }
    jobs
}

/// The finished file from a clip: cut or looped, at its loudness.
fn finish(clip: &Stereo, entry: &Entry, lufs: f64) -> (Stereo, Option<sound::Level>) {
    let frames = (f64::from(entry.seconds) * f64::from(clip.rate)).round() as usize;
    let mut audio = if entry.looped {
        sound::make_loop(clip, frames)
    } else {
        let mut audio = clip.clone();
        audio.left.truncate(frames);
        audio.right.truncate(frames);
        audio
    };
    let level = sound::normalize(&mut audio, lufs + f64::from(entry.gain_db));
    (audio, Some(level))
}

/// Makes what a list asks for into `out`, keeping what is already made.
///
/// # Errors
/// Returns an error when a folder or file cannot be written, or when not a single clip could
/// be made.
pub fn render(
    list_path: &Path,
    list: &List,
    out: &Path,
    prune: bool,
    studio: &mut dyn Synth,
    on_event: &mut dyn FnMut(&ListEvent),
) -> Result<Outcome> {
    let ws = Workspace::for_script(list_path);
    let store = ws.root().join("sounds");
    std::fs::create_dir_all(&store).map_err(|e| Error::io(&store, e))?;
    std::fs::create_dir_all(out).map_err(|e| Error::io(out, e))?;
    let manifest_path = out.join(MANIFEST);
    let previous: Manifest = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut jobs = jobs(list);
    let clip = |key: &str| store.join(format!("{key}.wav"));
    // The model loads once per length, so equal lengths go together.
    jobs.sort_by(|a, b| {
        a.make_seconds
            .total_cmp(&b.make_seconds)
            .then(a.entry.cmp(&b.entry))
    });
    let mut to_make: Vec<&Job> = Vec::new();
    for job in &jobs {
        if !clip(&job.key).is_file() && !to_make.iter().any(|j| j.key == job.key) {
            to_make.push(job);
        }
    }
    on_event(&ListEvent::Start {
        files: jobs.len(),
        to_make: to_make.len(),
    });
    let of = to_make.len();
    let mut failed = 0;
    let mut made_any = false;
    for (n, job) in to_make.into_iter().enumerate() {
        let entry = &list.entries[job.entry];
        let raw = store.join(format!("{}.raw.wav", job.key));
        let result = studio
            .compose(&ComposeRequest {
                text: &entry.description,
                seconds: job.make_seconds,
                steps: sound::STEPS,
                cfg: sound::CFG,
                seed: job.seed,
                out: &raw,
            })
            .and_then(|ms| {
                ms.ok_or_else(|| Error::Other("this backend cannot make sounds".to_owned()))
            })
            .and_then(|ms| {
                std::fs::rename(&raw, clip(&job.key)).map_err(|e| Error::io(&raw, e))?;
                Ok(ms)
            });
        match result {
            Ok(synth_ms) => {
                made_any = true;
                on_event(&ListEvent::Made {
                    file: job.file.clone(),
                    done: n + 1,
                    of,
                    synth_ms,
                });
            }
            Err(e) => {
                let _ = std::fs::remove_file(&raw);
                failed += 1;
                on_event(&ListEvent::Failed {
                    file: job.file.clone(),
                    message: e.to_string(),
                });
                if !made_any && failed >= 2 {
                    return Err(e);
                }
            }
        }
    }
    let mut files = Vec::new();
    for job in &jobs {
        let entry = &list.entries[job.entry];
        let path = clip(&job.key);
        if !path.is_file() {
            continue;
        }
        // Cached files from the old peak-only normaliser would keep their quiet level.
        let post = format!(
            "limiter1|{}|{}|{}|{:.2}|{:.2}|{}",
            job.key, entry.seconds, entry.looped, list.lufs, entry.gain_db, job.file
        );
        let target = out.join(&job.file);
        if let Some(old) = previous
            .files
            .iter()
            .find(|m| m.file == job.file && m.post == post)
            && target.is_file()
        {
            files.push(old.clone());
            continue;
        }
        let (audio, level) = finish(&sound::read_stereo(&path)?, entry, list.lufs);
        sound::write(&audio, &target)?;
        files.push(Made {
            name: entry.name.clone(),
            take: job.take,
            file: job.file.clone(),
            kind: entry.kind,
            description: entry.description.clone(),
            seconds: audio.seconds(),
            looped: entry.looped,
            seed: job.seed,
            lufs: level.and_then(|l| l.lufs),
            peak_dbfs: level.map_or_else(|| audio.peak_dbfs(), |l| l.peak_dbfs),
            key: job.key.clone(),
            post,
        });
    }
    files.sort_by(|a, b| a.file.cmp(&b.file));
    let current: BTreeSet<&str> = files.iter().map(|m| m.file.as_str()).collect();
    let stale: Vec<PathBuf> = previous
        .files
        .iter()
        .filter(|m| !current.contains(m.file.as_str()) && is_plain_output_file(&m.file))
        .map(|m| out.join(&m.file))
        .filter(|p| std::fs::symlink_metadata(p).is_ok_and(|meta| meta.file_type().is_file()))
        .collect();
    let used: BTreeSet<String> = jobs.iter().map(|j| format!("{}.wav", j.key)).collect();
    let mut unused_clips: Vec<PathBuf> = std::fs::read_dir(&store)
        .map_err(|e| Error::io(&store, e))?
        .filter_map(std::result::Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| !used.contains(n))
                && std::fs::symlink_metadata(p).is_ok_and(|meta| meta.file_type().is_file())
        })
        .collect();
    unused_clips.sort();
    if prune {
        for path in stale.iter().chain(&unused_clips) {
            std::fs::remove_file(path).map_err(|e| Error::io(path, e))?;
        }
    }
    let manifest = Manifest {
        schema: 1,
        list: std::path::absolute(list_path)
            .unwrap_or_else(|_| list_path.to_owned())
            .display()
            .to_string(),
        files: files.clone(),
    };
    let text = serde_json::to_string_pretty(&manifest).map_err(|e| Error::Other(e.to_string()))?;
    let partial = manifest_path.with_extension("json.partial");
    std::fs::write(&partial, text + "\n").map_err(|e| Error::io(&partial, e))?;
    std::fs::rename(&partial, &manifest_path).map_err(|e| Error::io(&manifest_path, e))?;
    Ok(Outcome {
        out: out.to_owned(),
        manifest: manifest_path,
        files,
        stale,
        unused_clips,
        failed,
        warnings: list.warnings.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SAMPLE_RATE;

    struct Maker {
        calls: Vec<(String, f32)>,
    }

    impl Synth for Maker {
        fn synth(&mut self, _request: &crate::synth::SynthRequest<'_>) -> Result<u64> {
            Err(Error::Other("no speech here".to_owned()))
        }

        fn compose(&mut self, request: &ComposeRequest<'_>) -> Result<Option<u64>> {
            self.calls.push((request.text.to_owned(), request.seconds));
            let frames = (f64::from(request.seconds) * f64::from(SAMPLE_RATE)) as usize;
            let wave: Vec<f32> = (0..frames).map(|i| (i as f32 * 0.02).sin() * 0.1).collect();
            sound::write_stereo(
                request.out,
                &Stereo {
                    rate: SAMPLE_RATE,
                    left: wave.clone(),
                    right: wave,
                },
            )?;
            Ok(Some(5))
        }
    }

    const LIST: &str = "---\nlufs: -18\n---\n# Burgdonner\n\nNotes are fine here.\n\n- cannon: medieval cannon fires {2s}\n- door: heavy door creaks {1s, takes 2}\n- theme.wav: battle music {music, 3s, loop, -3dB}\n- broken {2s}\n";

    #[test]
    fn entries_and_their_settings() {
        let list = parse(LIST, Kind::Sfx).unwrap();
        assert_eq!(list.lufs, -18.0);
        let names: Vec<&str> = list.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["cannon", "door", "theme"]);
        assert_eq!(list.entries[1].takes, 2);
        assert_eq!(list.entries[2].kind, Kind::Music);
        assert!(list.entries[2].looped);
        assert_eq!(list.entries[2].gain_db, -3.0);
        assert_eq!(list.warnings.len(), 1);
        assert_eq!(list.warnings[0].line, 11);
        assert!(parse("- a: x\n- a: y\n", Kind::Sfx).is_err());
        assert_eq!(
            parse("- a: x\n", Kind::Music).unwrap().entries[0].seconds,
            30.0
        );
    }

    #[test]
    fn a_list_becomes_a_folder_and_only_changes_are_made_again() {
        let dir = tempfile::tempdir().unwrap();
        let list_path = dir.path().join("burg.sounds.md");
        std::fs::write(&list_path, LIST).unwrap();
        let out = dir.path().join("sounds");
        let list = parse(LIST, Kind::Sfx).unwrap();
        let mut maker = Maker { calls: Vec::new() };
        let outcome = render(&list_path, &list, &out, false, &mut maker, &mut |_| {}).unwrap();
        let files: Vec<&str> = outcome.files.iter().map(|m| m.file.as_str()).collect();
        assert_eq!(
            files,
            ["cannon.wav", "door-1.wav", "door-2.wav", "theme.wav"]
        );
        assert_eq!(maker.calls.len(), 4);
        // Equal lengths together, shortest first.
        assert_eq!(maker.calls[0].1, 1.0);
        for made in &outcome.files {
            assert!(out.join(&made.file).is_file());
        }
        let theme = outcome.files.iter().find(|m| m.name == "theme").unwrap();
        assert!((theme.seconds - 3.0).abs() < 0.01);
        assert!((theme.lufs.unwrap() + 21.0).abs() < 0.1, "{:?}", theme.lufs);
        let manifest: Manifest =
            serde_json::from_str(&std::fs::read_to_string(out.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest.files.len(), 4);

        // Same list: nothing to make. One changed entry: one clip; the dropped file is stale.
        let mut again = Maker { calls: Vec::new() };
        render(&list_path, &list, &out, false, &mut again, &mut |_| {}).unwrap();
        assert!(again.calls.is_empty());
        let changed = LIST
            .replace("medieval cannon fires", "small cannon fires")
            .replace("takes 2", "take 2");
        let list = parse(&changed, Kind::Sfx).unwrap();
        let mut third = Maker { calls: Vec::new() };
        let outcome = render(&list_path, &list, &out, true, &mut third, &mut |_| {}).unwrap();
        assert_eq!(third.calls, [("small cannon fires".to_owned(), 2.0)]);
        assert_eq!(outcome.stale.len(), 2);
        assert!(!out.join("door-1.wav").exists());
        assert!(out.join("door.wav").is_file());
        assert_eq!(outcome.unused_clips.len(), 2);
    }

    #[test]
    fn crafted_list_and_manifest_cannot_escape_output_folder() {
        // Untrusted front matter `out:` must stay inside the list folder.
        assert!(parse("---\nout: /tmp/escape\n---\n- a: boom\n", Kind::Sfx).is_err());
        assert!(parse("---\nout: ../escape\n---\n- a: boom\n", Kind::Sfx).is_err());
        assert!(parse("---\nout: sub/../../escape\n---\n- a: boom\n", Kind::Sfx).is_err());
        assert_eq!(
            parse("---\nout: assets/sfx\n---\n- a: boom\n", Kind::Sfx)
                .unwrap()
                .out,
            Some(PathBuf::from("assets/sfx"))
        );

        // Hidden dotfiles and dot-segments in entry names are ignored with a warning.
        let hidden = parse(
            "- .env: secret\n- ..: parent\n- good: bell {1s}\n",
            Kind::Sfx,
        )
        .unwrap();
        let names: Vec<&str> = hidden.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["good"]);
        assert_eq!(hidden.warnings.len(), 2);

        // A tampered manifest.json must never cause --prune to delete files outside `out`.
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "keep me").unwrap();
        let out = dir.path().join("sounds");
        std::fs::create_dir_all(&out).unwrap();
        let tampered = serde_json::json!({
            "schema": 1,
            "list": "evil.sounds.md",
            "files": [
                {
                    "name": "rel",
                    "take": 1,
                    "file": "../victim.txt",
                    "kind": "sfx",
                    "description": "x",
                    "seconds": 1.0,
                    "loop": false,
                    "seed": 1,
                    "lufs": -16.0,
                    "peak_dbfs": -1.0,
                    "key": "k1",
                    "post": "p1"
                },
                {
                    "name": "abs",
                    "take": 1,
                    "file": victim.display().to_string(),
                    "kind": "sfx",
                    "description": "y",
                    "seconds": 1.0,
                    "loop": false,
                    "seed": 2,
                    "lufs": -16.0,
                    "peak_dbfs": -1.0,
                    "key": "k2",
                    "post": "p2"
                }
            ]
        });
        std::fs::write(out.join(MANIFEST), tampered.to_string()).unwrap();

        let list_path = dir.path().join("ok.sounds.md");
        let list = parse("- bell: small brass bell {1s}\n", Kind::Sfx).unwrap();
        let mut maker = Maker { calls: Vec::new() };
        let outcome = render(&list_path, &list, &out, true, &mut maker, &mut |_| {}).unwrap();
        assert!(victim.is_file(), "victim outside output folder was deleted");
        assert!(
            outcome.stale.is_empty(),
            "unexpected stale paths: {:?}",
            outcome.stale
        );
    }
}
