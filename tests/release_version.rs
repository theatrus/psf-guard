//! The crates below the root report PSF Guard's release, which
//! `psf_guard_core::VERSION` holds, not their own package version: a crate's
//! own version stays 0.1.0, and a worker offer or a user agent that named it
//! would be wrong.

use std::path::Path;

/// Crates whose own version is the one they report: the planner's engine
/// and runtime, and the crate PSF Guard shares with PSF Studio.
const OWN_VERSION: [&str; 3] = ["director-core", "director-runtime", "psf-studio-core"];

#[test]
fn core_holds_this_release() {
    assert_eq!(psf_guard_core::VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn crates_report_psf_guard_s_release() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&crates).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if OWN_VERSION.contains(&name.as_str()) {
            continue;
        }
        let mut pending = vec![entry.path().join("src")];
        while let Some(directory) = pending.pop() {
            let Ok(entries) = std::fs::read_dir(&directory) else {
                continue;
            };
            for file in entries {
                let path = file.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|extension| extension == "rs")
                    && std::fs::read_to_string(&path)
                        .unwrap()
                        .contains("env!(\"CARGO_PKG_VERSION\")")
                {
                    found.push(path.strip_prefix(&crates).unwrap().display().to_string());
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "use psf_guard_core::VERSION in place of the crate's own version: {found:?}"
    );
}
