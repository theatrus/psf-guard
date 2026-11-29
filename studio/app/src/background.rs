//! A Background extraction step's method, and the multiscale model's
//! settings.
//!
//! The settings are PSF Guard's, read and written through
//! [`psf_studio_core::background_method`]. A change runs when the tools
//! run, as a change of a protected region does: the store is prepared again
//! with the new model.

use gpui::{div, prelude::*, Context};
use psf_studio_core::background_method::{self, Method, SETTINGS};
use serde_json::Value;
use uuid::Uuid;

use super::{SliderId, Studio};
use crate::studio_model::StepKind;

impl Studio {
    /// A Background extraction step's settings, as stored.
    fn background_settings(&self, step: Uuid) -> Option<Value> {
        let (_, record) = self.document.step(step)?;
        match &record.kind {
            StepKind::Operation { settings, .. } => Some(settings.clone()),
            StepKind::Heal { .. } => None,
        }
    }

    /// Applies a slider's new position, from 0 to 1, to one setting of the
    /// selected Background extraction step's multiscale model.
    pub(super) fn background_slider_moved(&mut self, index: usize, position: f32) {
        let Some(step) = self.selected_background_step() else {
            return;
        };
        let (Some(mut settings), Some(setting)) =
            (self.background_settings(step), SETTINGS.get(index))
        else {
            return;
        };
        background_method::set_value(&mut settings, setting, setting.at(f64::from(position)));
        self.document.set_step_settings(step, settings);
    }

    /// The selected Background extraction step's method, with the
    /// multiscale model's settings when that is the method.
    pub(super) fn background_method_block(&self, step: Uuid, cx: &mut Context<Self>) -> gpui::Div {
        let settings = self.background_settings(step).unwrap_or(Value::Null);
        let method = background_method::method(&settings);
        let choices =
            Method::ALL
                .iter()
                .enumerate()
                .fold(Self::segmented(), |row, (index, &choice)| {
                    row.child(Self::act(
                        choice.label(),
                        ("background-method", index),
                        choice == method,
                        cx,
                        move |this| {
                            let Some(mut settings) = this.background_settings(step) else {
                                return;
                            };
                            background_method::set_method(&mut settings, choice);
                            this.document.set_step_settings(step, settings);
                        },
                    ))
                });
        let sliders = (method == Method::Multiscale).then(|| {
            SETTINGS.iter().enumerate().map(|(index, setting)| {
                let value = background_method::value(&settings, setting);
                self.labelled_slider(
                    setting.words(value),
                    SliderId::BackgroundParam(index),
                    setting.position(value) as f32,
                    cx,
                )
            })
        });
        let help = match method {
            Method::Surface => "Surface fits a plane or a gentle curve through quiet patches of sky, and chooses between them. It suits an even gradient across the frame.",
            Method::Multiscale => "Multiscale models the background from the whole frame down to Scale, a share of the frame's longer side, so it follows a glow from one corner that a curve cannot. Stars, and objects smaller than about half of Scale, stay out of the model; draw a protected region over a larger object, or raise Scale. Smoothness evens each scale across its neighbours. Object protection sets how far a region the size of Scale is held to its surroundings: lower it if a real gradient that size is left in.",
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Self::field("Method", choices))
            .children(sliders.into_iter().flatten())
            .children(Self::help(help))
            .children(Self::help(
                "A change of method or of its settings takes effect when the tools run.",
            ))
    }
}
