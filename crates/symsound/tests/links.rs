//! A script folder can come from someone else, with its workspace beside it. A link planted
//! there must not carry a write or a removal to a file outside the folder.
#![cfg(unix)]

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const SCRIPT: &str =
    "---\ntitle: Test\nvoice: anna\n---\n\n# Eins\n\nHallo Welt. Das ist ein Test.\n";

struct Folder {
    _tmp: tempfile::TempDir,
    config: PathBuf,
    project: PathBuf,
    outside: PathBuf,
}

impl Folder {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("config");
        let voice = config.join("voices/anna");
        std::fs::create_dir_all(&voice).unwrap();
        std::fs::write(voice.join("referenz.wav"), "audio").unwrap();
        std::fs::write(
            voice.join("referenz.txt"),
            "Der Bootsmann blickte hinaus.\n",
        )
        .unwrap();
        std::fs::write(
            voice.join("voice.toml"),
            "ref = \"referenz.wav\"\nref_text_file = \"referenz.txt\"\n",
        )
        .unwrap();
        let project = tmp.path().join("project");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(project.join("buch.symsound")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(project.join("buch.voice.md"), SCRIPT).unwrap();
        Self {
            _tmp: tmp,
            config,
            project,
            outside,
        }
    }

    fn script(&self) -> PathBuf {
        self.project.join("buch.voice.md")
    }

    fn workspace(&self) -> PathBuf {
        self.project.join("buch.symsound")
    }

    fn keep(&self, name: &str) -> PathBuf {
        let path = self.outside.join(name);
        std::fs::write(&path, "kept\n").unwrap();
        path
    }

    fn run(&self, args: &[&std::ffi::OsStr], stdin: Option<&str>) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_symsound"))
            .args(args)
            .env("SYMSOUND_CONFIG_DIR", &self.config)
            .env_remove("SYMVOICE_CONFIG_DIR")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(text) = stdin {
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(text.as_bytes())
                .unwrap();
        }
        child.wait_with_output().unwrap()
    }
}

fn kept(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| text == "kept\n")
}

#[test]
fn layout_does_not_write_through_a_planted_partial_file() {
    let folder = Folder::new();
    let notes = folder.keep("notes.txt");
    symlink(&notes, folder.workspace().join("project.json.partial")).unwrap();
    folder.run(&["layout".as_ref(), folder.script().as_os_str()], None);
    assert!(kept(&notes), "layout wrote through the link");
}

#[test]
fn clean_does_not_remove_files_behind_a_linked_clip_store() {
    let folder = Folder::new();
    let thesis = folder.keep("thesis.docx");
    symlink(&folder.outside, folder.workspace().join("clips")).unwrap();
    folder.run(
        &[
            "clean".as_ref(),
            folder.script().as_os_str(),
            "--yes".as_ref(),
        ],
        None,
    );
    assert!(kept(&thesis), "clean removed a file behind the link");
}

#[test]
fn clean_refuses_a_linked_workspace_however_its_path_is_spelled() {
    for spelling in ["", "/", "/.", "/..", "/clips/.."] {
        let folder = Folder::new();
        let clips = folder.outside.join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        let clip = clips.join("0123456789abcdef.wav");
        std::fs::write(&clip, "kept\n").unwrap();
        let linked = folder.project.join("planted.symsound");
        symlink(&folder.outside, &linked).unwrap();
        let mut work = linked.into_os_string();
        work.push(spelling);
        let out = folder.run(
            &[
                "clean".as_ref(),
                folder.script().as_os_str(),
                "--work".as_ref(),
                work.as_os_str(),
                "--yes".as_ref(),
            ],
            None,
        );
        assert!(!out.status.success(), "--work {work:?} was accepted");
        assert!(kept(&clip), "clean removed a file behind --work {work:?}");
    }
}

#[test]
fn a_saved_script_does_not_write_through_a_planted_partial_file() {
    let folder = Folder::new();
    let notes = folder.keep("notes.txt");
    symlink(&notes, folder.project.join("buch.voice.md.partial")).unwrap();
    let changed = SCRIPT.replace("Hallo Welt.", "Guten Morgen.");
    let out = folder.run(
        &[
            "write".as_ref(),
            folder.script().as_os_str(),
            "--from".as_ref(),
            "-".as_ref(),
        ],
        Some(&changed),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(kept(&notes), "write went through the link");
    let script = folder.script();
    assert!(!std::fs::symlink_metadata(&script).unwrap().is_symlink());
    assert_eq!(std::fs::read_to_string(script).unwrap(), changed);
}

#[test]
fn import_does_not_follow_a_dangling_link_to_a_new_file() {
    let folder = Folder::new();
    let document = folder.project.join("kapitel.txt");
    std::fs::write(&document, "Ein Absatz.\n").unwrap();
    let target = folder.outside.join("created-elsewhere");
    symlink(&target, folder.project.join("kapitel.voice.md")).unwrap();
    folder.run(&["import".as_ref(), document.as_os_str()], None);
    assert!(!target.exists(), "import created a file behind the link");
}

#[test]
fn a_plain_folder_still_lays_out_and_cleans() {
    let folder = Folder::new();
    let out = folder.run(
        &[
            "--json".as_ref(),
            "layout".as_ref(),
            folder.script().as_os_str(),
        ],
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(folder.workspace().join("project.json").is_file());
    let clips = folder.workspace().join("clips");
    std::fs::create_dir_all(&clips).unwrap();
    std::fs::write(clips.join("0123456789abcdef.wav"), "old").unwrap();
    let out = folder.run(
        &[
            "clean".as_ref(),
            folder.script().as_os_str(),
            "--yes".as_ref(),
        ],
        None,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!clips.join("0123456789abcdef.wav").exists());
}
