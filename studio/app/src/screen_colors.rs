//! Proof, in the top bar beside View stretch: whether the canvas shows the
//! colors an export has, and the intents that bring a color inside the
//! export's Color space and inside the screen's gamut.
//!
//! The export's intent is the picture's (`Document::output_intent`), as the
//! Export settings choose it too. The screen's is kept for this computer in
//! [`super::canvas_settings`], and no export uses it.

use super::tool_options::ButtonPanel;
use super::top_bar::tip;
use super::Studio;
use crate::studio_model::Row;
use gpui::{canvas, prelude::*, AnyElement, Context, Window};
use psf_studio_core::color::{intent_name, space_name};
use seiza_compose::space::Intent;
use serde_json::{json, Value};

impl Studio {
    /// Shows the canvas in the colors an export has, or stops.
    pub(super) fn toggle_proof(&mut self) {
        self.proof = !self.proof;
        self.refresh_canvas();
    }

    /// Opens the Proof panel, or closes it. View stretch's panel would lie
    /// under it, so that one closes.
    pub(super) fn toggle_proof_panel(&mut self) {
        self.proof_open = !self.proof_open;
        self.view_stretch_open &= !self.proof_open;
    }

    /// Opens the View stretch panel, or closes it, in place of Proof's.
    pub(super) fn toggle_view_stretch(&mut self) {
        self.view_stretch_open = !self.view_stretch_open;
        self.proof_open &= !self.view_stretch_open;
    }

    /// Has the canvas reach the screen's gamut with `intent`, and keeps the
    /// choice for the next start.
    pub(super) fn choose_screen_intent(&mut self, intent: Intent) {
        self.canvas_settings.screen_intent = intent;
        self.refresh_canvas();
        self.keep_canvas_settings("The screen intent");
    }

    /// Keeps both canvases on the picture's proof and the screen's intent
    /// when either changes.
    pub(super) fn follow_screen_colors(&mut self) {
        let proof = self.proof.then(|| self.document.proof());
        let intent = self.canvas_settings.screen_intent;
        let shown = self
            .canvas
            .read(|shared| (shared.canvas.proof, shared.canvas.screen_intent));
        if shown != (proof, intent) {
            self.canvas.edit(|canvas| {
                canvas.proof = proof;
                canvas.screen_intent = intent;
            });
            // The second window's canvas follows the main one's colors.
            self.canvas.edit_second(|_| ());
        }
    }

    /// An element that records where the Proof button is, so its panel
    /// opens under it.
    pub(super) fn proof_anchor(&self) -> impl IntoElement {
        let place = self.proof_button.clone();
        canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {})
            .absolute()
            .size_full()
    }

    /// A choice of intent, `chosen` marked, that calls `pick` with the one
    /// clicked.
    fn intent_choices(
        chosen: Intent,
        id: &'static str,
        pick: fn(&mut Self, Intent),
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        Intent::ALL
            .into_iter()
            .fold(Self::segmented(), |row, intent| {
                row.child(Self::act(
                    intent_name(intent),
                    format!("{id}-{}", intent.as_word()),
                    intent == chosen,
                    cx,
                    move |this| pick(this, intent),
                ))
            })
    }

    /// The Export settings' choice of intent.
    pub(super) fn output_intent_choices(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        Self::intent_choices(
            self.document.output_intent(),
            id,
            |this, intent| this.document.set_output_intent(intent),
            cx,
        )
    }

    /// The Proof panel, floating under its button. `None` while it is
    /// closed.
    pub(super) fn proof_panel(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.proof_open || self.start_shown() || self.settings_shown() {
            return None;
        }
        let space = space_name(self.document.output_space());
        Some(
            self.panel_under(
                ButtonPanel {
                    id: "proof-panel",
                    close_id: "proof-close",
                    title: "Proof",
                    button: self.proof_button.get(),
                    close: |this| this.proof_open = false,
                },
                window,
                cx,
            )
            .child(Self::field(
                "Proof",
                Self::segmented()
                    .child(Self::act("Off", "proof-off", !self.proof, cx, |this| {
                        this.proof = false
                    }))
                    .child(Self::act("On", "proof-on", self.proof, cx, |this| {
                        this.proof = true
                    })),
            ))
            .child(Self::field(
                "Proof intent",
                self.output_intent_choices("proof-intent", cx),
            ))
            .child(Self::field(
                "Screen intent",
                Self::intent_choices(
                    self.canvas_settings.screen_intent,
                    "screen-intent",
                    Self::choose_screen_intent,
                    cx,
                ),
            ))
            .child(Self::field(
                "Color space",
                gpui::div().flex().child(
                    Self::act(space, "proof-color-space", false, cx, |this| {
                        this.select(Row::Final)
                    })
                    .tooltip(tip(
                        "Color space",
                        "Selects Final picture, where Color space sets the colors of exports.",
                    )),
                ),
            ))
            .child(Self::note(
                "To change the color space, select Final picture and choose one under Export.",
            ))
            .children(Self::help(
                "Proof shows the picture in the colors an export has. The Color space sets which colors those are: to change it, select Final picture and choose one under Export. Proof intent changes the export too: it sets how a color outside the Color space is brought inside it. Screen intent changes only the canvas: it sets how a color the screen cannot show is brought inside its range. Relative keeps every color inside exactly and moves each color outside to the edge. Perceptual also reduces the saturation of colors near the edge, so differences between saturated colors stay visible. Press Shift-S to turn Proof on or off.",
            ))
            .into_any_element(),
        )
    }

    /// The control socket's `color_space`: see its arm in `answer`.
    pub(super) fn control_color_space(&mut self, params: &Value) -> Result<Value, String> {
        // Every word is checked before any choice is kept, so a refused
        // request changes nothing.
        let intent = |name: &str| {
            params[name]
                .as_str()
                .map(str::parse::<Intent>)
                .transpose()
                .map_err(|error| error.to_string())
        };
        let (output, screen) = (intent("intent")?, intent("screen_intent")?);
        let space = params["space"]
            .as_str()
            .map(str::parse::<seiza_compose::space::OutputSpace>)
            .transpose()
            .map_err(|error| error.to_string())?;
        if let Some(space) = space {
            self.document.set_output_space(space);
        }
        if let Some(intent) = output {
            self.document.set_output_intent(intent);
        }
        if let Some(intent) = screen {
            self.choose_screen_intent(intent);
        }
        if let Some(proof) = params["proof"].as_bool() {
            self.proof = proof;
        }
        if params["panel"]
            .as_bool()
            .is_some_and(|open| open != self.proof_open)
        {
            self.toggle_proof_panel();
        }
        self.refresh_canvas();
        Ok(json!({
            "space": self.document.output_space().as_word(),
            "intent": self.document.output_intent().as_word(),
            "proof": self.proof,
            "screen_intent": self.canvas_settings.screen_intent.as_word(),
            "screen": self.screen_space().as_word(),
        }))
    }
}
