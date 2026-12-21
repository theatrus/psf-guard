//! Writes the `psf-guard` release from the workspace manifest into this
//! crate's environment; backups, workers and uploads report it.
use std::env;
use std::path::PathBuf;

fn main() {
    let workspace = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../..");
    emit_release(&workspace);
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
