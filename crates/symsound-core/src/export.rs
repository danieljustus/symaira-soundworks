//! Export of rendered chapters: one file with chapter marks, or one per chapter.
//!
//! Encoding is left to FFmpeg as a separate program (chapters, tags, loudness).
//! Without FFmpeg the system encoder still writes M4A, only without chapters.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::json;

use crate::audio;
use crate::render::{Project, Workspace};
use crate::{Error, Result, SAMPLE_RATE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// AAC in MP4. `.m4b` is the same data, named so that players treat it as a book.
    M4a,
    M4b,
    Mp3,
    Wav,
}

impl Format {
    #[must_use]
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_lowercase().as_str() {
            "m4a" => Some(Self::M4a),
            "m4b" => Some(Self::M4b),
            "mp3" => Some(Self::Mp3),
            "wav" => Some(Self::Wav),
            _ => None,
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::M4a => "m4a",
            Self::M4b => "m4b",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
        }
    }
}

/// True peak ceiling with a loudness target, in dBTP.
pub const DEFAULT_PEAK: f32 = -1.5;

/// What ACX (Audible) asks of a file: MP3 at 192 kbit/s or more, 44.1 kHz, peaks at or
/// below -3 dB, an RMS level between -23 and -18 dB. -20 LUFS with a ceiling of -3.5 dBTP
/// meets the levels for narration; room tone and file lengths are up to the script.
pub const ACX: ExportOptions = ExportOptions {
    format: Format::Mp3,
    bitrate: 192,
    split: true,
    lufs: Some(-20.0),
    peak: -3.5,
    sample_rate: Some(44_100),
    chapters: None,
    cover: None,
    narrator: None,
};

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub format: Format,
    /// Bit rate in kbit/s for AAC and MP3. Speech is mono.
    pub bitrate: u32,
    /// One file per chapter instead of one file with chapter marks.
    pub split: bool,
    /// Integrated loudness target in LUFS, e.g. -16 for podcasts. Needs FFmpeg.
    pub lufs: Option<f32>,
    /// Highest true peak in dBTP when a loudness target is set.
    pub peak: f32,
    /// Sample rate of the file, when it should differ from the 48 kHz of the mix. Needs FFmpeg.
    pub sample_rate: Option<u32>,
    /// Chapters to include (zero based). `None`: all.
    pub chapters: Option<Vec<usize>>,
    /// Cover image, resolved by the caller relative to the script. Embedded in M4B, M4A
    /// and MP3 when FFmpeg is used; it does not affect any clip.
    pub cover: Option<PathBuf>,
    /// Narrator written as album artist and composer in M4B, M4A and MP3.
    pub narrator: Option<String>,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: Format::M4a,
            bitrate: 96,
            split: false,
            lufs: None,
            peak: DEFAULT_PEAK,
            sample_rate: None,
            chapters: None,
            cover: None,
            narrator: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Exported {
    pub files: Vec<PathBuf>,
    /// Podcast chapters file, written next to a single output with several chapters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chapters_json: Option<PathBuf>,
    pub seconds: f64,
    /// Remarks such as "written without chapter marks".
    pub notes: Vec<String>,
}

struct Part {
    title: String,
    mix: PathBuf,
    samples: u64,
    number: usize,
}

/// Channels of the chapter mixes: 1 for speech alone, 2 with sounds. All parts must agree.
fn channels(parts: &[Part]) -> Result<u16> {
    let mut found = None;
    for part in parts {
        let spec = hound::WavReader::open(&part.mix)
            .map_err(|e| Error::Audio {
                path: part.mix.clone(),
                message: e.to_string(),
            })?
            .spec();
        match found {
            None => found = Some(spec.channels),
            Some(c) if c != spec.channels => {
                return Err(Error::Other(
                    "some chapters are mixed with sounds and some are not; render all chapters again"
                        .to_owned(),
                ));
            }
            Some(_) => {}
        }
    }
    Ok(found.unwrap_or(1))
}

fn ffmpeg_has(encoder: &str) -> bool {
    audio::run("ffmpeg", &["-hide_banner".as_ref(), "-encoders".as_ref()]).is_ok_and(|out| {
        String::from_utf8_lossy(&out)
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(encoder))
    })
}

/// Why a cover cannot be embedded, or `None` when it is a readable image.
///
/// The same check serves `symsound check` and the start of `export`, so a bad path is
/// reported before an encoder runs. The signatures cover what FFmpeg reads as still images.
#[must_use]
pub fn cover_problem(path: &Path) -> Option<String> {
    if !path.is_file() {
        return Some(format!("cover '{}' is missing", path.display()));
    }
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) => {
            return Some(format!("cover '{}' cannot be read: {e}", path.display()));
        }
    };
    let mut head = [0_u8; 12];
    let read = match file.read(&mut head) {
        Ok(read) => read,
        Err(e) => {
            return Some(format!("cover '{}' cannot be read: {e}", path.display()));
        }
    };
    let image = head.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'])
        || head.starts_with(&[0xff, 0xd8, 0xff])
        || head.starts_with(b"GIF87a")
        || head.starts_with(b"GIF89a")
        || (read >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP")
        || head.starts_with(b"BM")
        || head.starts_with(&[0x49, 0x49, 0x2a, 0x00])
        || head.starts_with(&[0x4d, 0x4d, 0x00, 0x2a]);
    if image {
        None
    } else {
        Some(format!(
            "cover '{}' is not an image (PNG, JPEG, GIF, WebP, BMP or TIFF expected)",
            path.display()
        ))
    }
}

/// Value for an FFMETADATA file: `=`, `;`, `#`, `\` and line breaks are escaped.
fn meta_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '=' | ';' | '#' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Line for an ffconcat list. Single quotes end the quoting, so they are spliced.
fn concat_line(path: &Path) -> String {
    format!(
        "file '{}'\n",
        path.display().to_string().replace('\'', "'\\''")
    )
}

fn file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\' | '\0') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    cleaned
        .chars()
        .take(80)
        .collect::<String>()
        .trim_end_matches('.')
        .to_owned()
}

fn codec_args(options: &ExportOptions) -> Vec<OsString> {
    let (format, bitrate) = (options.format, options.bitrate);
    let mut args: Vec<OsString> = Vec::new();
    if let Some(target) = options.lufs {
        args.push("-af".into());
        args.push(format!("loudnorm=I={target}:TP={}:LRA=11", options.peak).into());
    }
    if options.lufs.is_some() || options.sample_rate.is_some() {
        // loudnorm works at 192 kHz internally; bring the result back.
        args.push("-ar".into());
        args.push(
            options
                .sample_rate
                .unwrap_or(SAMPLE_RATE)
                .to_string()
                .into(),
        );
    }
    match format {
        Format::M4a | Format::M4b => {
            let encoder = if ffmpeg_has("aac_at") {
                "aac_at"
            } else {
                "aac"
            };
            args.extend([
                "-c:a".into(),
                encoder.into(),
                "-b:a".into(),
                format!("{bitrate}k").into(),
            ]);
            args.extend(["-movflags".into(), "+faststart".into()]);
            if format == Format::M4b {
                args.extend(["-f".into(), "ipod".into()]);
            }
        }
        Format::Mp3 => {
            args.extend([
                "-c:a".into(),
                "libmp3lame".into(),
                "-b:a".into(),
                format!("{bitrate}k").into(),
            ]);
            args.extend(["-id3v2_version".into(), "3".into()]);
        }
        Format::Wav => args.extend(["-c:a".into(), "pcm_s16le".into()]),
    }
    args
}

#[allow(clippy::too_many_arguments)]
fn encode(
    parts: &[Part],
    out: &Path,
    project: &Project,
    title: &str,
    track: Option<(usize, usize)>,
    options: &ExportOptions,
    scratch: &Path,
) -> Result<()> {
    let list = scratch.join("concat.txt");
    let list_text: String = std::iter::once("ffconcat version 1.0\n".to_owned())
        // FFmpeg reads relative names relative to the list file, so they are made absolute.
        .chain(parts.iter().map(|part| {
            concat_line(&std::path::absolute(&part.mix).unwrap_or_else(|_| part.mix.clone()))
        }))
        .collect();
    std::fs::write(&list, list_text).map_err(|e| Error::io(&list, e))?;

    let mut meta = String::from(";FFMETADATA1\n");
    let mut tag = |key: &str, value: &str| {
        if !value.is_empty() {
            meta.push_str(&format!("{key}={}\n", meta_escape(value)));
        }
    };
    tag("title", title);
    tag("album", project.title.as_deref().unwrap_or(title));
    tag("artist", project.author.as_deref().unwrap_or(""));
    tag("album_artist", options.narrator.as_deref().unwrap_or(""));
    tag("composer", options.narrator.as_deref().unwrap_or(""));
    tag(
        "genre",
        if options.format == Format::Mp3 {
            "Podcast"
        } else {
            "Audiobook"
        },
    );
    if let Some((number, of)) = track {
        tag("track", &format!("{number}/{of}"));
    }
    if parts.len() > 1 {
        let mut start = 0;
        for part in parts {
            // Exact positions: the time base is one sample.
            meta.push_str(&format!(
                "[CHAPTER]\nTIMEBASE=1/{SAMPLE_RATE}\nSTART={start}\nEND={}\ntitle={}\n",
                start + part.samples,
                meta_escape(&part.title)
            ));
            start += part.samples;
        }
    }
    let meta_path = scratch.join("meta.txt");
    std::fs::write(&meta_path, meta).map_err(|e| Error::io(&meta_path, e))?;

    let partial = out.with_extension(format!("partial.{}", options.format.extension()));
    let mut args: Vec<OsString> = ["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]
        .map(OsString::from)
        .to_vec();
    args.push(list.into());
    args.extend(["-i".into(), meta_path.into()]);
    let cover = options
        .cover
        .as_deref()
        .filter(|_| options.format != Format::Wav);
    if let Some(path) = cover {
        args.extend(["-i".into(), path.into()]);
    }
    args.extend(["-map_metadata", "1", "-map_chapters", "1", "-map", "0:a"].map(OsString::from));
    args.extend(["-ac".into(), channels(parts)?.to_string().into()]);
    if cover.is_some() {
        // Centre-crop to a square and cap the long edge; a filtered stream has to be
        // encoded, so write the attached picture as PNG.
        args.extend([
            "-filter_complex".into(),
            "[2:v:0]crop=w='min(iw,ih)':h='min(iw,ih)',scale=w='min(1600,iw)':h=-2[cover]".into(),
        ]);
        args.extend([
            "-map".into(),
            "[cover]".into(),
            "-c:v".into(),
            "png".into(),
            "-disposition:v:0".into(),
            "attached_pic".into(),
        ]);
        if options.format == Format::Mp3 {
            args.extend([
                "-metadata:s:v".into(),
                "title=Album cover".into(),
                "-metadata:s:v".into(),
                "comment=Cover (front)".into(),
            ]);
        }
    }
    args.extend(codec_args(options));
    args.push(partial.clone().into());
    let refs: Vec<&std::ffi::OsStr> = args.iter().map(OsString::as_os_str).collect();
    audio::run("ffmpeg", &refs)?;
    std::fs::rename(&partial, out).map_err(|e| Error::io(out, e))
}

/// Encoding without FFmpeg: plain M4A or WAV through the system converter.
fn encode_native(
    parts: &[Part],
    out: &Path,
    options: &ExportOptions,
    scratch: &Path,
) -> Result<()> {
    let joined = scratch.join("joined.wav");
    let spec = hound::WavSpec {
        channels: channels(parts)?,
        sample_rate: SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let error = |path: &Path, e: hound::Error| Error::Audio {
        path: path.to_owned(),
        message: e.to_string(),
    };
    let mut writer = hound::WavWriter::create(&joined, spec).map_err(|e| error(&joined, e))?;
    for part in parts {
        // The chapter mixes carry their own fades and pauses; copy them as they are.
        let mut reader = hound::WavReader::open(&part.mix).map_err(|e| error(&part.mix, e))?;
        for sample in reader.samples::<i16>() {
            writer
                .write_sample(sample.map_err(|e| error(&part.mix, e))?)
                .map_err(|e| error(&joined, e))?;
        }
    }
    writer.finalize().map_err(|e| error(&joined, e))?;
    if options.format == Format::Wav {
        return std::fs::copy(&joined, out)
            .map(|_| ())
            .map_err(|e| Error::io(out, e));
    }
    let partial = out.with_extension("partial.m4a");
    let bitrate = (options.bitrate * 1000).to_string();
    audio::run(
        "/usr/bin/afconvert",
        &[
            "-f".as_ref(),
            "m4af".as_ref(),
            "-d".as_ref(),
            "aac".as_ref(),
            "-b".as_ref(),
            bitrate.as_ref(),
            joined.as_os_str(),
            partial.as_os_str(),
        ],
    )?;
    std::fs::rename(&partial, out).map_err(|e| Error::io(out, e))
}

/// Exports the rendered chapters of a project.
///
/// `out` is the file to write, or the directory for `split`.
///
/// # Errors
/// Returns an error when a selected chapter is not fully rendered or encoding fails.
pub fn export(
    project: &Project,
    ws: &Workspace,
    out: &Path,
    options: &ExportOptions,
) -> Result<Exported> {
    // A bad cover is a script mistake, not an encoding failure: say so before any work.
    if let Some(cover) = &options.cover
        && let Some(problem) = cover_problem(cover)
    {
        return Err(Error::Other(problem));
    }
    let mut parts = Vec::new();
    for chapter in &project.chapters {
        if options
            .chapters
            .as_ref()
            .is_some_and(|list| !list.contains(&chapter.index))
        {
            continue;
        }
        if chapter.counts.missing > 0 {
            return Err(Error::Other(format!(
                "chapter {} \"{}\" has {} segment(s) without audio. Render it first.",
                chapter.index + 1,
                chapter.title,
                chapter.counts.missing
            )));
        }
        if chapter.counts.sounds_missing > 0 {
            return Err(Error::Other(format!(
                "chapter {} \"{}\" has {} sound mark(s) without a clip. Render it first.",
                chapter.index + 1,
                chapter.title,
                chapter.counts.sounds_missing
            )));
        }
        let name = chapter.sound_mix.as_deref().unwrap_or("mix.wav");
        let mix = ws.root().join(&chapter.dir).join(name);
        if !mix.is_file() {
            return Err(Error::Other(format!(
                "{} is missing. Render the chapter first.",
                mix.display()
            )));
        }
        parts.push(Part {
            title: chapter.title.clone(),
            mix,
            samples: chapter.samples,
            number: chapter.index + 1,
        });
    }
    if parts.is_empty() {
        return Err(Error::Other("nothing to export".to_owned()));
    }
    let scratch = ws.root().join("export.tmp");
    std::fs::create_dir_all(&scratch).map_err(|e| Error::io(&scratch, e))?;
    let ffmpeg = audio::has_tool("ffmpeg");
    let mut notes = Vec::new();
    if options.format == Format::Wav && options.cover.is_some() {
        notes.push("cover not written to WAV".to_owned());
    }
    if !ffmpeg {
        if options.format == Format::Mp3 || options.format == Format::M4b {
            return Err(Error::Tool {
                tool: "ffmpeg".to_owned(),
                message: "not found. MP3 and M4B need FFmpeg (brew install ffmpeg); M4A and WAV work without.".to_owned(),
            });
        }
        if options.lufs.is_some() {
            notes.push("loudness target ignored: it needs FFmpeg".to_owned());
        }
        if options.sample_rate.is_some() {
            notes.push("sample rate ignored: it needs FFmpeg".to_owned());
        }
    }
    let seconds = crate::samples_to_seconds(parts.iter().map(|p| p.samples).sum());
    let title = project
        .title
        .clone()
        .unwrap_or_else(|| parts[0].title.clone());
    let mut files = Vec::new();
    let mut chapters_json = None;
    let result = (|| -> Result<()> {
        if options.split {
            std::fs::create_dir_all(out).map_err(|e| Error::io(out, e))?;
            let of = project.chapters.len();
            for part in &parts {
                let slug = file_name(&part.title);
                let name = if slug.is_empty() {
                    format!("{:02}.{}", part.number, options.format.extension())
                } else {
                    format!("{:02} {slug}.{}", part.number, options.format.extension())
                };
                let file = out.join(name);
                let single = std::slice::from_ref(part);
                if ffmpeg {
                    encode(
                        single,
                        &file,
                        project,
                        &part.title,
                        Some((part.number, of)),
                        options,
                        &scratch,
                    )?;
                } else {
                    encode_native(single, &file, options, &scratch)?;
                }
                files.push(file);
            }
        } else {
            if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, e))?;
            }
            if ffmpeg {
                encode(&parts, out, project, &title, None, options, &scratch)?;
            } else {
                encode_native(&parts, out, options, &scratch)?;
                if parts.len() > 1 {
                    notes.push("written without chapter marks: they need FFmpeg".to_owned());
                }
            }
            files.push(out.to_owned());
            if parts.len() > 1 {
                let mut start = 0_u64;
                let chapters: Vec<_> = parts
                    .iter()
                    .map(|part| {
                        let entry = json!({"startTime": crate::samples_to_seconds(start), "title": part.title});
                        start += part.samples;
                        entry
                    })
                    .collect();
                let document = json!({"version": "1.2.0", "title": title, "chapters": chapters});
                let path = out.with_extension("chapters.json");
                let text = serde_json::to_string_pretty(&document)
                    .map_err(|e| Error::Other(e.to_string()))?;
                std::fs::write(&path, text + "\n").map_err(|e| Error::io(&path, e))?;
                chapters_json = Some(path);
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result?;
    Ok(Exported {
        files,
        chapters_json,
        seconds,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_and_names() {
        assert_eq!(meta_escape("A=B; C#1\\x\nY"), "A\\=B\\; C\\#1\\\\x Y");
        assert_eq!(
            concat_line(Path::new("/a/it's.wav")),
            "file '/a/it'\\''s.wav'\n"
        );
        assert_eq!(
            file_name("Kapitel 1: Der Anfang / Teil A."),
            "Kapitel 1 Der Anfang Teil A"
        );
        assert_eq!(Format::from_extension("M4B"), Some(Format::M4b));
        assert_eq!(Format::from_extension("ogg"), None);
    }

    #[test]
    fn split_export_omits_dangling_space_when_chapter_title_sanitizes_empty() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::at(&dir.path().join("ws"));
        let chapter_dir = ws.chapter_dir(0);
        std::fs::create_dir_all(&chapter_dir).unwrap();
        let samples = vec![0_i16; 4800];
        audio::write_wav(&chapter_dir.join("mix.wav"), &samples, SAMPLE_RATE).unwrap();
        let project = Project {
            schema: 1,
            title: None,
            author: None,
            cover: None,
            narrator: None,
            language: "de".into(),
            seconds: 0.1,
            counts: crate::render::Counts {
                segments: 1,
                ok: 1,
                ..Default::default()
            },
            chapters: vec![crate::render::ChapterInfo {
                index: 0,
                title: "...".into(),
                dir: "chapters/001".into(),
                samples: 4800,
                seconds: 0.1,
                counts: crate::render::Counts {
                    segments: 1,
                    ok: 1,
                    ..Default::default()
                },
                sound_mix: None,
            }],
            voices: Vec::new(),
            warnings: Vec::new(),
        };
        let out = dir.path().join("out");
        let options = ExportOptions {
            format: Format::Wav,
            split: true,
            ..ExportOptions::default()
        };
        let exported = export(&project, &ws, &out, &options).unwrap();
        assert_eq!(exported.files, vec![out.join("01.wav")]);
    }

    #[test]
    fn cover_must_be_a_readable_image() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("cover.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']).unwrap();
        assert_eq!(cover_problem(&png), None);
        let missing = dir.path().join("missing.png");
        assert!(cover_problem(&missing).unwrap().contains("missing"));
        let text = dir.path().join("cover.txt");
        std::fs::write(&text, "not a picture").unwrap();
        assert!(cover_problem(&text).unwrap().contains("not an image"));
        assert_eq!(ACX.cover, None);
        assert_eq!(ACX.narrator, None);
    }
}
