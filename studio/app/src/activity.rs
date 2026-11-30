//! What Studio is still doing, and how the window shows it.
//!
//! The canvas changes for a while after a picture opens or a setting
//! moves: scenes are built, tiles load, planes are worked out, the picture
//! is sampled. Two things say so:
//!
//! - **The activity mark** in the top bar keeps one place and size, so
//!   nothing beside it moves. It is lit while anything is under way, and
//!   its tooltip lists what.
//! - **While a picture opens**, a line at the foot of the canvas says the
//!   picture is still being built and what is under way, until the canvas
//!   first shows the document as it is.
//!
//! **The save mark** beside it is the server copy's state as an icon, with
//! the sentence in its tooltip. Before, that sentence was text in the bar,
//! and the controls after it moved each time it changed.

use super::panes::{CONTROL, PANE, QUIET, TEXT, WARNING};
use super::server_documents::SaveState;
use super::top_bar::{icon, tip};
use super::{icons, Studio};
use gpui::{div, prelude::*, px, rgb, AnyElement};

impl Studio {
    /// What Studio is still doing before the canvas shows the document as
    /// it is: empty when it is idle.
    pub(super) fn busy(&self) -> Vec<String> {
        let mut busy = Vec::new();
        if self.scene_worker.busy() {
            busy.push("building scenes".to_string());
        }
        let (drawn, stats, dirty) = self.canvas.read(|shared| {
            (
                shared
                    .canvas
                    .scenes
                    .iter()
                    .map(|scene| scene.place.clone())
                    .collect::<Vec<_>>(),
                shared.readout.stats,
                shared.dirty,
            )
        });
        if drawn.len() != self.places.len()
            || drawn
                .iter()
                .zip(&self.places)
                .any(|(drawn, wanted)| drawn.as_ref() != Some(wanted))
        {
            busy.push("panes waiting for their scenes".to_string());
        }
        if dirty {
            busy.push("drawing a frame".to_string());
        }
        let loading = stats.tiles_coarse + stats.tiles_in_flight;
        if loading > 0 {
            busy.push(format!("{loading} tiles loading"));
        }
        if let Some((what, _, _)) = self.run_progress() {
            busy.push(what);
        }
        if self.late_reading() {
            busy.push("reading a tool's result".to_string());
        }
        if self.file_layers_working() {
            busy.push("reading a layer's file".to_string());
        }
        if self.heal_matches_measuring() {
            busy.push("matching a heal to the place healed".to_string());
        }
        if let Some(task) = self.workspace_task() {
            busy.push(task.describe());
        }
        if self.run_is_queued() {
            busy.push("waiting to run the tools".to_string());
        }
        for task in &self.derive_tasks {
            busy.push(task.describe().to_string());
        }
        // A plane a scene reads that no task has started yet.
        let waiting = self.canvas.read(|shared| {
            shared
                .canvas
                .scenes
                .iter()
                .flat_map(|scene| scene.missing_planes())
                .filter(|key| self.derived.iter().all(|plane| plane.key != *key))
                // A plane that failed is not worked out again.
                .filter(|key| !self.derive_failed(key))
                .count()
        });
        if self.derive_tasks.is_empty() && waiting > 0 {
            busy.push(format!("{waiting} planes to work out"));
        }
        if self.export.is_some() {
            busy.push(self.export_line.clone());
        }
        if self.picture_wanted.is_some()
            && self.picture_samples.as_ref().map(|(id, _)| *id) != self.picture_wanted
        {
            busy.push("sampling the picture".to_string());
        }
        if self.exact.pending() {
            busy.push("measuring the whole picture".to_string());
        }
        if self.final_wanted.is_some()
            && self.final_samples.as_ref().map(|(id, _)| *id) != self.final_wanted
        {
            busy.push("sampling the picture for the histogram".to_string());
        }
        busy
    }

    /// What is under way, in a sentence for a tooltip or the canvas.
    fn busy_words(busy: &[String]) -> String {
        format!("Still working: {}.", busy.join(", "))
    }

    /// A mark of the top bar: an icon in a place of its own, lit or not,
    /// with a tooltip.
    fn bar_mark(
        id: &'static str,
        drawing: &'static str,
        color: u32,
        ground: Option<u32>,
        name: &'static str,
        what: String,
    ) -> AnyElement {
        div()
            .id(id)
            .flex_none()
            .w(px(26.0))
            .h(px(26.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .role(gpui::Role::Image)
            .aria_label(format!("{name}: {what}"))
            .when_some(ground, |mark, ground| mark.bg(rgb(ground)))
            .child(icon(drawing, color).size(px(16.0)))
            .tooltip(tip(name, what))
            .into_any_element()
    }

    /// The activity mark: lit while Studio is still working toward what
    /// the document asks for.
    pub(super) fn activity_mark(&self) -> AnyElement {
        let busy = self.busy();
        if busy.is_empty() {
            Self::bar_mark(
                "activity",
                icons::ACTIVITY,
                CONTROL,
                None,
                "Up to date",
                "The canvas shows the picture as the document has it.".to_string(),
            )
        } else {
            Self::bar_mark(
                "activity",
                icons::ACTIVITY,
                TEXT,
                Some(super::panes::SELECTED),
                "Working",
                Self::busy_words(&busy),
            )
        }
    }

    /// The save mark: where the server copy of the picture stands. `None`
    /// for a picture that is on no server.
    pub(super) fn save_mark(&self) -> Option<AnyElement> {
        let line = self.server_save_line()?;
        let state = self.server_save.state.as_ref()?;
        Some(match state {
            SaveState::Saved => {
                Self::bar_mark("save-state", icons::CLOUD_SAVED, QUIET, None, "Saved", line)
            }
            SaveState::Saving => Self::bar_mark(
                "save-state",
                icons::CLOUD_SAVING,
                TEXT,
                None,
                "Saving",
                line,
            ),
            SaveState::LocalOnly(_) => Self::bar_mark(
                "save-state",
                icons::CLOUD_OFF,
                TEXT,
                Some(WARNING),
                "Not saved to the server",
                line,
            ),
            SaveState::Conflict(_) => Self::bar_mark(
                "save-state",
                icons::CLOUD_OFF,
                TEXT,
                Some(WARNING),
                "Saved from another computer",
                line,
            ),
        })
    }

    /// Notes that a picture has just opened: the canvas shows that it is
    /// still opening until Studio is first idle.
    pub(super) fn note_opening(&mut self) {
        self.opening = true;
    }

    /// Ends the opening note once nothing is under way.
    pub(super) fn follow_opening(&mut self) {
        if self.opening && self.store_opening.is_none() && self.busy().is_empty() {
            self.opening = false;
        }
    }

    /// The line at the foot of the canvas while a picture that has just
    /// opened is still being built.
    pub(super) fn opening_note(&self) -> Option<AnyElement> {
        if !self.opening {
            return None;
        }
        let busy = self.busy();
        Some(
            div()
                .absolute()
                .bottom(px(10.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(PANE))
                        .border_1()
                        .border_color(rgb(CONTROL))
                        .text_xs()
                        .child(if busy.is_empty() {
                            "Opening the picture…".to_string()
                        } else {
                            format!(
                                "Opening the picture: {}. The canvas shows each result when it \
                                 is ready.",
                                busy.join(", ")
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}
