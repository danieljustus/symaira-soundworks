//! Records which commit a local build comes from, so `symsound version` can tell builds of the
//! same version apart: `v0.1.0` on the tag, `v0.1.0-3-gabc1234` after it, `-dirty` with local
//! changes. Without git (a source archive) nothing is recorded.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn main() {
    let described = git(&[
        "describe", "--tags", "--always", "--dirty", "--match", "v[0-9]*",
    ]);
    println!(
        "cargo:rustc-env=SYMSOUND_GIT_DESCRIBE={}",
        described.unwrap_or_default()
    );
    // ponytail: reruns on commits, tags and staging; an unstaged edit outside this crate does not
    // refresh `-dirty` until the next rebuild. Watch the work tree if that ever matters.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        for path in ["HEAD", "index", "packed-refs", "refs/tags"] {
            println!("cargo:rerun-if-changed={dir}/{path}");
        }
    }
    if let Some(common) = git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        for path in ["packed-refs", "refs/tags", "refs/heads"] {
            println!("cargo:rerun-if-changed={common}/{path}");
        }
    }
}
