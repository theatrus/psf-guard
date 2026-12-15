//! The edits a program made through the MCP server, listed over the canvas
//! as they arrive, so a person at the window can tell them from their own.

use super::panes::{CONTROL, PANE, QUIET, TEXT};
use super::Studio;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context};
use std::collections::VecDeque;

/// The most edits the list keeps. History keeps every edit with who made
/// it; this list is for watching them arrive.
const KEPT: usize = 100;

/// The edits made through the MCP server since the picture opened, the
/// latest first.
#[derive(Default)]
pub(super) struct McpFeed {
    edits: VecDeque<String>,
    /// How many edits arrived, including those the list no longer keeps.
    arrived: usize,
    /// Whether the list is shown over the canvas. An edit shows it, and
    /// **Hide** hides it until the next edit.
    shown: bool,
}

impl McpFeed {
    /// Adds an edit and shows the list.
    pub(super) fn add(&mut self, words: String) {
        self.edits.push_front(words);
        self.edits.truncate(KEPT);
        self.arrived += 1;
        self.shown = true;
    }

    /// Forgets the edits: another picture opened.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn show(&mut self, shown: bool) {
        self.shown = shown && !self.edits.is_empty();
    }

    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    /// Whether the list has edits and is hidden, so History offers to
    /// show it.
    pub(super) fn hidden_with_edits(&self) -> bool {
        !self.shown && !self.edits.is_empty()
    }

    /// The edits, the latest first.
    pub(super) fn edits(&self) -> impl Iterator<Item = &str> {
        self.edits.iter().map(String::as_str)
    }

    pub(super) fn arrived(&self) -> usize {
        self.arrived
    }
}

/// Where the list is drawn in the area it is over.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum FeedCorner {
    /// Over the canvas: the top right corner.
    Top,
    /// Over Picture setup, the start page and the page of a stacking run,
    /// whose own buttons are at the top right: the bottom right corner.
    Bottom,
}

/// What the list shows for a request that acts on the picture without
/// editing the document, or `None` for a request that only reads or moves
/// the view. `undone` and `redone` are the edit Undo or Redo acted on.
fn action_words(
    method: &str,
    params: &serde_json::Value,
    undone: Option<&str>,
    redone: Option<&str>,
) -> Option<String> {
    let has = |name: &str| !params[name].is_null();
    let on = |name: &str| params[name] == serde_json::json!(true);
    Some(match method {
        // A picture from light frames, and its stacks.
        "scan_frames"
            if [
                "inputs",
                "target",
                "panels",
                "leave_out",
                "calibration",
                "stacking",
            ]
            .into_iter()
            .any(has) =>
        {
            "Chose light frames for a new picture".to_string()
        }
        "stack_frames" | "stack_chosen_frames" => {
            "Started stacking light frames into a picture".to_string()
        }
        "stacking_run" if on("again") => "Started stacking the same folders again".to_string(),
        "update_stacks" if on("fresh") => "Started stacking every frame again".to_string(),
        "update_stacks" => "Started an update of the stacks".to_string(),
        "stacking" if has("add") || has("remove") => {
            "Changed the folders the picture is stacked from".to_string()
        }
        "server_stacks" if params["wbpp"] == true => {
            "Started opening the picture from the stacks WBPP made".to_string()
        }
        "server_stacks" if params["wbpp"] == false => {
            "Started opening the picture from the stacks PSF Guard made".to_string()
        }
        "server_stacks" if on("update") => {
            "Started an update of the stacks from the server".to_string()
        }
        // A picture's stack files.
        "stack_files" if ["add", "set", "remove", "clear"].into_iter().any(has) => {
            "Changed the stack files for a new picture".to_string()
        }
        "picture_files" if on("apply") => {
            "Started preparing the picture again from its stack files".to_string()
        }
        "picture_files" if on("discard") => {
            "Discarded the changes to the picture's stack files".to_string()
        }
        "picture_files" if has("set") => {
            "Changed what a stack file of the picture holds".to_string()
        }
        "picture_files" if has("add") => {
            "Added stack files to the list in Picture setup".to_string()
        }
        "add_input_file" if on("stars") => "Added stars from a file".to_string(),
        "add_input_file" if on("comet") => "Added a comet stack from a file".to_string(),
        "add_input_file" => "Added an input from a file".to_string(),
        "undo" => format!("Undo: {}", undone?),
        "redo" => format!("Redo: {}", redone?),
        "take_snapshot" => "Took a snapshot".to_string(),
        "restore_snapshot" => "Went back to a snapshot".to_string(),
        "delete_snapshot" => "Deleted a snapshot".to_string(),
        "run_tools" => "Started a run of the tools".to_string(),
        "stop_run" => "Stopped the run".to_string(),
        "export" => "Exported the picture".to_string(),
        "save_picture_to_server" => "Saved the picture to the server".to_string(),
        _ => return None,
    })
}

impl Studio {
    /// Adds what the request `method` did to the list over the canvas,
    /// once it is answered and its edit is in History: an action such as
    /// Undo, else the edit it made to the document. `before` is
    /// [`Self::history_counts`] before the request.
    pub(super) fn note_mcp_request(
        &mut self,
        method: &str,
        params: &serde_json::Value,
        done: bool,
        before: (usize, usize, u64),
    ) {
        // A request that left History as it was edited nothing: Undo with
        // nothing to undo, or a request that only reads.
        let changed = self.history_counts() != before;
        let action = match method {
            "undo" | "redo" if !changed => None,
            _ if !done => None,
            _ => action_words(
                method,
                params,
                self.history.last_undone(),
                self.history.last_done(),
            ),
        };
        let words = action.or_else(|| {
            (changed && !matches!(method, "undo" | "redo"))
                .then(|| self.history.last_done().map(str::to_string))
                .flatten()
        });
        if let Some(words) = words {
            self.mcp_feed.add(words);
        }
    }

    /// The list of edits made through the MCP server, in `corner` of the
    /// area it is drawn over, while it is shown.
    pub(super) fn mcp_feed_panel(
        &self,
        corner: FeedCorner,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.mcp_feed.shown() {
            return None;
        }
        let arrived = self.mcp_feed.arrived();
        let heading = if arrived == 1 {
            "1 edit through the MCP server".to_string()
        } else {
            format!("{arrived} edits through the MCP server")
        };
        let rows = self
            .mcp_feed
            .edits()
            .enumerate()
            .map(|(position, words)| {
                div()
                    .text_xs()
                    .text_color(rgb(if position == 0 { TEXT } else { QUIET }))
                    .child(words.to_string())
            })
            .collect::<Vec<_>>();
        Some(
            div()
                .id("mcp-feed")
                .absolute()
                .map(|panel| match corner {
                    FeedCorner::Top => panel.top(px(10.0)),
                    FeedCorner::Bottom => panel.bottom(px(10.0)),
                })
                .right(px(10.0))
                .w(px(300.0))
                .max_h(px(220.0))
                .overflow_y_scroll()
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_md()
                .bg(rgb(PANE))
                .border_1()
                .border_color(rgb(CONTROL))
                .text_color(rgb(TEXT))
                .occlude()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(heading),
                        )
                        .child(
                            div()
                                .id("mcp-feed-hide")
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(QUIET))
                                .role(gpui::Role::Button)
                                .aria_label("Hide the edits made through the MCP server")
                                .child("Hide")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.mcp_feed.show(false);
                                    cx.notify();
                                })),
                        ),
                )
                .children(rows)
                .children(Self::help(
                    "A program connected to PSF Studio did these, the latest first. History marks each edit of the picture MCP, and Undo takes it back like your own.",
                ))
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: serde_json::Value = serde_json::Value::Null;

    #[test]
    fn an_edit_shows_the_list_and_hide_lasts_until_the_next_edit() {
        let mut feed = McpFeed::default();
        assert!(!feed.shown());
        feed.show(true);
        assert!(!feed.shown(), "a list with no edits is not shown");
        feed.add("Layer Red: opacity 1 to 0.5".to_string());
        assert!(feed.shown());
        feed.show(false);
        assert!(feed.hidden_with_edits());
        feed.add("Added a Tone and color step".to_string());
        assert!(feed.shown());
        assert_eq!(
            feed.edits().collect::<Vec<_>>(),
            ["Added a Tone and color step", "Layer Red: opacity 1 to 0.5"]
        );
        feed.clear();
        assert!(!feed.shown() && !feed.hidden_with_edits());
    }

    #[test]
    fn the_list_keeps_the_latest_edits_and_counts_them_all() {
        let mut feed = McpFeed::default();
        for edit in 0..KEPT + 5 {
            feed.add(format!("edit {edit}"));
        }
        assert_eq!(feed.arrived(), KEPT + 5);
        assert_eq!(feed.edits().count(), KEPT);
        assert_eq!(
            feed.edits().next(),
            Some(format!("edit {}", KEPT + 4).as_str())
        );
    }

    #[test]
    fn requests_that_act_without_editing_are_worded_and_reads_are_not() {
        assert_eq!(
            action_words("undo", &NONE, Some("Layer Red: opacity 1 to 0.5"), None).as_deref(),
            Some("Undo: Layer Red: opacity 1 to 0.5")
        );
        assert_eq!(action_words("undo", &NONE, None, None), None);
        assert_eq!(
            action_words("run_tools", &NONE, None, None).as_deref(),
            Some("Started a run of the tools")
        );
        for read in ["state", "busy", "capture", "sample", "select", "set_view"] {
            assert_eq!(action_words(read, &NONE, None, None), None, "{read}");
        }
    }

    /// The requests that stack light frames and change a picture's stack
    /// files are listed. The same methods with nothing to change only
    /// read, and are not.
    #[test]
    fn stacking_and_stack_file_requests_are_worded_and_their_reads_are_not() {
        use serde_json::json;
        let words =
            |method: &str, params: serde_json::Value| action_words(method, &params, None, None);
        for (method, params, expected) in [
            (
                "scan_frames",
                json!({ "inputs": ["/frames"] }),
                "Chose light frames for a new picture",
            ),
            (
                "stack_chosen_frames",
                json!({}),
                "Started stacking light frames into a picture",
            ),
            (
                "update_stacks",
                json!({ "fresh": true }),
                "Started stacking every frame again",
            ),
            (
                "update_stacks",
                json!({}),
                "Started an update of the stacks",
            ),
            (
                "stacking",
                json!({ "remove": ["/frames"] }),
                "Changed the folders the picture is stacked from",
            ),
            (
                "picture_files",
                json!({ "set": { "file": "/a.fits", "holds": "stars" }, "apply": true }),
                "Started preparing the picture again from its stack files",
            ),
            (
                "picture_files",
                json!({ "add": ["/a.fits"] }),
                "Added stack files to the list in Picture setup",
            ),
            (
                "add_input_file",
                json!({ "path": "/a.fits", "stars": true }),
                "Added stars from a file",
            ),
        ] {
            assert_eq!(words(method, params).as_deref(), Some(expected), "{method}");
        }
        assert_eq!(
            words("server_stacks", json!({ "update": true })).as_deref(),
            Some("Started an update of the stacks from the server")
        );
        assert_eq!(
            words("server_stacks", json!({ "wbpp": true })).as_deref(),
            Some("Started opening the picture from the stacks WBPP made")
        );
        assert_eq!(words("server_stacks", json!({ "check": true })), None);
        for read in [
            "scan_frames",
            "stacking",
            "stacking_run",
            "picture_files",
            "stack_files",
        ] {
            assert_eq!(words(read, json!({})), None, "{read}");
        }
        assert_eq!(words("stacking", json!({ "check": true })), None);
    }
}
