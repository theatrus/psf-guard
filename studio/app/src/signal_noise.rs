//! Signal to noise on the canvas: the map of one stack's ratio in false
//! color over the panes, its legend, and the stacks' numbers under the
//! loupe.
//!
//! What a stack's sky and noise are, and how the map is drawn, is in
//! `psf-studio-scene`'s `signal_map.rs`. They are measured on a thread of
//! their own when a store is shown, and the map is added to the pictures
//! the canvas draws, not to the document's scenes: the histogram, the
//! loupe's colors and an export are the picture's own.

use super::panes::{PANE, QUIET};
use super::{SliderId, Studio};
use crate::store_tiles::{Bands, StoreTiles};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context};
use psf_studio_scene::signal_map::{self, StackNoise};
use seiza_compose::picture::FinishStep;
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};

/// How much of the picture the map covers when it is first shown: the
/// picture's shapes still show through it.
pub(super) const MAP_STRENGTH: f32 = 0.75;

/// The width of the legend's scale.
const SCALE_WIDTH: f32 = 300.0;
/// The strips the legend's scale is drawn in.
const SCALE_STRIPS: usize = 75;

/// The map the canvas draws over each pane.
pub struct SignalMap {
    /// Different for every map, so the canvas packs its scenes again.
    pub version: u64,
    pub step: FinishStep,
}

/// The stacks the loupe reads beside the picture's own pixels.
pub struct LoupeStacks {
    pub store: Arc<StoreTiles>,
    pub stacks: Vec<StackNoise>,
}

/// The measuring of a store's stacks: done once `stacks` is set.
pub(super) struct NoiseTask {
    store: Arc<StoreTiles>,
    stacks: OnceLock<Vec<StackNoise>>,
}

/// What a person chose of the map.
pub(super) struct SignalView {
    pub on: bool,
    /// The stack mapped, or `None` until one is picked: the picture's
    /// luminance, or its first stack.
    pub input: Option<String>,
    pub strength: f32,
    /// Counts the maps, for [`SignalMap::version`].
    version: u64,
}

impl Default for SignalView {
    fn default() -> Self {
        Self {
            on: false,
            input: None,
            strength: MAP_STRENGTH,
            version: 0,
        }
    }
}

/// The stack mapped: the one picked, else the luminance, else the first.
fn mapped<'a>(stacks: &'a [StackNoise], picked: Option<&str>) -> Option<&'a StackNoise> {
    let named = |name: &str| stacks.iter().find(|stack| stack.input == name);
    picked
        .and_then(named)
        .or_else(|| named("luminance"))
        .or_else(|| stacks.first())
}

/// A ratio as the loupe shows it: to a tenth while that says something.
pub(super) fn ratio_words(ratio: f32) -> String {
    if ratio.abs() < 99.95 {
        format!("{ratio:.1}")
    } else {
        format!("{ratio:.0}")
    }
}

/// A stack's sample as the loupe shows it, whatever the stack's scale.
pub(super) fn sample_words(sample: f32) -> String {
    match sample.abs() {
        size if size >= 1000.0 => format!("{sample:.0}"),
        size if size >= 10.0 => format!("{sample:.1}"),
        size if size >= 1.0 => format!("{sample:.3}"),
        _ => format!("{sample:.5}"),
    }
}

/// The largest difference between the channels of a sky that counts as
/// neutral, in a picture whose white is 1: about two levels of an 8-bit
/// file.
const NEUTRAL: f32 = 0.008;

/// What the histogram's block says of the picture's sky.
pub(super) fn sky_words(sky: [f32; 3]) -> String {
    let [red, green, blue] = sky;
    let most = red.max(green).max(blue);
    let range = most - red.min(green).min(blue);
    let cast = if range <= NEUTRAL {
        "neutral".to_string()
    } else {
        let (hue, _, _) = crate::studio_model::hue_of(sky);
        let name = ["red", "yellow", "green", "cyan", "blue", "magenta"]
            [((hue / 60.0).round() as usize) % 6];
        format!("leans {name}")
    };
    format!("Sky {red:.3} {green:.3} {blue:.3}, {cast}")
}

impl Studio {
    /// Measures the sky and the noise of the stacks in `bands`, on a
    /// thread of its own.
    pub(super) fn measure_noise(&mut self, bands: &Arc<Bands>) {
        self.noise_shown = false;
        self.noise = bands.store.clone().map(|store| {
            Arc::new(NoiseTask {
                store,
                stacks: OnceLock::new(),
            })
        });
        if let Some(task) = self.noise.clone() {
            let bands = bands.clone();
            let spawned = std::thread::Builder::new()
                .name("stack noise".into())
                .spawn(move || {
                    let started = std::time::Instant::now();
                    let _ = task.stacks.set(signal_map::stack_noise(&bands));
                    if super::timing() {
                        eprintln!(
                            "noise: measured the stacks in {:.1} ms",
                            started.elapsed().as_secs_f64() * 1e3
                        );
                    }
                });
            if spawned.is_err() {
                self.noise = None;
            }
        }
        self.refresh_signal();
    }

    /// The stacks with their sky and noise, once they are measured.
    pub(super) fn stack_noise(&self) -> Option<&[StackNoise]> {
        self.noise.as_ref()?.stacks.get().map(Vec::as_slice)
    }

    /// Whether the stacks are still being measured.
    pub(super) fn measuring_noise(&self) -> bool {
        self.noise
            .as_ref()
            .is_some_and(|task| task.stacks.get().is_none())
    }

    /// Draws the map and reads the stacks under the loupe once the store's
    /// stacks are measured. Whether anything changed.
    pub(super) fn follow_noise(&mut self) -> bool {
        // The canvas marks one thing at a time: the map goes off when
        // clipping, the HDR range or the gamut is marked after it.
        let marked = self.canvas.read(|shared| {
            shared.canvas.show_clipping
                || shared.canvas.show_hdr_range
                || shared.canvas.show_gamut.is_some()
        });
        if marked && self.signal.on {
            self.signal.on = false;
            self.refresh_signal();
            return true;
        }
        if self.noise_shown || self.stack_noise().is_none() {
            return false;
        }
        self.noise_shown = true;
        self.refresh_signal();
        true
    }

    /// Shows the map over the picture, or takes it off.
    pub(super) fn show_signal_map(&mut self, on: bool) {
        self.signal.on = on;
        if on {
            self.canvas.edit(|canvas| {
                canvas.show_clipping = false;
                canvas.show_hdr_range = false;
                canvas.show_gamut = None;
            });
        }
        self.refresh_signal();
    }

    /// Shows the stacks' numbers in the loupe, or hides them. Showing them
    /// turns the loupe on.
    pub(super) fn show_loupe_numbers(&mut self, on: bool) {
        self.loupe_numbers = on;
        if on && !self.loupe_on {
            self.set_loupe(true);
        }
        self.refresh_signal();
    }

    /// Gives the canvas the map and the loupe's stacks as they now are.
    pub(super) fn refresh_signal(&mut self) {
        self.signal.version += 1;
        let version = self.signal.version;
        let stacks = self.stack_noise().unwrap_or_default();
        let map = self
            .signal
            .on
            .then(|| mapped(stacks, self.signal.input.as_deref()))
            .flatten()
            .and_then(|stack| signal_map::map_step(stack, self.signal.strength))
            .map(|step| Arc::new(SignalMap { version, step }));
        let loupe = self
            .noise
            .as_ref()
            .filter(|_| self.loupe_numbers && !stacks.is_empty())
            .map(|task| {
                Arc::new(LoupeStacks {
                    store: task.store.clone(),
                    stacks: stacks.to_vec(),
                })
            });
        self.canvas.edit(|canvas| {
            canvas.signal_map = map;
            canvas.loupe_stacks = loupe;
        });
    }

    /// The map's legend, in the canvas's bottom left corner: the stack it
    /// shows, its colors, and how much of the picture it covers.
    pub(super) fn signal_legend(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.signal.on {
            return None;
        }
        let stacks = self.stack_noise();
        let shown = stacks.and_then(|stacks| mapped(stacks, self.signal.input.as_deref()));
        let picks: Vec<_> = stacks
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(at, stack)| {
                let input = stack.input.clone();
                Self::act(
                    self.document.input_label(&stack.input),
                    ("signal-stack", at),
                    shown.is_some_and(|shown| shown.input == stack.input),
                    cx,
                    move |this| {
                        this.signal.input = Some(input.clone());
                        this.refresh_signal();
                    },
                )
            })
            .collect();
        let scale = (0..SCALE_STRIPS).map(|strip| {
            let share = (strip as f32 + 0.5) / SCALE_STRIPS as f32;
            let [red, green, blue] =
                signal_map::color_along(share).map(|value| (value * 255.0).round() as u32);
            div()
                .flex_1()
                .h_full()
                .bg(rgb(red << 16 | green << 8 | blue))
        });
        let last = signal_map::COLORS.len() - 1;
        let labels = signal_map::COLORS
            .iter()
            .enumerate()
            .map(|(at, (ratio, _))| {
                Self::note(if at == last {
                    format!("{ratio:.0}+")
                } else {
                    format!("{ratio:.0}")
                })
            });
        let words = match (stacks, shown) {
            (None, _) if self.measuring_noise() => vec!["Measuring the stacks…".to_string()],
            (_, None) => vec!["This picture has no stack to measure.".to_string()],
            (_, Some(stack)) => vec![
                format!(
                    "{:.0}% of the picture is above 3, {:.0}% above 10",
                    stack.shares[0] * 100.0,
                    stack.shares[1] * 100.0,
                ),
                format!(
                    "Sky {}, noise {}",
                    sample_words(stack.measured.sky),
                    sample_words(stack.measured.noise),
                ),
            ],
        };
        Some(
            div()
                .id("signal-legend")
                .absolute()
                .left(px(8.0))
                .bottom(px(8.0))
                .w(px(SCALE_WIDTH + 16.0))
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_sm()
                .border_1()
                .border_color(rgb(QUIET))
                .bg(rgb(PANE))
                .text_xs()
                .occlude()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Signal to noise")
                        .child(Self::act("Hide", "signal-hide", false, cx, |this| {
                            this.show_signal_map(false)
                        })),
                )
                .child(div().flex().flex_wrap().gap_1().children(picks))
                .when(shown.is_some(), |legend| {
                    legend
                        .child(div().flex().w_full().h(px(12.0)).children(scale))
                        .child(div().flex().justify_between().children(labels))
                })
                .children(words.into_iter().map(Self::note))
                .child(self.labelled_slider(
                    format!("Strength {:.0}%", self.signal.strength * 100.0),
                    SliderId::SignalMap,
                    self.signal.strength,
                    cx,
                ))
                .children(Self::help(
                    "How far each pixel of the stack is above the sky, in units of the sky's noise, before any step in this picture. Below 1 a pixel cannot be told from noise. From about 3 up it shows real light, and from 10 up it can take strong contrast. Bright areas have more noise than the sky, so their true ratio is lower. The map is never in an export.",
                ))
                .into_any_element(),
        )
    }

    /// The control socket's `signal_map`: `on`, the stack mapped (`input`)
    /// and `strength`, and `loupe_numbers`. Answers with them and each
    /// stack's sky and noise.
    pub(super) fn control_signal(&mut self, params: &Value) -> Result<Value, String> {
        if let Some(input) = params["input"].as_str() {
            if let Some(stacks) = self.stack_noise()
                && !stacks.iter().any(|stack| stack.input == input)
            {
                return Err(format!("there is no stack `{input}`"));
            }
            self.signal.input = Some(input.to_string());
        }
        if let Some(strength) = params["strength"].as_f64() {
            self.signal.strength = (strength as f32).clamp(0.0, 1.0);
        }
        if let Some(on) = params["loupe_numbers"].as_bool() {
            self.show_loupe_numbers(on);
        }
        match params["on"].as_bool() {
            Some(on) => self.show_signal_map(on),
            None => self.refresh_signal(),
        }
        let stacks = self.stack_noise();
        let shown = mapped(stacks.unwrap_or_default(), self.signal.input.as_deref());
        Ok(json!({
            "on": self.signal.on,
            "input": shown.map(|stack| stack.input.clone()),
            "strength": self.signal.strength,
            "loupe_numbers": self.loupe_numbers,
            // Null while they are being measured.
            "stacks": stacks.map(|stacks| stacks.iter().map(|stack| json!({
                "input": stack.input,
                "sky": stack.measured.sky,
                "noise": stack.measured.noise,
                "above_3": stack.shares[0],
                "above_10": stack.shares[1],
            })).collect::<Vec<_>>()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_core::signal_noise::SkyNoise;

    #[test]
    fn the_luminance_is_mapped_until_a_stack_is_picked() {
        let stack = |input: &str| StackNoise {
            input: input.to_string(),
            plane: 0,
            measured: SkyNoise {
                sky: 0.0,
                noise: 1.0,
            },
            shares: [0.0; 2],
        };
        let stacks = [stack("ha"), stack("luminance")];
        let picked = |input| mapped(&stacks, input).map(|stack| stack.input.as_str());
        assert_eq!(picked(None), Some("luminance"));
        assert_eq!(picked(Some("ha")), Some("ha"));
        // A stack picked in a picture before this one.
        assert_eq!(picked(Some("sii")), Some("luminance"));
        assert_eq!(
            mapped(&stacks[..1], None).map(|stack| stack.input.as_str()),
            Some("ha")
        );
        assert_eq!(mapped(&[], None), None);
    }

    #[test]
    fn a_sky_is_neutral_or_leans_to_a_color() {
        assert_eq!(
            sky_words([0.08, 0.082, 0.078]),
            "Sky 0.080 0.082 0.078, neutral"
        );
        assert_eq!(
            sky_words([0.08, 0.1, 0.08]),
            "Sky 0.080 0.100 0.080, leans green"
        );
        assert!(sky_words([0.1, 0.08, 0.098]).ends_with("leans magenta"));
        assert!(sky_words([0.1, 0.08, 0.081]).ends_with("leans red"));
    }

    #[test]
    fn numbers_are_as_long_as_they_mean_something() {
        assert_eq!(ratio_words(2.345), "2.3");
        assert_eq!(ratio_words(-0.31), "-0.3");
        assert_eq!(ratio_words(1234.2), "1234");
        assert_eq!(sample_words(0.012312), "0.01231");
        assert_eq!(sample_words(4.60261), "4.603");
        assert_eq!(sample_words(812.34), "812.3");
        assert_eq!(sample_words(51234.4), "51234");
    }
}
