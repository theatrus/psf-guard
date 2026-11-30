use std::path::Path;
use std::process::Command;

fn main() {
    build_identity();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows.rc");
        println!("cargo:rerun-if-changed=../icons/icon.ico");
        embed_resource::compile_for_everything("windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed the PSF Studio Windows icon");
    }
}

/// Gives the program its version and the commit it was built from, which
/// Settings shows.
///
/// The version is `PSF_STUDIO_VERSION` when the build sets it, as a
/// release does, and PSF Guard's version from the repository's
/// `Cargo.toml` otherwise. The commit is `PSF_STUDIO_COMMIT` when the
/// build sets it, and the checkout's commit otherwise, marked when files
/// differ from it. A build with neither, such as one from an archive of
/// the sources, has no commit to show.
fn build_identity() {
    println!("cargo:rerun-if-env-changed=PSF_STUDIO_VERSION");
    println!("cargo:rerun-if-env-changed=PSF_STUDIO_COMMIT");
    let manifest = Path::new("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    let version = std::env::var("PSF_STUDIO_VERSION")
        .ok()
        .filter(|version| !version.trim().is_empty())
        .or_else(|| package_version(manifest))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!(
        "cargo:rustc-env=PSF_STUDIO_BUILD_VERSION={}",
        version.trim()
    );

    let git = |arguments: &[&str]| -> Option<String> {
        let output = Command::new("git").args(arguments).output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    // A commit moves HEAD's log, so the next build reads the new commit.
    // A file that does not exist would rebuild the program every time.
    if let Some(folder) = git(&["rev-parse", "--absolute-git-dir"]) {
        for file in ["HEAD", "logs/HEAD"] {
            let path = Path::new(&folder).join(file);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    let commit = std::env::var("PSF_STUDIO_COMMIT")
        .ok()
        .filter(|commit| !commit.trim().is_empty())
        .or_else(|| {
            let commit = git(&["rev-parse", "--short=12", "HEAD"])?;
            let changed = git(&["status", "--porcelain", "--untracked-files=no"])
                .is_some_and(|status| !status.is_empty());
            Some(if changed {
                format!("{commit}, with changes not committed")
            } else {
                commit
            })
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=PSF_STUDIO_BUILD_COMMIT={}", commit.trim());
}

/// The `version` of the `[package]` in a `Cargo.toml`.
fn package_version(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let package = text.split("[package]").nth(1)?;
    let package = package.split("\n[").next()?;
    package.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "version").then(|| value.trim().trim_matches('"').to_string())
    })
}
