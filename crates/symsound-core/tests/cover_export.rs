//! Real FFmpeg exports: the WAV and the artwork are made by FFmpeg, and the result is read
//! back with ffprobe. Rendering needs the model worker, so the mix stands in for a rendered
//! chapter in exactly the shape `export` expects.

use std::path::{Path, PathBuf};
use std::process::Command;

use symsound_core::SAMPLE_RATE;
use symsound_core::export::{self, ExportOptions, Format};
use symsound_core::render::{ChapterInfo, Counts, Project, Workspace};

fn has_tool(name: &str) -> bool {
    Command::new(name)
        .arg("-version")
        .output()
        .is_ok_and(|out| out.status.success())
}

fn run(tool: &str, args: &[&str]) {
    let out = Command::new(tool)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{tool}: {e}"));
    assert!(
        out.status.success(),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A mono 48 kHz speech mix and a landscape PNG, both real files.
fn fixtures(root: &Path) -> PathBuf {
    let chapter = root.join("chapters").join("001");
    std::fs::create_dir_all(&chapter).unwrap();
    let mix = chapter.join("mix.wav");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-ac",
            "1",
            "-ar",
            "48000",
            mix.to_str().unwrap(),
        ],
    );
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=600x400",
            "-frames:v",
            "1",
            root.join("cover.png").to_str().unwrap(),
        ],
    );
    root.join("cover.png")
}

fn project() -> Project {
    let counts = Counts {
        segments: 1,
        ok: 1,
        ..Counts::default()
    };
    Project {
        schema: symsound_core::SCHEMA_VERSION,
        title: Some("Testbuch".to_owned()),
        author: Some("Autor".to_owned()),
        cover: None,
        narrator: None,
        language: "de".to_owned(),
        seconds: 1.0,
        counts: counts.clone(),
        chapters: vec![ChapterInfo {
            index: 0,
            title: "Kapitel 1".to_owned(),
            dir: "chapters/001".to_owned(),
            samples: u64::from(SAMPLE_RATE),
            seconds: 1.0,
            counts,
            sound_mix: None,
        }],
        voices: Vec::new(),
        warnings: Vec::new(),
    }
}

fn probe(path: &Path) -> serde_json::Value {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
            path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "ffprobe {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn picture(info: &serde_json::Value) -> Option<&serde_json::Value> {
    info["streams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|stream| stream["disposition"]["attached_pic"] == 1)
}

#[test]
fn cover_is_attached_in_m4b_m4a_and_mp3() {
    if !has_tool("ffmpeg") || !has_tool("ffprobe") {
        eprintln!("skipped: ffmpeg and ffprobe are needed for the export test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let cover = fixtures(dir.path());
    let ws = Workspace::at(dir.path());
    for format in [Format::M4b, Format::M4a, Format::Mp3] {
        let out = dir.path().join(format!("book.{}", format.extension()));
        let options = ExportOptions {
            format,
            cover: Some(cover.clone()),
            narrator: Some("Erzählerin".to_owned()),
            ..ExportOptions::default()
        };
        export::export(&project(), &ws, &out, &options).unwrap();
        let info = probe(&out);
        let stream = picture(&info)
            .unwrap_or_else(|| panic!("{} has no attached_pic: {info}", out.display()));
        assert_eq!(
            stream["width"], stream["height"],
            "the cover must be square"
        );
        assert!(stream["width"].as_u64().is_some_and(|w| w <= 1600));
        let tags = &info["format"]["tags"];
        assert_eq!(tags["album_artist"].as_str(), Some("Erzählerin"));
        assert_eq!(tags["composer"].as_str(), Some("Erzählerin"));
        // No chapter marks were asked for; the picture must not add an audio stream.
        assert_eq!(
            info["streams"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|stream| stream["codec_type"] == "audio")
                .count(),
            1
        );
    }
}

#[test]
fn export_without_cover_is_unchanged() {
    if !has_tool("ffmpeg") || !has_tool("ffprobe") {
        eprintln!("skipped: ffmpeg and ffprobe are needed for the export test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fixtures(dir.path());
    let ws = Workspace::at(dir.path());
    for format in [Format::M4b, Format::M4a, Format::Mp3] {
        let out = dir.path().join(format!("plain.{}", format.extension()));
        let options = ExportOptions {
            format,
            ..ExportOptions::default()
        };
        export::export(&project(), &ws, &out, &options).unwrap();
        let info = probe(&out);
        assert!(picture(&info).is_none(), "{} has a picture", out.display());
        assert_eq!(info["streams"].as_array().unwrap().len(), 1);
        let tags = &info["format"]["tags"];
        assert!(tags["album_artist"].is_null());
        assert!(tags["composer"].is_null());
    }
}

#[test]
fn bad_cover_fails_before_encoding() {
    if !has_tool("ffmpeg") {
        eprintln!("skipped: ffmpeg is needed for the export test");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fixtures(dir.path());
    let ws = Workspace::at(dir.path());
    let out = dir.path().join("missing.m4a");
    let options = ExportOptions {
        cover: Some(dir.path().join("absent.png")),
        ..ExportOptions::default()
    };
    let err = export::export(&project(), &ws, &out, &options).unwrap_err();
    assert!(err.to_string().contains("is missing"), "{err}");
    assert!(!out.exists());
    let text = dir.path().join("cover.txt");
    std::fs::write(&text, "not an image").unwrap();
    let out = dir.path().join("wrong.m4a");
    let options = ExportOptions {
        cover: Some(text),
        ..ExportOptions::default()
    };
    let err = export::export(&project(), &ws, &out, &options).unwrap_err();
    assert!(err.to_string().contains("not an image"), "{err}");
    assert!(!out.exists());
}
