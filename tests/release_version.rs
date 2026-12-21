//! The crates below the root report PSF Guard's release, which
//! `psf_guard_core::VERSION` holds, not their own package version: a crate's
//! own version stays 0.1.0, and a worker offer or a user agent that named it
//! would be wrong.

use std::path::Path;

/// Crates whose own version is the one they report: the planner's engine
/// and runtime, and the crate PSF Guard shares with PSF Studio.
const OWN_VERSION: [&str; 3] = [
    "director/core",
    "director/runtime",
    "shared/psf-studio-core",
];

#[test]
fn core_holds_this_release() {
    assert_eq!(psf_guard_core::VERSION, env!("CARGO_PKG_VERSION"));
}

#[test]
fn crates_report_psf_guard_s_release() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates");
    let mut found = Vec::new();
    let mut checked = 0;
    // The crates sit one folder down, in their group: `crates/<group>/<name>`.
    let folders = |path: &Path| -> Vec<std::path::PathBuf> {
        std::fs::read_dir(path)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect()
    };
    let members = folders(&crates)
        .into_iter()
        .flat_map(|group| folders(&group));
    for member in members {
        let name = member
            .strip_prefix(&crates)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if OWN_VERSION.contains(&name.as_str()) {
            continue;
        }
        checked += 1;
        let mut pending = vec![member.join("src")];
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
    assert!(checked > 20, "found only {checked} crates under crates/");
    assert!(
        found.is_empty(),
        "use psf_guard_core::VERSION in place of the crate's own version: {found:?}"
    );
}
