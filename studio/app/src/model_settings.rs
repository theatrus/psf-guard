//! How Studio runs Seiza's noise model and sharpen model, in `models.json`
//! in its settings folder.
//!
//! On a Mac with Apple silicon a model runs on the GPU. Seiza can also run
//! it on the GPU and the Neural Engine at once, each over a share of the
//! image's tiles, which is faster. The Neural Engine computes in 16-bit
//! floats, so bright star cores differ from a run on the GPU alone by about
//! 1%, and Seiza shares the tiles out each time a model opens, so two runs
//! can differ in the same small way. The choice is therefore part of what
//! a model's step was run with: after it changes, a picture's noise and
//! sharpen steps run again.

use super::page::SettingRow;
use super::widgets::Panel;
use super::{servers, Studio};
use gpui::{prelude::*, Context};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// The settings kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ModelSettings {
    /// Whether a model runs on the GPU and the Neural Engine at once.
    #[serde(default)]
    pub both_engines: bool,
}

fn file() -> PathBuf {
    servers::settings_folder().join("models.json")
}

impl ModelSettings {
    /// The settings in `path`, or the defaults when there is no file or it
    /// cannot be read.
    fn read(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the file beside `path` and renames it, so a stop part way
    /// leaves the old settings.
    fn write(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text)
            .and_then(|()| std::fs::rename(&partial, path))
            .map_err(|error| error.to_string())
    }
}

/// The choice every model run in this program reads. Tools run on their
/// own threads, away from the window that changes it.
fn both_engines_choice() -> &'static AtomicBool {
    static CHOICE: OnceLock<AtomicBool> = OnceLock::new();
    CHOICE.get_or_init(|| AtomicBool::new(ModelSettings::read(&file()).both_engines))
}

/// Whether a model runs on the GPU and the Neural Engine at once.
pub(super) fn both_engines() -> bool {
    both_engines_choice().load(Ordering::Relaxed)
}

/// Whether this computer has both engines, so Settings offers the choice:
/// a Mac with Apple silicon.
pub(super) fn offers_both_engines() -> bool {
    psf_studio_core::noise_model::computer_has_both_engines()
}

impl Studio {
    /// Runs models on both engines, or on the GPU alone, from now on, and
    /// keeps the choice for the next start. A run under way keeps the
    /// engines it started with.
    pub(super) fn choose_both_engines(&mut self, both: bool) {
        if both == both_engines() {
            return;
        }
        both_engines_choice().store(both, Ordering::Relaxed);
        if let Err(error) = (ModelSettings { both_engines: both }).write(&file()) {
            self.say(&format!("The model setting was not saved: {error}"));
        }
        self.read_tools_again();
    }

    /// The Settings page's Models block, on a computer that has both
    /// engines.
    pub(super) fn model_settings_block(&self, cx: &mut Context<Self>) -> Option<Panel> {
        if !offers_both_engines() {
            return None;
        }
        let both = both_engines();
        Some(
            Panel::of_cards().named("Models").child(
                SettingRow::new(
                    "Run on",
                    Self::choice_row()
                        .child(Self::act("GPU", "models-gpu", !both, cx, |this| {
                            this.choose_both_engines(false)
                        }))
                        .child(Self::act(
                            "GPU and Neural Engine",
                            "models-both",
                            both,
                            cx,
                            |this| this.choose_both_engines(true),
                        )),
                )
                .note("What the Seiza noise model and sharpen model run on. GPU and Neural Engine runs a model on both at once, which is faster. Bright star cores can differ by about 1% from a run on the GPU alone, and two runs can differ slightly from each other.")
                .note("After you change this, a picture's noise and sharpen steps run again the next time its tools run."),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_settings_are_kept_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("models.json");
        // Nothing kept yet, or a file that is not settings: the GPU alone.
        assert_eq!(ModelSettings::read(&path), ModelSettings::default());
        assert!(!ModelSettings::default().both_engines);
        let chosen = ModelSettings { both_engines: true };
        chosen.write(&path).unwrap();
        assert_eq!(ModelSettings::read(&path), chosen);
        std::fs::write(&path, "{}").unwrap();
        assert!(!ModelSettings::read(&path).both_engines);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(ModelSettings::read(&path), ModelSettings::default());
    }
}
