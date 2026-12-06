//! Voice folders and voice files.
//!
//! A library voice is a folder: `voice.toml` and the reference recording it names. A voice
//! file (`name.symvoice`) is that folder as one ZIP archive, to pass a voice on: `voice.toml`
//! with the transcript written into it, the reference recording, and `symvoice.toml` saying
//! which format the file has. The format is described in `docs/voice-file.md`.
//!
//! A voice file comes from elsewhere, so reading one trusts nothing: only plain file names, no
//! links, no folders, a size limit, and the recording must match the checksum of its manifest.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::voice::{self, VoiceDef};
use crate::{Error, Result};

pub const EXTENSION: &str = "symvoice";
/// Format of the voice files this version writes and the newest it reads.
pub const FORMAT: u32 = 1;
const MANIFEST: &str = "symvoice.toml";
const DEFINITION: &str = "voice.toml";
/// Uncompressed size a voice file may unpack to. 30 s of reference are under 3 MB.
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// `symvoice.toml`: what a voice file is.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Manifest {
    pub format: u32,
    /// Library name the voice had when it was exported.
    pub name: String,
    /// Program and version that wrote the file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// SHA-256 of the reference recording.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_sha256: Option<String>,
}

fn file_error(message: impl Into<String>) -> Error {
    Error::Other(format!("voice file: {}", message.into()))
}

fn sha256(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| Error::io(path, e))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Reads `voice.toml` of a voice folder.
///
/// # Errors
/// Returns an error when the file is missing or invalid.
pub fn read_folder(dir: &Path) -> Result<VoiceDef> {
    let path = dir.join(DEFINITION);
    let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
    toml::from_str(&text).map_err(|e| file_error(format!("{}: {e}", path.display())))
}

/// Copies a voice into `to` in the form a library keeps and a voice file carries: the
/// reference under its plain file name next to `voice.toml`, the transcript written into
/// `voice.toml`. `base` is the folder the paths of `def` refer to. Returns what was written.
///
/// # Errors
/// Returns an error when a file of the voice cannot be read or written.
pub fn copy_voice(def: &VoiceDef, base: &Path, to: &Path) -> Result<VoiceDef> {
    std::fs::create_dir_all(to).map_err(|e| Error::io(to, e))?;
    let mut def = def.clone();
    if let Some(reference) = &def.reference {
        let source = base.join(reference);
        let name = Path::new(reference)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| *n != DEFINITION && *n != MANIFEST)
            .unwrap_or("reference.wav")
            .to_owned();
        std::fs::copy(&source, to.join(&name)).map_err(|e| Error::io(&source, e))?;
        def.reference = Some(name);
    }
    if let Some(file) = def.ref_text_file.take() {
        let path = base.join(&file);
        if def.ref_text.is_none() {
            let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
            def.ref_text = Some(text.split_whitespace().collect::<Vec<_>>().join(" "));
        }
    }
    let text = toml::to_string_pretty(&def).map_err(|e| file_error(e.to_string()))?;
    let path = to.join(DEFINITION);
    std::fs::write(&path, text).map_err(|e| Error::io(&path, e))?;
    Ok(def)
}

/// Puts a voice into the library under `name`, from any folder (a draft, an unpacked file).
/// Copies into a hidden folder of the library first, so a voice is complete or absent.
///
/// # Errors
/// Returns an error when the name is taken and `replace` is false, or a file cannot be copied.
pub fn install(
    def: &VoiceDef,
    base: &Path,
    name: &str,
    voices_dir: &Path,
    replace: bool,
) -> Result<PathBuf> {
    let name = voice::check_name(name)?;
    let target = voices_dir.join(&name);
    if target.join(DEFINITION).exists() && !replace {
        return Err(Error::Voice {
            name,
            message: "exists in the library. Replace it (--force) or choose another name.".into(),
        });
    }
    let staging = voices_dir.join(format!(".{name}.incoming-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&staging);
    let result = copy_voice(def, base, &staging).and_then(|_| {
        if target.exists() {
            std::fs::remove_dir_all(&target).map_err(|e| Error::io(&target, e))?;
        }
        std::fs::rename(&staging, &target).map_err(|e| Error::io(&target, e))
    });
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result.map(|()| target)
}

fn run(tool: &str, args: &[&std::ffi::OsStr]) -> Result<String> {
    let output = Command::new(tool)
        .args(args)
        .output()
        .map_err(|e| Error::Tool {
            tool: tool.to_owned(),
            message: e.to_string(),
        })?;
    if !output.status.success() {
        return Err(Error::Tool {
            tool: tool.to_owned(),
            message: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Writes a voice folder as a voice file. `name` goes into the manifest.
///
/// # Errors
/// Returns an error when the voice cannot be read or the file cannot be written.
pub fn pack(def: &VoiceDef, base: &Path, name: &str, out: &Path, created_by: &str) -> Result<()> {
    // Unique per call: two exports in one process (tests, the app) must not share a folder.
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let staging = std::env::temp_dir().join(format!(
        "symsound-voice-export-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&staging);
    let result = (|| {
        let def = copy_voice(def, base, &staging)?;
        let mut files = vec![staging.join(MANIFEST), staging.join(DEFINITION)];
        let reference_sha256 = match &def.reference {
            Some(reference) => {
                files.push(staging.join(reference));
                Some(sha256(&staging.join(reference))?)
            }
            None => None,
        };
        let manifest = Manifest {
            format: FORMAT,
            name: name.to_owned(),
            created_by: Some(created_by.to_owned()),
            reference_sha256,
        };
        let text = toml::to_string_pretty(&manifest).map_err(|e| file_error(e.to_string()))?;
        std::fs::write(staging.join(MANIFEST), text)
            .map_err(|e| Error::io(staging.join(MANIFEST), e))?;
        // Written beside the target and renamed, so the file is complete or absent.
        let partial = PathBuf::from(format!("{}.partial", out.display()));
        let _ = std::fs::remove_file(&partial);
        let mut args: Vec<&std::ffi::OsStr> = vec!["-q".as_ref(), "-X".as_ref(), "-j".as_ref()];
        args.push(partial.as_os_str());
        args.extend(files.iter().map(|f| f.as_os_str()));
        run("/usr/bin/zip", &args)?;
        std::fs::rename(&partial, out).map_err(|e| Error::io(out, e))
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Unpacks a voice file into `into` (an empty folder of the caller) and checks it. Returns
/// the manifest and the voice; its paths refer to `into`.
///
/// # Errors
/// Returns an error when the file is not a voice file this version can read, or was changed.
pub fn unpack(file: &Path, into: &Path) -> Result<(Manifest, VoiceDef)> {
    let archive = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let entries = run("/usr/bin/unzip", &["-Z1".as_ref(), archive.as_os_str()])
        .map_err(|_| file_error(format!("{} is not a voice file (ZIP)", file.display())))?;
    let entries: Vec<&str> = entries.lines().filter(|l| !l.is_empty()).collect();
    let mut seen = std::collections::BTreeSet::new();
    for entry in &entries {
        if entry.contains(['/', '\\'])
            || entry.starts_with('.')
            || entry.contains("..")
            || entry.chars().any(char::is_control)
        {
            return Err(file_error(format!(
                "unexpected entry '{entry}': a voice file has no folders"
            )));
        }
        if !seen.insert(*entry) {
            return Err(file_error(format!("duplicate entry '{entry}' in archive")));
        }
    }
    for needed in [MANIFEST, DEFINITION] {
        if !entries.contains(&needed) {
            return Err(file_error(format!("{needed} is missing")));
        }
    }
    if entries.len() > 3 {
        return Err(file_error(
            "more files than a voice has (symvoice.toml, voice.toml, one recording)",
        ));
    }
    // Long listing: a link has an `l` where a file has `-`. Refused before anything unpacks.
    let listing = run("/usr/bin/unzip", &["-Z".as_ref(), archive.as_os_str()])?;
    if listing.lines().any(|line| {
        line.starts_with('l')
            || line.starts_with('d')
            || line.starts_with('b')
            || line.starts_with('c')
            || line.starts_with('p')
            || line.starts_with('s')
    }) {
        return Err(file_error("an entry is a link, not a plain file"));
    }
    // "N files, B bytes uncompressed, …"
    let totals = run("/usr/bin/unzip", &["-Zt".as_ref(), archive.as_os_str()])?;
    let bytes = totals
        .split(',')
        .nth(1)
        .and_then(|part| part.split_whitespace().next())
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or_else(|| file_error("cannot read the size of the archive"))?;
    if bytes > MAX_BYTES {
        return Err(file_error(format!(
            "unpacks to {} MB; a voice is far smaller",
            bytes / 1_000_000
        )));
    }
    std::fs::create_dir_all(into).map_err(|e| Error::io(into, e))?;
    run(
        "/usr/bin/unzip",
        &[
            "-qq".as_ref(),
            "-o".as_ref(),
            archive.as_os_str(),
            "-d".as_ref(),
            into.as_os_str(),
        ],
    )?;
    let mut unpacked_bytes: u64 = 0;
    for entry in &entries {
        let path = into.join(entry);
        let meta = std::fs::symlink_metadata(&path).map_err(|e| Error::io(&path, e))?;
        if !meta.file_type().is_file() {
            return Err(file_error(format!("'{entry}' is not a plain file")));
        }
        unpacked_bytes = unpacked_bytes.saturating_add(meta.len());
    }
    if unpacked_bytes > MAX_BYTES {
        return Err(file_error(format!(
            "unpacks to {} MB; a voice is far smaller",
            unpacked_bytes / 1_000_000
        )));
    }

    let path = into.join(MANIFEST);
    let text = std::fs::read_to_string(&path).map_err(|e| Error::io(&path, e))?;
    let manifest: Manifest =
        toml::from_str(&text).map_err(|e| file_error(format!("{MANIFEST}: {e}")))?;
    if manifest.format > FORMAT {
        return Err(file_error(format!(
            "format {} was written by a newer symsound; this one reads format {FORMAT}. Update symsound.",
            manifest.format
        )));
    }
    if manifest.format == 0 {
        return Err(file_error("format 0 does not exist"));
    }
    let def = read_folder(into)?;
    if def.ref_text_file.is_some() {
        return Err(file_error(
            "voice.toml names a transcript file; a voice file carries the transcript in voice.toml",
        ));
    }
    match &def.reference {
        Some(reference) => {
            if !entries.contains(&reference.as_str())
                || reference == MANIFEST
                || reference == DEFINITION
            {
                return Err(file_error(format!(
                    "the recording '{reference}' named in voice.toml is not in the file"
                )));
            }
            let Some(expected) = &manifest.reference_sha256 else {
                return Err(file_error("reference_sha256 is missing from symvoice.toml"));
            };
            if sha256(&into.join(reference))? != *expected {
                return Err(file_error(
                    "the recording does not match its checksum; the file was changed or is damaged",
                ));
            }
        }
        None if entries.len() > 2 => {
            return Err(file_error(
                "a file is in the archive that voice.toml does not name",
            ));
        }
        None => {}
    }
    Ok((manifest, def))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice_folder(dir: &Path) -> VoiceDef {
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/aufnahme.wav"), b"RIFF-audio").unwrap();
        std::fs::write(dir.join("text.txt"), "Der Bootsmann\nblickte hinaus.\n").unwrap();
        VoiceDef {
            reference: Some("sub/aufnahme.wav".into()),
            ref_text_file: Some("text.txt".into()),
            about: Some("Erzähler".into()),
            ..VoiceDef::default()
        }
    }

    #[test]
    fn a_voice_goes_out_as_a_file_and_comes_back_whole() {
        let tmp = tempfile::tempdir().unwrap();
        let def = voice_folder(&tmp.path().join("src"));
        let file = tmp.path().join("anna.symvoice");
        pack(
            &def,
            &tmp.path().join("src"),
            "anna",
            &file,
            "symsound test",
        )
        .unwrap();
        assert!(!tmp.path().join("anna.symvoice.partial").exists());

        let (manifest, back) = unpack(&file, &tmp.path().join("in")).unwrap();
        assert_eq!(manifest.format, FORMAT);
        assert_eq!(manifest.name, "anna");
        assert_eq!(back.reference.as_deref(), Some("aufnahme.wav"));
        assert_eq!(
            back.ref_text.as_deref(),
            Some("Der Bootsmann blickte hinaus.")
        );
        assert_eq!(back.ref_text_file, None);
        assert_eq!(back.about.as_deref(), Some("Erzähler"));

        let library = tmp.path().join("voices");
        let dir = install(&back, &tmp.path().join("in"), "Anna", &library, false).unwrap();
        assert_eq!(dir, library.join("anna"));
        assert_eq!(
            std::fs::read(dir.join("aufnahme.wav")).unwrap(),
            b"RIFF-audio"
        );
        assert!(
            install(&back, &tmp.path().join("in"), "anna", &library, false)
                .unwrap_err()
                .to_string()
                .contains("exists")
        );
        install(&back, &tmp.path().join("in"), "anna", &library, true).unwrap();
        // No staging folder is left behind, and it would not count as a voice anyway.
        assert_eq!(voice::library_names(&library).unwrap(), ["anna"]);
        assert_eq!(std::fs::read_dir(&library).unwrap().count(), 1);
    }

    #[test]
    fn a_changed_or_strange_file_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let def = voice_folder(&tmp.path().join("src"));
        let good = tmp.path().join("good.symvoice");
        pack(&def, &tmp.path().join("src"), "anna", &good, "test").unwrap();
        let parts = tmp.path().join("parts");
        unpack(&good, &parts).unwrap();

        // A recording that is not the one the manifest names.
        std::fs::write(parts.join("aufnahme.wav"), b"other").unwrap();
        let changed = tmp.path().join("changed.symvoice");
        let status = Command::new("/usr/bin/zip")
            .current_dir(&parts)
            .args(["-q", "-X"])
            .arg(&changed)
            .args(["symvoice.toml", "voice.toml", "aufnahme.wav"])
            .status()
            .unwrap();
        assert!(status.success());
        let error = unpack(&changed, &tmp.path().join("a"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("checksum"), "{error}");

        // A folder inside the archive.
        std::fs::create_dir_all(parts.join("x")).unwrap();
        std::fs::write(parts.join("x/voice.toml"), "").unwrap();
        let nested = tmp.path().join("nested.symvoice");
        Command::new("/usr/bin/zip")
            .current_dir(&parts)
            .args(["-q", "-r"])
            .arg(&nested)
            .args(["symvoice.toml", "voice.toml", "x"])
            .status()
            .unwrap();
        let error = unpack(&nested, &tmp.path().join("b"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("no folders"), "{error}");

        // A link where the recording should be: never follow it out of the archive.
        let linked = tmp.path().join("linked");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::copy(parts.join("voice.toml"), linked.join("voice.toml")).unwrap();
        std::fs::write(
            linked.join("symvoice.toml"),
            "format = 1\nname = \"anna\"\n",
        )
        .unwrap();
        std::os::unix::fs::symlink("/etc/hosts", linked.join("aufnahme.wav")).unwrap();
        let link_file = tmp.path().join("link.symvoice");
        Command::new("/usr/bin/zip")
            .current_dir(&linked)
            .args(["-q", "-y"])
            .arg(&link_file)
            .args(["symvoice.toml", "voice.toml", "aufnahme.wav"])
            .status()
            .unwrap();
        let error = unpack(&link_file, &tmp.path().join("c"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("link, not a plain file"), "{error}");

        // A newer format.
        std::fs::write(
            linked.join("symvoice.toml"),
            "format = 2\nname = \"anna\"\n",
        )
        .unwrap();
        std::fs::remove_file(linked.join("aufnahme.wav")).unwrap();
        std::fs::write(linked.join("voice.toml"), "ref_text = \"x\"\n").unwrap();
        let newer = tmp.path().join("newer.symvoice");
        Command::new("/usr/bin/zip")
            .current_dir(&linked)
            .arg("-q")
            .arg(&newer)
            .args(["symvoice.toml", "voice.toml"])
            .status()
            .unwrap();
        let error = unpack(&newer, &tmp.path().join("d"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("newer symsound"), "{error}");

        // Not a ZIP at all.
        std::fs::write(tmp.path().join("plain.symvoice"), "hello").unwrap();
        assert!(unpack(&tmp.path().join("plain.symvoice"), &tmp.path().join("e")).is_err());

        // A local recording without reference_sha256 in symvoice.toml must be refused.
        let no_hash_dir = tmp.path().join("no_hash");
        std::fs::create_dir_all(&no_hash_dir).unwrap();
        std::fs::write(
            no_hash_dir.join("symvoice.toml"),
            "format = 1\nname = \"anna\"\n",
        )
        .unwrap();
        std::fs::write(
            no_hash_dir.join("voice.toml"),
            "ref = \"aufnahme.wav\"\nref_text = \"Hallo.\"\n",
        )
        .unwrap();
        std::fs::write(no_hash_dir.join("aufnahme.wav"), b"RIFF-audio").unwrap();
        let no_hash = tmp.path().join("no_hash.symvoice");
        let status = Command::new("/usr/bin/zip")
            .current_dir(&no_hash_dir)
            .args(["-q", "-X"])
            .arg(&no_hash)
            .args(["symvoice.toml", "voice.toml", "aufnahme.wav"])
            .status()
            .unwrap();
        assert!(status.success());
        let error = unpack(&no_hash, &tmp.path().join("f"))
            .unwrap_err()
            .to_string();
        assert!(error.contains("reference_sha256"), "{error}");
    }
}
