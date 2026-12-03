//! The zoom buttons and keys: Fit, Fill and 100%, as Lightroom's Navigator
//! has them, with Lightroom Classic's keys.
//!
//! - **Fit** shows the whole picture in its pane; **Fill** fills the pane
//!   with it, so its longer side runs past the edges; **100%** draws one
//!   pixel of the picture on one pixel of the screen.
//! - **Z** goes between the fitted view chosen last, Fit or Fill, and the
//!   zoom chosen last, which starts as 100%: Lightroom's Toggle Zoom View.
//! - A **double click** on the canvas with the Pan tool goes to 100% at
//!   the point clicked, and the next one goes back to the view before it.
//! - **Command-Option-0** (Control-Alt-0) is 100%, **Command-=** zooms in
//!   and **Command-minus** zooms out.

use super::Studio;
use gpui::Keystroke;

/// The fitted view **Z** goes back to: the one chosen last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Fitted {
    #[default]
    Fit,
    Fill,
}

/// What the zoom keys do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ZoomKey {
    /// Between the fitted view and the zoom chosen last.
    Toggle,
    /// The whole picture in its pane.
    Fit,
    /// The pane filled with the picture.
    Fill,
    /// One pixel of the picture on one pixel of the screen.
    Hundred,
    In,
    Out,
}

/// How much one press of a zoom key changes the zoom.
const ZOOM_STEP: f64 = 1.5;

/// Two zooms as near as makes no difference to the eye or to a button
/// that shows which one is in force.
fn same_zoom(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-3 * a.abs().max(b.abs()).max(1e-9)
}

/// The zoom key a keystroke is, if it is one. A bare Z, so Command-Z stays
/// Undo; the others with Command or Control.
pub(super) fn zoom_key(keystroke: &Keystroke) -> Option<ZoomKey> {
    let modifiers = &keystroke.modifiers;
    let command = modifiers.platform || modifiers.control;
    match keystroke.key.as_str() {
        "z" if !command && !modifiers.alt && !modifiers.shift => Some(ZoomKey::Toggle),
        // Option-0 types "º" on a Mac's keyboard.
        "0" | "º" if command && modifiers.alt => Some(ZoomKey::Hundred),
        "1" if command && !modifiers.alt && !modifiers.shift => Some(ZoomKey::Hundred),
        // Shift-0 types ")".
        "0" | ")" if command && modifiers.shift => Some(ZoomKey::Fill),
        "0" if command => Some(ZoomKey::Fit),
        "=" | "+" if command => Some(ZoomKey::In),
        "-" if command => Some(ZoomKey::Out),
        _ => None,
    }
}

impl Studio {
    /// Shows the whole picture in its pane.
    pub(super) fn zoom_fit(&mut self) {
        self.fitted = Fitted::Fit;
        self.canvas.edit(|canvas| canvas.fit());
    }

    /// Fills the pane with the picture.
    pub(super) fn zoom_fill(&mut self) {
        self.fitted = Fitted::Fill;
        self.canvas.edit(|canvas| canvas.fill());
    }

    /// Draws the picture at `zoom` about the middle of the view, and keeps
    /// it as the zoom **Z** comes back to.
    pub(super) fn zoom_to(&mut self, zoom: f64) {
        let zoom = self.canvas.edit(|canvas| {
            canvas.view.zoom = canvas.allowed_zoom(zoom);
            canvas.view.zoom
        });
        self.zoomed = zoom;
    }

    /// Which of the zoom buttons is in force: Fit, Fill, 100%.
    pub(super) fn zoom_in_force(&self) -> [bool; 3] {
        let (zoom, fit, fill) = self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            (canvas.view.zoom, canvas.fit_zoom(), canvas.fill_zoom())
        });
        [
            same_zoom(zoom, fit),
            same_zoom(zoom, fill) && !same_zoom(fit, fill),
            same_zoom(zoom, 1.0),
        ]
    }

    /// Goes between the fitted view chosen last and the zoom chosen last.
    pub(super) fn toggle_zoom(&mut self) {
        let (zoom, home) = self.canvas.read(|shared| {
            let canvas = &shared.canvas;
            (
                canvas.view.zoom,
                match self.fitted {
                    Fitted::Fit => canvas.fit_zoom(),
                    Fitted::Fill => canvas.fill_zoom(),
                },
            )
        });
        if same_zoom(zoom, home) {
            // A zoom that is the fitted view itself would go nowhere.
            let to = if same_zoom(self.zoomed, home) {
                1.0
            } else {
                self.zoomed
            };
            self.zoom_to(to);
        } else {
            self.zoomed = zoom;
            match self.fitted {
                Fitted::Fit => self.canvas.edit(|canvas| canvas.fit()),
                Fitted::Fill => self.canvas.edit(|canvas| canvas.fill()),
            }
        }
    }

    /// What a double click on the canvas at the document point `at` does.
    /// From any other zoom it goes to 100% with `at` staying under the
    /// pointer, and keeps the view it left. At 100% it goes back to that
    /// view, zoom and place, or to the fitted view when there is none.
    pub(super) fn double_click_zoom(&mut self, at: [f64; 2]) {
        let (zoom, center) = self
            .canvas
            .read(|shared| (shared.canvas.view.zoom, shared.canvas.view.center));
        if !same_zoom(zoom, 1.0) {
            self.before_hundred = Some((zoom, center));
            self.canvas.edit(|canvas| canvas.zoom_about(at, 1.0 / zoom));
            self.zoomed = 1.0;
            return;
        }
        match self.before_hundred.take() {
            Some((before, center)) if !same_zoom(before, 1.0) => {
                self.canvas.edit(|canvas| {
                    canvas.view.zoom = canvas.allowed_zoom(before);
                    canvas.view.center = center;
                });
            }
            _ => match self.fitted {
                Fitted::Fit => self.canvas.edit(|canvas| canvas.fit()),
                Fitted::Fill => self.canvas.edit(|canvas| canvas.fill()),
            },
        }
    }

    /// Does what a zoom key asks. Returns whether the keystroke was one.
    pub(super) fn press_zoom_key(&mut self, keystroke: &Keystroke) -> bool {
        let Some(key) = zoom_key(keystroke) else {
            return false;
        };
        match key {
            ZoomKey::Toggle => self.toggle_zoom(),
            ZoomKey::Fit => self.zoom_fit(),
            ZoomKey::Fill => self.zoom_fill(),
            ZoomKey::Hundred => self.zoom_to(1.0),
            ZoomKey::In | ZoomKey::Out => {
                let now = self.canvas.read(|shared| shared.canvas.view.zoom);
                self.zoom_to(if key == ZoomKey::In {
                    now * ZOOM_STEP
                } else {
                    now / ZOOM_STEP
                });
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &'static str) -> Keystroke {
        Keystroke::parse(text).unwrap()
    }

    #[test]
    fn the_zoom_keys_are_lightrooms() {
        assert_eq!(zoom_key(&key("z")), Some(ZoomKey::Toggle));
        // Command-Z is Undo, and Shift-Z is no zoom key.
        assert_eq!(zoom_key(&key("cmd-z")), None);
        assert_eq!(zoom_key(&key("shift-z")), None);
        assert_eq!(zoom_key(&key("cmd-alt-0")), Some(ZoomKey::Hundred));
        assert_eq!(zoom_key(&key("ctrl-alt-0")), Some(ZoomKey::Hundred));
        // Fit, Fill and 100% as Photoshop has them.
        assert_eq!(zoom_key(&key("cmd-0")), Some(ZoomKey::Fit));
        assert_eq!(zoom_key(&key("cmd-shift-0")), Some(ZoomKey::Fill));
        assert_eq!(zoom_key(&key("cmd-1")), Some(ZoomKey::Hundred));
        assert_eq!(zoom_key(&key("1")), None);
        assert_eq!(zoom_key(&key("cmd-=")), Some(ZoomKey::In));
        assert_eq!(zoom_key(&key("cmd--")), Some(ZoomKey::Out));
        assert_eq!(zoom_key(&key("-")), None);
    }

    #[test]
    fn zooms_a_hair_apart_are_the_same_button() {
        assert!(same_zoom(1.0, 1.0004));
        assert!(!same_zoom(1.0, 1.01));
        assert!(same_zoom(0.0989, 0.09891));
    }
}
