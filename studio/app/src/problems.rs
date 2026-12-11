//! What went wrong, and what is under way, in one place.
//!
//! - **The problems mark** at the right of the top bar counts what Studio
//!   could not do for the picture: a calibration that did not run, tools
//!   this computer lacks, a run that failed, a layer's file that could not
//!   be read, a copy the server does not have. A click opens a list of
//!   them, with what is under way and how far it has got.
//! - **On the canvas**, a run shows its progress at the foot of the
//!   picture. While another picture opens, the canvas shows that picture's
//!   progress instead of the picture before it.

use super::panes::{CONTROL, PANE, QUIET, SELECTED, TEXT, WARNING};
use super::server_documents::SaveState;
use super::top_bar::tip;
use super::Studio;
use gpui::{div, prelude::*, px, relative, rgb, AnyElement, Context};

/// One thing Studio could not do, and why or what to do.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Problem {
    pub what: String,
    pub detail: String,
}

impl Problem {
    fn new(what: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            detail: detail.into(),
        }
    }
}

/// The problem a run's last line reports, when it failed: Studio's lines
/// for a run that did not finish start with "Not ".
fn run_problem(status: &str) -> Option<Problem> {
    let detail = status.strip_prefix("Not ")?;
    Some(Problem::new(
        "A run did not finish",
        format!("Not {detail}"),
    ))
}

/// The problem the calibration note reports, when the colors were not
/// calibrated, or were calibrated but kept as the camera recorded them, as
/// when no LRGB filters are chosen.
fn calibration_problem(note: &str) -> Option<Problem> {
    if let Some(why) = note.strip_prefix("Not calibrated: ") {
        return Some(Problem::new("Colors not calibrated", why));
    }
    let marker = format!("{}: ", crate::store_tiles::CAMERA_COLORS);
    let (_, rest) = note.split_once(&marker)?;
    // The reason runs to the end of its sentence; narrowband lines may follow.
    let why = rest.split(". ").next().unwrap_or(rest);
    Some(Problem::new(crate::store_tiles::CAMERA_COLORS, why))
}

/// A share from 0 to 1 as a whole percent, for a line.
fn percent(share: f32) -> String {
    format!("{:.0}%", share.clamp(0.0, 1.0) * 100.0)
}

/// A bar `width` wide filled to `share`; without a share it fills and
/// empties each second, as the top bar's does.
fn progress_bar(width: f32, share: Option<f32>, elapsed: std::time::Duration) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .h(px(6.0))
        .rounded_sm()
        .bg(rgb(CONTROL))
        .child(div().h_full().rounded_sm().bg(rgb(SELECTED)).w(relative(
            share.unwrap_or((elapsed.as_millis() % 1000) as f32 / 1000.0),
        )))
}

impl Studio {
    /// What Studio could not do for the picture shown, most recent work
    /// first. Empty when nothing went wrong.
    pub(super) fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        if !self.is_running()
            && let Some(problem) = run_problem(self.run_status())
        {
            problems.push(problem);
        }
        if let Some(problem) = calibration_problem(&self.band_info.calibration) {
            problems.push(problem);
        }
        for (words, why) in self.unavailable_tools() {
            problems.push(Problem::new(format!("{words} cannot run here"), why));
        }
        for (name, why) in self.file_layer_failures() {
            problems.push(Problem::new(
                format!("The file of {name} was not read"),
                why,
            ));
        }
        for words in self.sampling_failures() {
            problems.push(Problem::new("Not up to date", words));
        }
        if self.export.is_none() && self.export_line.starts_with("Not ") {
            problems.push(Problem::new("The export did not finish", &self.export_line));
        }
        if let Some(state) = &self.server_save.state
            && matches!(state, SaveState::LocalOnly(_) | SaveState::Conflict(_))
            && let Some(line) = self.server_save_line()
        {
            problems.push(Problem::new("Not saved to the server", line));
        }
        problems
    }

    /// Whether a run or a store opening will replace the picture shown with
    /// another one: the canvas then shows that picture's progress rather
    /// than the picture before it.
    pub(super) fn opening_another_picture(&self) -> bool {
        self.other_picture_opening() || self.run_opens_another_picture()
    }

    /// The problems mark: a count of the problems, lit while there are any,
    /// and the button that opens their list with what is under way.
    pub(super) fn problems_mark(&self, cx: &mut Context<Self>) -> AnyElement {
        let problems = self.problems();
        let busy = !self.busy().is_empty();
        let (ground, name, what) = if !problems.is_empty() {
            (
                Some(WARNING),
                "Problems",
                format!(
                    "{} {}. Click to list {} and what is under way.",
                    problems.len(),
                    if problems.len() == 1 {
                        "problem"
                    } else {
                        "problems"
                    },
                    if problems.len() == 1 { "it" } else { "them" },
                ),
            )
        } else if busy {
            (
                Some(CONTROL),
                "Under way",
                "Click to list what Studio is doing.".to_string(),
            )
        } else {
            (
                None,
                "No problems",
                "Click to list problems and what is under way.".to_string(),
            )
        };
        let count = problems.len();
        div()
            .id("problems")
            .flex_none()
            .h(px(26.0))
            .min_w(px(26.0))
            .px_1()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .rounded_sm()
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(if count > 0 { TEXT } else { QUIET }))
            .role(gpui::Role::Button)
            .aria_label(format!("{name}: {what}"))
            .when_some(ground, |mark, ground| mark.bg(rgb(ground)))
            .child("⚠")
            .when(count > 0, |mark| mark.child(count.to_string()))
            .tooltip(tip(name, what))
            .on_click(cx.listener(|this, _, _, cx| {
                this.problems_open = !this.problems_open;
                cx.notify();
            }))
            .into_any_element()
    }

    /// The list the problems mark opens: what is under way, with the run's
    /// progress, then each problem with why.
    pub(super) fn problems_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.problems_open {
            return None;
        }
        let problems = self.problems();
        let busy = self.busy();
        let heading = |text: &str| {
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(QUIET))
                .child(text.to_string())
        };
        let mut panel = div()
            .id("problems-panel")
            .absolute()
            .top(px(46.0))
            .right(px(8.0))
            .w(px(380.0))
            .max_h(px(480.0))
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_md()
            .bg(rgb(PANE))
            .border_1()
            .border_color(rgb(CONTROL))
            .text_sm()
            .text_color(rgb(TEXT))
            .occlude()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(heading("Under way"))
                    .child(
                        div()
                            .id("problems-close")
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(QUIET))
                            .child("Close")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.problems_open = false;
                                cx.notify();
                            })),
                    ),
            );
        if let Some((what, share, elapsed)) = self.run_progress() {
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(progress_bar(120.0, share, elapsed))
                    .when_some(share, |row, share| row.child(percent(share)))
                    .child(div().text_xs().child(what)),
            );
        }
        if busy.is_empty() {
            panel = panel.child(
                div()
                    .text_xs()
                    .text_color(rgb(QUIET))
                    .child("Nothing. The canvas shows the picture as the document has it."),
            );
        } else {
            for line in &busy {
                panel = panel.child(div().text_xs().child(format!("• {line}")));
            }
        }
        panel = panel.child(heading("Problems"));
        if problems.is_empty() {
            panel = panel.child(div().text_xs().text_color(rgb(QUIET)).child("None."));
        }
        for problem in problems {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(problem.what),
                    )
                    .child(div().text_xs().text_color(rgb(QUIET)).child(problem.detail)),
            );
        }
        Some(panel.into_any_element())
    }

    /// What the canvas shows over the picture while work is under way: the
    /// progress of the picture opening in place of the picture before it,
    /// else a run's progress at the foot of the canvas, else the note that
    /// the picture just opened is still being built.
    pub(super) fn canvas_progress(&self) -> Option<AnyElement> {
        let progress = self.run_progress();
        if self.opening_another_picture() {
            let (what, share, elapsed) = progress.unwrap_or_else(|| {
                (
                    "Opening the store".to_string(),
                    None,
                    std::time::Duration::ZERO,
                )
            });
            return Some(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .bg(rgb(super::panes::BACKGROUND))
                    .occlude()
                    .child(
                        div()
                            .text_color(rgb(TEXT))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Opening another picture"),
                    )
                    .child(progress_bar(260.0, share, elapsed))
                    .child(
                        div()
                            .max_w(px(520.0))
                            .text_sm()
                            .text_color(rgb(QUIET))
                            .child(match share {
                                Some(share) => format!("{what} ({})", percent(share)),
                                None => what,
                            }),
                    )
                    .into_any_element(),
            );
        }
        if let Some((what, share, elapsed)) = progress {
            return Some(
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
                            .py_2()
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .bg(rgb(PANE))
                            .border_1()
                            .border_color(rgb(CONTROL))
                            .text_xs()
                            .child(progress_bar(140.0, share, elapsed))
                            .child(match share {
                                Some(share) => format!("{what} ({})", percent(share)),
                                None => what,
                            }),
                    )
                    .into_any_element(),
            );
        }
        self.opening_note()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_run_and_a_skipped_calibration_are_problems() {
        assert_eq!(
            run_problem("Not finished: the server has no R stack"),
            Some(Problem::new(
                "A run did not finish",
                "Not finished: the server has no R stack"
            ))
        );
        assert_eq!(
            run_problem("The tools ran. The canvas shows their result."),
            None
        );
        assert_eq!(
            calibration_problem("Not calibrated: the sources have no plate solve"),
            Some(Problem::new(
                "Colors not calibrated",
                "the sources have no plate solve"
            ))
        );
        assert_eq!(calibration_problem("Calibrated on 143 Gaia stars"), None);
        assert_eq!(
            calibration_problem(
                "Calibrated on 143 Gaia stars. Colors kept as the camera recorded them: \
                 no LRGB filters are chosen; choose them under LRGB filters. \
                 Narrowband lines calibrated: OIII x1.2"
            ),
            Some(Problem::new(
                "Colors kept as the camera recorded them",
                "no LRGB filters are chosen; choose them under LRGB filters"
            ))
        );
        assert_eq!(percent(0.456), "46%");
    }
}
