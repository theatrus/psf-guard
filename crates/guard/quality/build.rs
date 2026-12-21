//! Writes the resolved Seiza versions into this crate's environment from
//! the lock file: astrometry and satellite caches record them, so a cached
//! result made by another Seiza release is computed again.
use std::env;
use std::path::PathBuf;

fn main() {
    let workspace = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    emit_seiza_versions(&workspace);
}

// Cache provenance must follow the resolved crates, including patch releases
// selected by cargo update without a manifest change.
fn emit_seiza_versions(workspace: &std::path::Path) {
    let path = workspace.join("Cargo.lock");
    println!("cargo:rerun-if-changed={}", path.display());
    let lock = std::fs::read_to_string(&path)
        .expect("read Cargo.lock")
        .parse::<toml_edit::DocumentMut>()
        .expect("parse Cargo.lock");
    let packages = lock["package"]
        .as_array_of_tables()
        .expect("locked packages");
    for name in ["seiza", "seiza-fits", "seiza-satellites"] {
        let mut matches = packages
            .iter()
            .filter(|package| package["name"].as_str() == Some(name));
        let package = matches.next().expect("locked Seiza dependency");
        assert!(
            matches.next().is_none(),
            "ambiguous locked version of {name}"
        );
        let version = package["version"].as_str().expect("locked version");
        let key = name.replace('-', "_").to_ascii_uppercase();
        println!("cargo:rustc-env=PSF_GUARD_{key}_VERSION={version}");
    }
}
