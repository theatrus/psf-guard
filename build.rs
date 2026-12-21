use std::env;

fn main() {
    // Run tauri-build when building with Tauri feature enabled. The server
    // crate builds the React app it embeds.
    if env::var("CARGO_FEATURE_TAURI").is_ok() {
        tauri_build::build()
    }
}
