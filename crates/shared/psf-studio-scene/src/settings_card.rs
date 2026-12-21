//! The list of a step's settings a steps video draws above its title: one
//! line for each setting, with its label, its value, and for a slider a
//! track with a mark where the value lies in the slider's range.
//!
//! The text is drawn with Seiza's drawing crate in Seiza's typeface, in
//! the colors of a video's title, so the list and the title look like one
//! block.

use image::{Rgb, Rgb32FImage, RgbImage};
use psf_studio_core::studio::{KeySetting, SettingState};
use seiza_draw::{draw_text, measure, Fonts, Mask};

/// The color of a line's text, which is the title's.
const TEXT: Rgb<u8> = Rgb([0xec, 0xf0, 0xf4]);
/// The color of the line a key frame changes, which is the title's rule's.
const CHANGING: Rgb<u8> = Rgb([0xae, 0xe8, 0xff]);
const HALO: Rgb<u8> = Rgb([0, 0, 0]);

/// A frame the list is drawn over: 8 bits a channel, or display values as
/// floats, where 1 is SDR white.
trait Canvas {
    fn lay(&mut self, mask: &Mask, color: Rgb<u8>, alpha: f32);
}

impl Canvas for RgbImage {
    fn lay(&mut self, mask: &Mask, color: Rgb<u8>, alpha: f32) {
        mask.composite(self, color, alpha);
    }
}

impl Canvas for Rgb32FImage {
    fn lay(&mut self, mask: &Mask, color: Rgb<u8>, alpha: f32) {
        mask.composite_display(self, color, alpha);
    }
}

/// One line of the list, as a frame shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CardLine {
    pub(crate) label: String,
    pub(crate) value: String,
    /// The widest text the value has in any frame, so the columns stay
    /// where they are while a value changes.
    widest: String,
    /// Where the value lies in its slider's range, from 0 to 1.
    pub(crate) place: Option<f32>,
    pub(crate) state: SettingState,
}

impl CardLine {
    /// The line of `setting` when the video is a `share` of the way to
    /// the key frame that lists it.
    pub(crate) fn of(setting: &KeySetting, share: f32) -> Self {
        let value = setting.value_at(share);
        let (from, to) = (setting.from.text(), setting.to.text());
        Self {
            label: setting.label.clone(),
            widest: if from.chars().count() > to.chars().count() {
                from
            } else {
                to
            },
            place: value.place(),
            value: value.text(),
            state: setting.state,
        }
    }
}

/// Draws the lists of a video whose frames are one size.
pub(crate) struct SettingsCard {
    fonts: Fonts<'static>,
    size: (usize, usize),
}

impl SettingsCard {
    /// The card for frames of `size` pixels, width then height.
    pub(crate) fn new(size: (usize, usize)) -> Result<Self, String> {
        Ok(Self {
            fonts: Fonts::load().map_err(|error| error.to_string())?,
            size,
        })
    }

    /// Draws `lines` at `alpha`, from 0 to 1, over a frame of 8 bits a
    /// channel.
    pub(crate) fn draw(&self, frame: &mut RgbImage, lines: &[CardLine], alpha: f32) {
        self.lay(frame, lines, alpha);
    }

    /// [`Self::draw`] over a frame of display values as floats, where 1 is
    /// SDR white. The list is laid at SDR white's level.
    pub(crate) fn draw_display(&self, frame: &mut Rgb32FImage, lines: &[CardLine], alpha: f32) {
        self.lay(frame, lines, alpha);
    }

    fn lay<C: Canvas>(&self, canvas: &mut C, lines: &[CardLine], alpha: f32) {
        let alpha = alpha.clamp(0.0, 1.0);
        if lines.is_empty() || alpha <= 0.0 {
            return;
        }
        let (width, height) = (self.size.0 as f64, self.size.1 as f64);
        // The title's own measures: its size, where it starts, and the
        // rule above it. The list ends a little above that rule.
        let title = (width.min(height) / 20.0).max(20.0);
        let left = (width.min(height) * 0.07).round();
        let rule = height * 0.86 - title * 1.2;
        let size = (title * 0.52).max(12.0);
        let pitch = size * 1.6;
        let bottom = rule - title * 0.45;
        let top = bottom - pitch * lines.len() as f64;
        let (regular, semibold) = (&self.fonts.regular, &self.fonts.semibold);
        let widest = |texts: &mut dyn Iterator<Item = (&str, bool)>| {
            texts
                .map(|(text, bold)| {
                    measure(if bold { semibold } else { regular }, size, 0.0, text).0
                })
                .fold(0.0_f64, f64::max)
        };
        let labels = widest(&mut lines.iter().map(|line| (line.label.as_str(), false)));
        let values = widest(&mut lines.iter().map(|line| (line.widest.as_str(), true)));
        let value_at = left + labels + size * 1.1;
        let track_at = value_at + values + size * 0.9;
        let track = size * 5.0;
        let halo = (size * 0.08).max(1.5);
        let right = (track_at + track + size).min(width);
        let pad = halo * 2.0 + 2.0;
        let origin = (
            ((left - pad).floor() as i64).max(0),
            ((top - pad).floor() as i64).max(0),
        );
        let across = ((right + pad).ceil() as i64).min(width as i64) - origin.0;
        let down = ((bottom + pad).ceil() as i64).min(height as i64) - origin.1;
        if across <= 0 || down <= 0 {
            return;
        }
        let new = || Mask::at(origin, across as usize, down as usize);
        // One mask for each look: the settings as they started, the
        // changed ones, the one that changes now, and the tracks.
        let (mut quiet, mut changed, mut changing, mut tracks) = (new(), new(), new(), new());
        let line_height = measure(regular, size, 0.0, "0").1;
        for (at, line) in lines.iter().enumerate() {
            let y = top + pitch * at as f64;
            let text_y = y + (pitch - line_height) / 2.0;
            let mask = match line.state {
                SettingState::AsStarted | SettingState::NotYet => &mut quiet,
                SettingState::Changed => &mut changed,
                SettingState::Changing => &mut changing,
            };
            draw_text(mask, regular, size, 0.0, (left, text_y), &line.label);
            draw_text(mask, semibold, size, 0.0, (value_at, text_y), &line.value);
            if let Some(place) = line.place {
                let middle = y + pitch / 2.0;
                tracks.stroke(
                    (track_at, middle),
                    (track_at + track, middle),
                    (size * 0.09).max(1.0),
                );
                mask.disc((track_at + track * f64::from(place), middle), size * 0.24);
            }
        }
        let mut all = new();
        for mask in [&quiet, &changed, &changing] {
            all.absorb(mask);
        }
        canvas.lay(&all.dilated(halo), HALO, 0.6 * alpha);
        canvas.lay(&tracks, TEXT, 0.4 * alpha);
        canvas.lay(&quiet, TEXT, 0.7 * alpha);
        canvas.lay(&changed, TEXT, alpha);
        canvas.lay(&changing, CHANGING, alpha);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::studio::SettingValue;

    fn slider(value: f64) -> SettingValue {
        SettingValue::Number {
            value,
            min: 0.0,
            max: 0.5,
            decimals: 2,
            unit: String::new(),
            signed: false,
            percent: false,
        }
    }

    fn setting(state: SettingState) -> KeySetting {
        KeySetting {
            label: "Sky floor".to_string(),
            from: slider(0.0),
            to: slider(0.06),
            state,
        }
    }

    #[test]
    fn a_line_shows_the_value_on_the_way_to_its_key_frame() {
        let changing = setting(SettingState::Changing);
        let half = CardLine::of(&changing, 0.5);
        assert_eq!(half.value, "0.03");
        assert_eq!(half.place, Some(0.06));
        assert_eq!(CardLine::of(&changing, 1.0).value, "0.06");
        // A change a later key frame makes still has its starting value,
        // and one made earlier its end.
        assert_eq!(
            CardLine::of(&setting(SettingState::NotYet), 1.0).value,
            "0.00"
        );
        assert_eq!(
            CardLine::of(&setting(SettingState::Changed), 0.0).value,
            "0.06"
        );
    }

    #[test]
    fn the_list_is_drawn_above_the_title_and_nowhere_else() {
        let card = SettingsCard::new((640, 360)).unwrap();
        let lines = [
            CardLine::of(&setting(SettingState::Changing), 0.5),
            CardLine::of(&setting(SettingState::AsStarted), 1.0),
        ];
        let mut frame = RgbImage::new(640, 360);
        card.draw(&mut frame, &lines, 1.0);
        let lit = |frame: &RgbImage| -> Vec<(u32, u32)> {
            frame
                .enumerate_pixels()
                .filter(|(_, _, pixel)| pixel.0 != [0, 0, 0])
                .map(|(x, y, _)| (x, y))
                .collect()
        };
        let drawn = lit(&frame);
        assert!(!drawn.is_empty());
        // The title's rule is at 0.86 of the height less 1.2 of its size.
        let rule = (360.0 * 0.86 - 20.0 * 1.2) as u32;
        assert!(
            drawn.iter().all(|(x, y)| *y < rule && *x < 320),
            "{drawn:?}"
        );
        // The line that changes is in the rule's color.
        assert!(frame.pixels().any(|pixel| pixel.0 == CHANGING.0));
        // Nothing is drawn at no opacity, and the same lines draw the
        // same frame over display values.
        let mut blank = RgbImage::new(640, 360);
        card.draw(&mut blank, &lines, 0.0);
        assert!(lit(&blank).is_empty());
        card.draw(&mut blank, &[], 1.0);
        assert!(lit(&blank).is_empty());
        let mut display = Rgb32FImage::new(640, 360);
        card.draw_display(&mut display, &lines, 1.0);
        assert!(display.pixels().any(|pixel| pixel.0[0] > 0.5));
    }
}
