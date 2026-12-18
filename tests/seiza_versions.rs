//! PSF Guard and PSF Studio build from separate workspaces with their own
//! lockfiles. Both must use one version of each Seiza crate: two versions
//! of a crate in one build, or a different one in each app, would let the
//! apps stack, calibrate or draw a picture differently.

use std::collections::BTreeMap;
use std::path::Path;

/// Each Seiza package in a lockfile, with every version it locks.
fn seiza_versions(lockfile: &Path) -> BTreeMap<String, Vec<String>> {
    let text = std::fs::read_to_string(lockfile)
        .unwrap_or_else(|error| panic!("{}: {error}", lockfile.display()));
    let lock: toml_edit::DocumentMut = text.parse().expect("a lockfile is TOML");
    let mut versions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for package in lock["package"].as_array_of_tables().expect("packages") {
        let name = package["name"].as_str().expect("name");
        if name == "seiza" || name.starts_with("seiza-") {
            let version = package["version"].as_str().expect("version");
            versions
                .entry(name.to_owned())
                .or_default()
                .push(version.to_owned());
        }
    }
    versions
}

#[test]
fn both_workspaces_lock_one_version_of_each_seiza_crate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let guard = seiza_versions(&root.join("Cargo.lock"));
    let studio = seiza_versions(&root.join("studio/Cargo.lock"));
    assert!(
        guard.contains_key("seiza-stacking"),
        "the lockfile was read"
    );

    let mut problems = Vec::new();
    for (workspace, versions) in [("PSF Guard", &guard), ("PSF Studio", &studio)] {
        for (name, locked) in versions {
            if locked.len() > 1 {
                problems.push(format!(
                    "{workspace} locks {name} at {}",
                    locked.join(" and ")
                ));
            }
        }
    }
    for (name, locked) in &studio {
        if let Some(other) = guard.get(name)
            && other != locked
        {
            problems.push(format!(
                "{name} is {} in PSF Guard and {} in PSF Studio",
                other.join(", "),
                locked.join(", ")
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
