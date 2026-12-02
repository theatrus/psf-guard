//! The keys PSF Studio shares with Lightroom Classic's Develop module, and
//! a few of its own, for the canvas and the tree. A text field takes its
//! keys first, so none of these fires while a person types.
//!
//! | Key | What it does |
//! |---|---|
//! | V, R, Q, K, M | The Pan, Crop, Heal, mask Brush and Gradient tools |
//! | Space, held | Pans with any tool in hand |
//! | J | Shows or hides clipping |
//! | L | The loupe |
//! | H | HDR on or off |
//! | \ | The wipe between before and the selected row |
//! | Y | Before, the selected row and the picture, side by side |
//! | Tab | Hides or shows the tree and the inspector |
//! | F | Full screen |
//! | F11 | Opens the second window, or closes it (macOS) |
//! | 1 to 9, 0 | The mask brush's opacity: 10% to 90%, and 100% |
//! | Up, Down | Selects the row above or below in the tree |
//! | Delete | Removes the selected step |
//! | Command-' | Save as a variant |
//!
//! Lightroom's L is Lights Out and its H hides pins; PSF Studio has
//! neither, so those two letters are its own.

use super::{Studio, Tool};
use crate::studio_model::{tree_rows, Row, Split};
use gpui::{Keystroke, Window};

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shortcut {
    Tool(Tool),
    Clipping,
    Loupe,
    Hdr,
    /// The wipe between before and the selected row, or back.
    Wipe,
    /// Before, the selected row and the picture, or back.
    SideBySide,
    Panels,
    FullScreen,
    /// Opens the second window, or closes it.
    SecondWindow,
    /// The mask brush's opacity, from 0.1 to 1.
    BrushOpacity(f32),
    /// The row above (`false`) or below in the tree.
    Row(bool),
    RemoveStep,
    Variant,
}

/// The shortcut a keystroke is, if it is one.
pub(super) fn shortcut(keystroke: &Keystroke) -> Option<Shortcut> {
    let modifiers = &keystroke.modifiers;
    let command = modifiers.platform || modifiers.control;
    let key = keystroke.key.as_str();
    if command {
        return match key {
            "'" if !modifiers.alt && !modifiers.shift => Some(Shortcut::Variant),
            _ => None,
        };
    }
    if modifiers.alt || modifiers.shift || modifiers.function {
        return None;
    }
    Some(match key {
        "v" => Shortcut::Tool(Tool::Pan),
        "r" => Shortcut::Tool(Tool::Crop),
        "q" => Shortcut::Tool(Tool::Heal),
        "k" => Shortcut::Tool(Tool::Brush),
        "m" => Shortcut::Tool(Tool::Gradient),
        "j" => Shortcut::Clipping,
        "l" => Shortcut::Loupe,
        "h" => Shortcut::Hdr,
        "\\" => Shortcut::Wipe,
        "y" => Shortcut::SideBySide,
        "tab" => Shortcut::Panels,
        "f" => Shortcut::FullScreen,
        "f11" => Shortcut::SecondWindow,
        "0" => Shortcut::BrushOpacity(1.0),
        "up" => Shortcut::Row(false),
        "down" => Shortcut::Row(true),
        "delete" | "backspace" => Shortcut::RemoveStep,
        digit if digit.len() == 1 && ("1"..="9").contains(&digit) => {
            Shortcut::BrushOpacity(digit.parse::<f32>().ok()? / 10.0)
        }
        _ => return None,
    })
}

impl Studio {
    /// Does what a shortcut asks. Returns whether the keystroke was one
    /// that did something, so the key goes no further.
    pub(super) fn press_shortcut(&mut self, keystroke: &Keystroke, window: &mut Window) -> bool {
        let Some(shortcut) = shortcut(keystroke) else {
            return false;
        };
        match shortcut {
            Shortcut::Tool(tool) => match self.tool_unavailable(tool) {
                Some(why) => self.say(why),
                None => self.pick_tool(tool),
            },
            Shortcut::Clipping => {
                self.canvas
                    .edit(|canvas| canvas.show_clipping = !canvas.show_clipping);
            }
            Shortcut::Loupe => self.set_loupe(!self.loupe_on),
            Shortcut::Hdr => self.set_hdr(self.document.headroom.is_none()),
            Shortcut::Wipe => self.toggle_split(Split::Wipe),
            Shortcut::SideBySide => self.toggle_split(Split::BeforeAndAfter),
            Shortcut::Panels => self.panels_hidden = !self.panels_hidden,
            Shortcut::FullScreen => window.toggle_fullscreen(),
            #[cfg(target_os = "macos")]
            Shortcut::SecondWindow => self.second.wanted = Some(!self.second.open()),
            #[cfg(not(target_os = "macos"))]
            Shortcut::SecondWindow => return false,
            Shortcut::BrushOpacity(opacity) => {
                // The digits are the brush's while it is in hand.
                if self.tool != Tool::Brush {
                    return false;
                }
                self.brush_opacity = opacity;
            }
            Shortcut::Row(below) => self.select_beside(below),
            Shortcut::RemoveStep => {
                let step = match &self.selected {
                    Row::InputStep { channel, step } => Some((*step, Row::Input(channel.clone()))),
                    Row::LayerStep { layer, step } => Some((*step, Row::Layer(*layer))),
                    Row::Finish(step) => Some((*step, Row::Combined)),
                    _ => None,
                };
                // Only a step: a layer or an input takes a deliberate
                // click on Remove.
                let Some((step, after)) = step else {
                    return false;
                };
                self.document.remove_step(step);
                self.select(after);
            }
            Shortcut::Variant => {
                if let Err(why) = self.save_as_variant() {
                    self.say(&why);
                }
            }
        }
        self.refresh_canvas();
        true
    }

    /// Goes to `split`, or from it back to the split before.
    fn toggle_split(&mut self, split: Split) {
        if self.split == split {
            let back = self.split_before.take().unwrap_or_default();
            self.set_split(back);
        } else {
            self.split_before = Some(self.split);
            self.set_split(split);
        }
    }

    /// Selects the row above or below the selected one, as the tree lists
    /// them. At either end the selection stays.
    fn select_beside(&mut self, below: bool) {
        let rows = tree_rows(&self.document, &self.selected, &self.folds);
        let Some(at) = rows.iter().position(|listed| listed.row == self.selected) else {
            return;
        };
        let next = if below {
            at + 1
        } else {
            match at.checked_sub(1) {
                Some(next) => next,
                None => return,
            }
        };
        if let Some(listed) = rows.get(next) {
            self.select(listed.row.clone());
        }
    }

    /// Space held down pans with any tool in hand: the tool comes back
    /// when the key is let go ([`Self::release_space`]). Returns whether
    /// the keystroke was Space.
    pub(super) fn press_space(&mut self, keystroke: &Keystroke) -> bool {
        let modifiers = &keystroke.modifiers;
        if keystroke.key != "space" || modifiers.platform || modifiers.control || modifiers.alt {
            return false;
        }
        // Not in the middle of a stroke, and once for a key that repeats.
        if self.space_tool.is_none() && self.drag.is_none() && self.tool != Tool::Pan {
            self.space_tool = Some(self.tool);
            self.tool = Tool::Pan;
        }
        true
    }

    /// Gives back the tool Space took. Returns whether it had one.
    pub(super) fn release_space(&mut self, keystroke: &Keystroke) -> bool {
        if keystroke.key != "space" {
            return false;
        }
        match self.space_tool.take() {
            Some(tool) => {
                self.tool = tool;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &'static str) -> Option<Shortcut> {
        shortcut(&Keystroke::parse(text).unwrap())
    }

    #[test]
    fn the_tool_keys_are_lightrooms() {
        assert_eq!(key("r"), Some(Shortcut::Tool(Tool::Crop)));
        assert_eq!(key("q"), Some(Shortcut::Tool(Tool::Heal)));
        assert_eq!(key("k"), Some(Shortcut::Tool(Tool::Brush)));
        assert_eq!(key("m"), Some(Shortcut::Tool(Tool::Gradient)));
        assert_eq!(key("v"), Some(Shortcut::Tool(Tool::Pan)));
        assert_eq!(key("j"), Some(Shortcut::Clipping));
        assert_eq!(key("\\"), Some(Shortcut::Wipe));
        assert_eq!(key("y"), Some(Shortcut::SideBySide));
        assert_eq!(key("tab"), Some(Shortcut::Panels));
        assert_eq!(key("f"), Some(Shortcut::FullScreen));
        assert_eq!(key("f11"), Some(Shortcut::SecondWindow));
    }

    #[test]
    fn a_letter_with_command_is_left_for_the_menus() {
        assert_eq!(key("cmd-r"), None);
        assert_eq!(key("cmd-f"), None);
        assert_eq!(key("shift-r"), None);
        assert_eq!(key("cmd-'"), Some(Shortcut::Variant));
    }

    #[test]
    fn the_digits_set_the_brushs_opacity() {
        assert_eq!(key("1"), Some(Shortcut::BrushOpacity(0.1)));
        assert_eq!(key("5"), Some(Shortcut::BrushOpacity(0.5)));
        assert_eq!(key("0"), Some(Shortcut::BrushOpacity(1.0)));
        // Command-Option-0 is the zoom's, not the brush's.
        assert_eq!(key("cmd-alt-0"), None);
    }
}
