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

/// Which of the renderer's samplings reads the picture for the histogram:
/// `ProbeSlot::Second`.
const HISTOGRAM_SAMPLING: usize = 1;

/// "1 tile" or "3 tiles".
fn tiles(count: u32) -> String {
    if count == 1 {
        "1 tile".to_string()
    } else {
        format!("{count} tiles")
    }
}

/// The tiles still loading, by what waits for them: the canvas, the
/// sampling of the picture that the output stretches are resolved from, the
/// histogram's sampling, the loupe and the preview. A tile two of them wait
/// for is counted for each.
fn tiles_loading(stats: &psf_studio_render::FrameStats) -> Vec<String> {
    let [picture, histogram, loupe, range] = stats.tiles_loading_for_samplings;
    let mut lines: Vec<String> = [
        (stats.tiles_loading_for_view, "for the canvas"),
        (picture, "to sample the picture"),
        (histogram, "for the histogram"),
        (loupe, "for the loupe"),
        (range, "to measure a Pixel math layer"),
        (stats.tiles_loading_for_preview, "for a preview"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, reader)| format!("{} loading {reader}", tiles(count)))
    .collect();
    // Tiles the workers started that nothing asks for any more.
    if lines.is_empty() && stats.tiles_in_flight > 0 {
        lines.push(format!("{} loading", tiles(stats.tiles_in_flight)));
    }
    lines
}

/// How far the histogram's sampling has got, or what it waits for. `error`
/// is why the canvas drew no frame, `patches` the patches read and how
/// many there are, and `loading` the tiles the sampling waits for.
fn histogram_wait_words(
    error: Option<&str>,
    patches: Option<(usize, usize)>,
    loading: u32,
) -> String {
    // The picture is read between the canvas's frames.
    if let Some(error) = error {
        return format!("waiting for the canvas, which is not drawing: {error}");
    }
    match (patches, loading) {
        (Some((done, of)), 0) => format!("{done} of {of} patches read"),
        (Some((done, of)), loading) => {
            format!("{done} of {of} patches read, {} loading", tiles(loading))
        }
        (None, _) => "waiting for the canvas to start".to_string(),
    }
}

/// The note beside the histogram while it is not of the picture as it is
/// now. `None` when it is.
///
/// - `failed`: why the sampling stopped for good.
/// - `wait`: how far a sampling under way has got
///   ([`histogram_wait_words`]).
/// - `has_chart`: whether a chart of the picture before the last change
///   is shown.
fn histogram_note_words(
    failed: Option<&str>,
    wait: Option<&str>,
    has_chart: bool,
) -> Option<String> {
    // A sampling that stopped is not under way, and no chart follows it.
    if let Some(why) = failed {
        return Some(histogram_failure_words(why, has_chart));
    }
    let wait = wait?;
    Some(if has_chart {
        format!(
            "Reading the picture: {wait}. Until it is read, the chart shows the picture before \
             the last change."
        )
    } else {
        format!("Reading the picture: {wait}.")
    })
}

/// Why the histogram is not of the picture as it is now, for a sampling
/// that stopped because of `why`, and what reads the picture again.
/// `has_chart` is whether a chart of the picture before the last change is
/// shown.
fn histogram_failure_words(why: &str, has_chart: bool) -> String {
    if has_chart {
        format!(
            "The histogram is of the picture before the last change, because {why}. Change the \
             picture to read it again."
        )
    } else {
        format!(
            "The picture was not read for the histogram, because {why}. Change the picture to \
             read it again."
        )
    }
}

/// The sentences for samplings that stopped: of the combined picture, for
/// `picture`, and of the final picture for the histogram, for `histogram`.
fn sampling_failure_words(picture: Option<&str>, histogram: Option<&str>) -> Vec<String> {
    let mut words = Vec::new();
    if let Some(why) = picture {
        words.push(format!(
            "The picture was not sampled, because {why}. Output stretches resolved from the \
             picture and Texture are drawn from the samples before, or not drawn. Change the \
             picture to sample it again."
        ));
    }
    if let Some(why) = histogram {
        words.push(histogram_failure_words(why, true));
    }
    words
}

/// How long work is under way before the activity mark says so
/// ([`Studio::busy_shown`]).
const BUSY_SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(300);

impl Studio {
    /// A mark of what the window shows that changes with no one touching
    /// it: the work under way and how far it has got, the lines about
    /// saving and the server, what failed, and the canvas's readout. The
    /// tick has the window drawn again when the mark changes. Anything a
    /// person does asks for a redraw itself.
    pub(super) fn shown_mark(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut mark = std::collections::hash_map::DefaultHasher::new();
        self.busy_shown().hash(&mut mark);
        // Progress to a thousandth, and the time shown in whole seconds.
        if let Some((what, share, elapsed)) = self.run_progress() {
            what.hash(&mut mark);
            share.map(|share| (share * 1000.0) as i64).hash(&mut mark);
            elapsed.as_secs().hash(&mut mark);
        }
        self.server_save_line().hash(&mut mark);
        self.newer_revision_line().hash(&mut mark);
        self.sampling_failures().len().hash(&mut mark);
        // The canvas's readout counts frames as they are drawn, so it is
        // watched only while its section is open to show it.
        if self.toggled.contains("readout") {
            self.readout().hash(&mut mark);
        }
        self.status_line().hash(&mut mark);
        self.stacking_mark().hash(&mut mark);
        mark.finish()
    }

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
        let wait = self.histogram_wait();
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
        busy.extend(tiles_loading(&stats));
        if let Some((what, _, _)) = self.run_progress() {
            busy.push(what);
        }
        if self
            .base_bands
            .store
            .as_ref()
            .is_some_and(|store| store.measuring_highlights())
        {
            busy.push("measuring highlights".to_string());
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
        if let Some(task) = &self.range_task {
            let share = task.progress.load(std::sync::atomic::Ordering::Relaxed) / 10;
            busy.push(format!(
                "measuring a Pixel math layer over the whole picture to rescale it: {share}%"
            ));
        }
        // A plane a scene reads that no task has started yet.
        let waiting = self
            .scene_planes()
            .missing
            .iter()
            .filter(|key| self.derived.iter().all(|plane| plane.key != **key))
            // A plane that failed is not worked out again.
            .filter(|key| !self.derive_failed(key))
            .count();
        if self.derive_tasks.is_empty() && waiting > 0 {
            busy.push(format!("{waiting} planes to work out"));
        }
        if self.export.is_some() {
            busy.push(self.export_line.clone());
        }
        // A sampling that stopped is not under way: see
        // `sampling_failures`.
        if self.picture_wanted.is_some()
            && self.picture_samples.as_ref().map(|(id, _)| *id) != self.picture_wanted
            && self.picture_failure().is_none()
        {
            busy.push("sampling the picture".to_string());
        }
        if let Some(words) = self.exact.busy_words() {
            busy.push(words.to_string());
        }
        if let Some(wait) = wait {
            busy.push(format!("sampling the picture for the histogram ({wait})"));
        }
        busy
    }

    /// The note beside the histogram while it is not of the picture as it
    /// is now: how far the sampling of the picture has got, or why it
    /// stopped and what reads the picture again. `None` when the histogram
    /// is up to date. `has_chart` is whether a chart of the picture before
    /// the last change is shown.
    pub(super) fn histogram_note(&self, has_chart: bool) -> Option<String> {
        histogram_note_words(
            self.histogram_failure().as_deref(),
            self.histogram_wait().as_deref(),
            has_chart,
        )
    }

    /// How far the sampling of the picture for the histogram has got, or
    /// what it waits for. `None` when the histogram is up to date, the
    /// selected row has none, or the sampling stopped: see
    /// [`Self::histogram_failure`].
    pub(super) fn histogram_wait(&self) -> Option<String> {
        if self.final_wanted.is_none()
            || self.final_samples.as_ref().map(|(id, _)| *id) == self.final_wanted
            || self.histogram_failure().is_some()
        {
            return None;
        }
        let (error, patches, loading) = self.canvas.read(|shared| {
            (
                shared.readout.error.clone(),
                shared.readout.histogram_patches,
                shared.readout.stats.tiles_loading_for_samplings[HISTOGRAM_SAMPLING],
            )
        });
        Some(histogram_wait_words(error.as_deref(), patches, loading))
    }

    /// Why the sampling of the combined picture the scenes ask for
    /// stopped, when it did: the GPU did not return its patches.
    fn picture_failure(&self) -> Option<String> {
        let wanted = self.picture_wanted?;
        self.canvas
            .read(|shared| shared.readout.picture_failed.clone())
            .filter(|(id, _)| *id == wanted)
            .map(|(_, why)| why)
    }

    /// Why the histogram's sampling of the final picture stopped, when it
    /// did.
    pub(super) fn histogram_failure(&self) -> Option<String> {
        let wanted = self.final_wanted?;
        self.canvas
            .read(|shared| shared.readout.histogram_failed.clone())
            .filter(|(id, _)| *id == wanted)
            .map(|(_, why)| why)
    }

    /// What the canvas does not show as the document has it because a
    /// sampling of the picture stopped, as sentences. Empty when every
    /// sampling asked for was read or is under way. Studio is not working
    /// on these: a change to the picture starts a new sampling.
    pub(super) fn sampling_failures(&self) -> Vec<String> {
        sampling_failure_words(
            self.picture_failure().as_deref(),
            self.histogram_failure().as_deref(),
        )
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
    /// The work under way that has lasted long enough to say so: the work
    /// [`Self::busy`] lists, once some has been under way for a third of a
    /// second. One frame drawn, as each move of the loupe asks for, is
    /// over in a hundredth of a second, and a mark that came on for each
    /// one flickered.
    pub(super) fn busy_shown(&self) -> Vec<String> {
        let busy = self.busy();
        if busy.is_empty() {
            self.busy_since.set(None);
            return busy;
        }
        let since = self.busy_since.get().unwrap_or_else(|| {
            let now = std::time::Instant::now();
            self.busy_since.set(Some(now));
            now
        });
        if since.elapsed() >= BUSY_SHOWN_AFTER {
            busy
        } else {
            Vec::new()
        }
    }

    pub(super) fn activity_mark(&self) -> AnyElement {
        let busy = self.busy_shown();
        let failures = self.sampling_failures();
        if busy.is_empty() && !failures.is_empty() {
            Self::bar_mark(
                "activity",
                icons::ACTIVITY,
                TEXT,
                Some(WARNING),
                "Not up to date",
                failures.join(" "),
            )
        } else if busy.is_empty() {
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
                std::iter::once(Self::busy_words(&busy))
                    .chain(failures)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }
    }

    /// The save mark: where the server copy of the picture stands. `None`
    /// for a picture that is on no server.
    pub(super) fn save_mark(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let line = self.server_save_line()?;
        let state = self.server_save.state.as_ref()?;
        let (drawing, color, ground, name) = match state {
            SaveState::Saved => (icons::CLOUD_SAVED, QUIET, None, "Saved"),
            SaveState::Saving => (icons::CLOUD_SAVING, TEXT, None, "Saving"),
            SaveState::LocalOnly(_) => (
                icons::CLOUD_OFF,
                TEXT,
                Some(WARNING),
                "Not saved to the server",
            ),
            SaveState::Conflict(_) => (
                icons::CLOUD_OFF,
                TEXT,
                Some(WARNING),
                "Saved from another computer",
            ),
        };
        // A conflict has its own buttons in the bar; the menu is for a
        // picture that saves to its server.
        if self.server_save.conflict() {
            return Some(Self::bar_mark(
                "save-state",
                drawing,
                color,
                ground,
                name,
                line,
            ));
        }
        Some(
            div()
                .id("save-state")
                .flex_none()
                .w(px(26.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_sm()
                .cursor_pointer()
                .role(gpui::Role::Button)
                .aria_label(format!("{name}: {line}. Opens the save menu."))
                .when_some(ground, |mark, ground| mark.bg(rgb(ground)))
                .hover(|mark| mark.bg(rgb(CONTROL)))
                .child(icon(drawing, color).size(px(16.0)))
                .tooltip(tip(name, format!("{line}. Click for Save as a variant.")))
                .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                    this.save_menu = Some(event.position());
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    /// The menu a click on the save mark opens, under the pointer: what
    /// else can be done with the picture's copy on its server. A press
    /// anywhere else, or Escape, closes it.
    pub(super) fn save_menu_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.save_menu?;
        let menu = div()
            .id("save-menu")
            .absolute()
            .left(at.x)
            .top(at.y + px(10.0))
            .min_w(px(160.0))
            .flex()
            .flex_col()
            .p_1()
            .rounded_md()
            .bg(rgb(PANE))
            .border_1()
            .border_color(rgb(CONTROL))
            .shadow_lg()
            .role(gpui::Role::Menu)
            .aria_label("Save menu")
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .id("server-variant")
                    .px_3()
                    .py_1()
                    .rounded_sm()
                    .cursor_pointer()
                    .whitespace_nowrap()
                    .role(gpui::Role::MenuItem)
                    .hover(|item| item.bg(rgb(super::panes::SELECTED)))
                    .child("Save as a variant")
                    .tooltip(tip(
                        "Save as a variant",
                        "Saves this picture as a new document in PSF Guard, on the same target, named as a variant of this one. The original document stays on the server as last saved. PSF Studio continues with the variant, and saves unsaved edits to the variant only.",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.save_menu = None;
                        if let Err(why) = this.save_as_variant() {
                            this.say(&why);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        Some(
            // Over everything: a press anywhere but the menu closes it.
            div()
                .id("save-menu-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.save_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(menu)
                .into_any_element(),
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use psf_studio_render::FrameStats;

    #[test]
    fn tiles_loading_are_listed_by_what_waits_for_them() {
        assert!(tiles_loading(&FrameStats::default()).is_empty());
        let stats = FrameStats {
            tiles_loading_for_view: 1,
            tiles_loading_for_samplings: [0, 7, 0, 0],
            tiles_in_flight: 5,
            ..Default::default()
        };
        assert_eq!(
            tiles_loading(&stats),
            [
                "1 tile loading for the canvas",
                "7 tiles loading for the histogram"
            ]
        );
        // Tiles a worker started for a view since left are still loading.
        let stats = FrameStats {
            tiles_in_flight: 2,
            ..Default::default()
        };
        assert_eq!(tiles_loading(&stats), ["2 tiles loading"]);
    }

    #[test]
    fn the_histogram_s_wait_says_how_far_it_is_or_what_stops_it() {
        assert_eq!(
            histogram_wait_words(None, Some((12, 64)), 0),
            "12 of 64 patches read"
        );
        assert_eq!(
            histogram_wait_words(None, Some((12, 64)), 3),
            "12 of 64 patches read, 3 tiles loading"
        );
        // A canvas that draws no frame reads no patch, whatever it read
        // before.
        assert_eq!(
            histogram_wait_words(Some("the surface had no texture"), Some((12, 64)), 3),
            "waiting for the canvas, which is not drawing: the surface had no texture"
        );
        assert_eq!(
            histogram_wait_words(None, None, 0),
            "waiting for the canvas to start"
        );
    }

    /// While the picture is read, the note says how far the reading is. A
    /// reading that stopped is not said to be under way: the note says why
    /// the chart is not of this picture and what reads the picture again.
    #[test]
    fn the_histogram_s_note_says_what_the_chart_shows_and_what_to_do() {
        assert_eq!(histogram_note_words(None, None, true), None);
        assert_eq!(
            histogram_note_words(None, Some("12 of 64 patches read"), false).as_deref(),
            Some("Reading the picture: 12 of 64 patches read.")
        );
        assert_eq!(
            histogram_note_words(None, Some("12 of 64 patches read"), true).as_deref(),
            Some(
                "Reading the picture: 12 of 64 patches read. Until it is read, the chart \
                 shows the picture before the last change."
            )
        );
        let why = "the GPU did not return the patches drawn, 3 times in a row (lost)";
        assert_eq!(
            histogram_note_words(Some(why), Some("12 of 64 patches read"), true).as_deref(),
            Some(
                "The histogram is of the picture before the last change, because the GPU did \
                 not return the patches drawn, 3 times in a row (lost). Change the picture to \
                 read it again."
            )
        );
        assert_eq!(
            histogram_note_words(Some(why), None, false).as_deref(),
            Some(
                "The picture was not read for the histogram, because the GPU did not return \
                 the patches drawn, 3 times in a row (lost). Change the picture to read it \
                 again."
            )
        );
    }

    #[test]
    fn a_sampling_that_stopped_is_reported_with_its_reason_and_what_starts_it_again() {
        assert!(sampling_failure_words(None, None).is_empty());
        let why = "the GPU did not return the patches drawn, 3 times in a row (lost)";
        let words = sampling_failure_words(Some(why), Some(why));
        assert_eq!(words.len(), 2);
        assert!(words[0].starts_with(&format!("The picture was not sampled, because {why}.")));
        assert!(words[0].ends_with("Change the picture to sample it again."));
        assert!(words[1].starts_with("The histogram is of the picture before the last change"));
        assert!(words[1].ends_with("Change the picture to read it again."));
    }
}
