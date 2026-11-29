//! What Studio remembers about its canvas, in `canvas.json` in its
//! settings folder.
//!
//! The canvas holds each input's samples on the GPU as half floats, which
//! keep about three significant digits. That is finer than a display
//! shows, but a steep stretch of faint sky spreads the few distinct levels
//! apart, which shows in the histogram as spikes in a pattern. A person can
//! have the canvas hold 32-bit floats instead, at twice the memory. The
//! choice is kept for the next start and applied at once: the canvas makes
//! its tiles again.

use super::panes::PANE;
use super::{servers, Studio};
use gpui::{div, prelude::*, rgb, Context};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The canvas's settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CanvasSettings {
    /// Whether the canvas holds its samples as 32-bit floats.
    #[serde(default)]
    pub float_tiles: bool,
}

fn file() -> PathBuf {
    servers::settings_folder().join("canvas.json")
}

impl CanvasSettings {
    /// The settings kept, or the defaults when none are or they cannot be
    /// read.
    pub(super) fn load() -> Self {
        Self::read(&file())
    }

    fn read(path: &std::path::Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn write(self, path: &std::path::Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(&self).map_err(|error| error.to_string())?;
        // Written beside the file and renamed, so a stop part way leaves
        // the old settings.
        let partial = path.with_extension("json.partial");
        std::fs::write(&partial, text)
            .and_then(|()| std::fs::rename(&partial, path))
            .map_err(|error| error.to_string())
    }
}

impl Studio {
    /// Whether the canvas holds 32-bit samples now.
    pub(super) fn canvas_is_float(&self) -> bool {
        self.canvas.read(|shared| shared.readout.float_tiles)
    }

    /// Keeps the choice of sample precision, and has the canvas make its
    /// tiles again at it now.
    pub(super) fn choose_float_tiles(&mut self, float_tiles: bool) {
        self.canvas_settings.float_tiles = float_tiles;
        self.canvas
            .0
             .0
            .lock()
            .expect("canvas state")
            .float_tiles_wanted = Some(float_tiles);
        // What was sampled at the other precision is sampled again.
        self.source_generation += 1;
        self.refresh_canvas();
        if let Err(error) = self.canvas_settings.write(&file()) {
            self.say(&format!("The canvas setting was not saved: {error}"));
        }
    }

    /// The Settings page's Canvas block: the precision the canvas holds
    /// samples at.
    pub(super) fn canvas_settings_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let chosen = self.canvas_settings.float_tiles;
        let now = self.canvas_is_float();
        let state = match (chosen, now) {
            (true, true) => "The canvas holds 32-bit samples.",
            (false, false) => "The canvas holds 16-bit samples.",
            // Asked for, and either not made yet or not possible here.
            (true, false) => "The canvas holds 16-bit samples. If it stays so, this computer's graphics cannot draw 32-bit samples.",
            (false, true) => "The canvas is changing to 16-bit samples.",
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded_md()
            .bg(rgb(PANE))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Canvas"),
            )
            .child(Self::field(
                "Samples",
                Self::segmented()
                    .child(Self::act("16-bit", "canvas-half", !chosen, cx, |this| {
                        this.choose_float_tiles(false)
                    }))
                    .child(Self::act("32-bit", "canvas-float", chosen, cx, |this| {
                        this.choose_float_tiles(true)
                    })),
            ))
            .child(Self::note(state))
            .child(Self::note(
                "16-bit samples keep about three significant digits, which is finer than a display shows; the histogram is smoothed to hide the steps a steep stretch leaves between them. 32-bit samples take twice the graphics memory and show every sample as the picture has it. Exports always use the picture's full precision.",
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_canvas_settings_are_kept_and_read_back() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings").join("canvas.json");
        // Nothing kept yet, or a file that is not settings: the defaults.
        assert_eq!(CanvasSettings::read(&path), CanvasSettings::default());
        assert!(!CanvasSettings::default().float_tiles);
        let chosen = CanvasSettings { float_tiles: true };
        chosen.write(&path).unwrap();
        assert_eq!(CanvasSettings::read(&path), chosen);
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(CanvasSettings::read(&path), CanvasSettings::default());
    }
}
