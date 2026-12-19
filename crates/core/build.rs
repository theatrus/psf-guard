//! Writes the versions this crate reports into its environment: the
//! `psf-guard` release from the workspace manifest, and the resolved Seiza
//! crates from the lock file, which cache provenance must follow.
use std::env;
use std::path::PathBuf;

fn main() {
    let workspace = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    emit_release(&workspace);
    emit_seiza_versions(&workspace);
}

fn emit_release(workspace: &std::path::Path) {
    let path = workspace.join("Cargo.toml");
    println!("cargo:rerun-if-changed={}", path.display());
    let manifest = std::fs::read_to_string(&path)
        .expect("read the workspace Cargo.toml")
        .parse::<toml_edit::DocumentMut>()
        .expect("parse the workspace Cargo.toml");
    let version = manifest["package"]["version"]
        .as_str()
        .expect("psf-guard version");
    println!("cargo:rustc-env=PSF_GUARD_VERSION={version}");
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
    for name in [
        "seiza",
        "seiza-fits",
        "seiza-satellites",
        "seiza-background",
    ] {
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
