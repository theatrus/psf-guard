//! What Studio remembers about its canvas and its window, in `canvas.json`
//! in its settings folder: the precision the canvas holds samples at, the
//! widths a person dragged the panes to, the color space of a PNG or JPEG
//! export, and the format and app of Open in external editor
//! ([`super::editor`]).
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
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct CanvasSettings {
    /// Whether the canvas holds its samples as 32-bit floats.
    #[serde(default)]
    pub float_tiles: bool,
    /// The right pane's width, once a person has dragged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_width: Option<f32>,
    /// The left pane's width, once a person has dragged it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tree_width: Option<f32>,
    /// The color space a PNG or a JPEG is exported in.
    #[serde(default)]
    pub export_space: ExportSpace,
    /// The format Open in external editor writes a picture in.
    #[serde(default)]
    pub editor_format: super::editor::EditorFormat,
    /// The app Open in external editor opens a file in: on macOS an
    /// application's `.app`, elsewhere a program. `None` for the file's
    /// default app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor_app: Option<PathBuf>,
}

/// The color space a PNG or a JPEG is exported in. A TIFF, FITS or XISF
/// keeps the working space, and an AVIF is Rec. 2020 with PQ.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum ExportSpace {
    /// The gamut of Apple's displays and most wide-gamut ones.
    #[default]
    DisplayP3,
    /// The narrowest: what a program that ignores color profiles assumes.
    Srgb,
    /// The working space's primaries, wider than any display shows.
    Rec2020,
}

impl ExportSpace {
    pub(super) const ALL: [Self; 3] = [Self::DisplayP3, Self::Srgb, Self::Rec2020];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::DisplayP3 => "Display P3",
            Self::Srgb => "sRGB",
            Self::Rec2020 => "Rec. 2020",
        }
    }

    /// The space as the shared export writer takes it.
    pub(super) fn space(self) -> psf_studio_render::WorkingSpace {
        use psf_studio_render::WorkingSpace;
        match self {
            Self::DisplayP3 => WorkingSpace::DisplayP3,
            Self::Srgb => WorkingSpace::Srgb,
            Self::Rec2020 => WorkingSpace::Rec2020,
        }
    }
}

/// The narrowest the right pane goes, and the most of the window it takes.
const NARROWEST_PANEL: f32 = 280.0;
const WIDEST_SHARE: f32 = 0.5;

/// A width for the right pane that a drag asks for, kept between the
/// narrowest its controls fit in and half the window.
pub(super) fn panel_width_for(asked: f32, window: f32) -> f32 {
    let widest = (window * WIDEST_SHARE).max(NARROWEST_PANEL);
    if asked.is_finite() {
        asked.clamp(NARROWEST_PANEL, widest)
    } else {
        NARROWEST_PANEL
    }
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

    fn write(&self, path: &std::path::Path) -> Result<(), String> {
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
    /// Writes the settings for the next start. `what` begins the message
    /// that says they were not saved, such as "The canvas setting".
    pub(super) fn keep_canvas_settings(&mut self, what: &str) {
        if let Err(error) = self.canvas_settings.write(&file()) {
            self.say(&format!("{what} was not saved: {error}"));
        }
    }

    /// Keeps the two panes' widths for the next start.
    pub(super) fn keep_panel_width(&mut self) {
        self.canvas_settings.panel_width = Some(self.panel_width);
        self.canvas_settings.tree_width = Some(self.tree_width);
        self.keep_canvas_settings("The pane's width");
    }

    /// The right edge of the left pane: a drag of it sets that pane's
    /// width.
    pub(super) fn tree_edge(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Self::pane_edge("tree-edge", "left", super::Drag::Tree, cx)
    }

    /// The left edge of the right pane: a drag of it sets the pane's
    /// width.
    pub(super) fn panel_edge(&self, cx: &mut Context<Self>) -> impl IntoElement {
        Self::pane_edge("panel-edge", "right", super::Drag::Panel, cx)
    }

    /// The edge of a pane that a drag moves.
    fn pane_edge(
        id: &'static str,
        side: &'static str,
        drag: super::Drag,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(id)
            .flex_none()
            .w(gpui::px(5.0))
            .h_full()
            .cursor_col_resize()
            .bg(rgb(super::panes::BACKGROUND))
            .hover(|edge| edge.bg(rgb(super::panes::SELECTED)))
            .role(gpui::Role::Splitter)
            .aria_label(format!("Width of the {side} pane"))
            .tooltip(super::top_bar::tip(
                "Pane width",
                format!("Drag to make the {side} pane wider or narrower."),
            ))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.drag = Some(drag);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
    }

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
        self.keep_canvas_settings("The canvas setting");
    }

    /// Keeps the color space PNGs and JPEGs are exported in.
    pub(super) fn choose_export_space(&mut self, space: ExportSpace) {
        self.canvas_settings.export_space = space;
        self.keep_canvas_settings("The export setting");
    }

    /// The Settings page's Export block: the color space of a PNG or a
    /// JPEG.
    pub(super) fn export_settings_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let chosen = self.canvas_settings.export_space;
        let mut choices = Self::segmented();
        for (index, space) in ExportSpace::ALL.into_iter().enumerate() {
            choices = choices.child(Self::act(
                space.label(),
                ("export-space", index),
                space == chosen,
                cx,
                move |this| this.choose_export_space(space),
            ));
        }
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
                    .child("Export"),
            )
            .child(Self::field("PNG and JPEG color space", choices))
            .child(Self::note(
                "A PNG or a JPEG is written in this color space, with its color profile, so other programs show its colors as Studio does. Display P3 holds more saturated colors than sRGB and is what most wide-gamut displays show. Rec. 2020 holds every color the picture has; few displays show all of it. Choose sRGB for a program or a website that ignores color profiles. A color outside the space keeps its brightness and hue and loses saturation. A TIFF, FITS or XISF keeps Studio's working space, and an AVIF is Rec. 2020.",
            ))
    }

    /// The Settings page's Canvas block: the precision of the canvas's
    /// samples.
    pub(super) fn canvas_settings_block(&self, cx: &mut Context<Self>) -> gpui::Div {
        let chosen = self.canvas_settings.float_tiles;
        let now = self.canvas_is_float();
        let state = match (chosen, now) {
            (true, true) => "The canvas uses 32-bit samples.",
            (false, false) => "The canvas uses 16-bit samples.",
            // Asked for, and either not made yet or not possible here.
            (true, false) => "The canvas uses 16-bit samples. If this message stays, this computer's graphics cannot draw 32-bit samples.",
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
        let chosen = CanvasSettings {
            float_tiles: true,
            panel_width: Some(412.0),
            tree_width: Some(360.0),
            export_space: ExportSpace::Rec2020,
            editor_format: super::super::editor::EditorFormat::Xisf,
            editor_app: Some(PathBuf::from("/Applications/PixInsight/PixInsight.app")),
        };
        chosen.write(&path).unwrap();
        assert_eq!(CanvasSettings::read(&path), chosen);
        // Settings kept before the external editor's choices write a
        // 16-bit TIFF and open it in its default app.
        std::fs::write(&path, r#"{"float_tiles":true}"#).unwrap();
        let before = CanvasSettings::read(&path);
        assert_eq!(before.editor_format, Default::default());
        assert_eq!(before.editor_app, None);
        // Settings kept before exports had a color space export Display P3.
        std::fs::write(&path, r#"{"float_tiles":true}"#).unwrap();
        assert_eq!(
            CanvasSettings::read(&path).export_space,
            ExportSpace::DisplayP3
        );
        assert_eq!(ExportSpace::default().label(), "Display P3");
        assert_eq!(
            serde_json::to_string(&ExportSpace::ALL).unwrap(),
            r#"["display-p3","srgb","rec2020"]"#
        );
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(CanvasSettings::read(&path), CanvasSettings::default());
        // A dragged width stays between the narrowest and half the window.
        assert_eq!(panel_width_for(400.0, 1600.0), 400.0);
        assert_eq!(panel_width_for(100.0, 1600.0), NARROWEST_PANEL);
        assert_eq!(panel_width_for(1500.0, 1600.0), 800.0);
        assert_eq!(panel_width_for(900.0, 400.0), NARROWEST_PANEL);
        assert_eq!(panel_width_for(f32::NAN, 1600.0), NARROWEST_PANEL);
    }
}
