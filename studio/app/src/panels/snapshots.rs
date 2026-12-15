//! Snapshots: the document and its whole history as they were at a moment
//! a person chose, kept beside the picture.
//!
//! Undo and Redo walk one line of edits, and a new edit made after going
//! back drops the edits that were ahead. A snapshot keeps them: it holds
//! the history's file as it was when the snapshot was taken, with the edits
//! to undo, the edits to redo and the document between them. Going back to
//! a snapshot puts all of that back, so the History panel is as it was
//! then.
//!
//! The snapshots are in a file of their own, `<picture>.snapshots.json`,
//! written when a snapshot is taken, renamed or deleted. The history's
//! file is written after every edit, and would be many times its size
//! with them in it.

use super::history::History;
use super::Studio;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The most snapshots a picture keeps. One more takes the place of the
/// oldest that Studio took itself, else of the oldest.
const MOST: usize = 100;

/// One snapshot.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    pub id: Uuid,
    pub name: String,
    /// When it was taken, in seconds since 1970.
    pub taken: u64,
    /// How many edits the History panel listed as done, and as undone.
    pub done: usize,
    pub undone: usize,
    /// Whether Studio took it itself, before going back to another.
    pub automatic: bool,
    /// The history as its file holds it ([`History::to_file`]).
    history: Vec<u8>,
}

/// A snapshot as the file keeps it: the history's bytes as hexadecimal.
#[derive(Serialize, Deserialize)]
struct KeptSnapshot {
    id: Uuid,
    name: String,
    taken: u64,
    done: usize,
    undone: usize,
    #[serde(default)]
    automatic: bool,
    history: String,
}

#[derive(Serialize, Deserialize)]
struct Kept {
    version: u32,
    snapshots: Vec<KeptSnapshot>,
}

/// A picture's snapshots, oldest first.
#[derive(Default)]
pub(super) struct Snapshots {
    list: Vec<Snapshot>,
    /// How many times the snapshots changed: what tells their file is
    /// behind.
    changes: u64,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

impl Snapshots {
    pub(super) fn list(&self) -> &[Snapshot] {
        &self.list
    }

    pub(super) fn changes(&self) -> u64 {
        self.changes
    }

    pub(super) fn get(&self, id: Uuid) -> Option<&Snapshot> {
        self.list.iter().find(|snapshot| snapshot.id == id)
    }

    /// The name a snapshot taken now gets when a person gives none:
    /// `Snapshot 3` after two have had such names.
    fn next_name(&self) -> String {
        let last = self
            .list
            .iter()
            .filter_map(|snapshot| snapshot.name.strip_prefix("Snapshot ")?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        format!("Snapshot {}", last + 1)
    }

    /// Whether any snapshot's document, or any edit in its history,
    /// contains `text`, such as a kept file's SHA-256: a file a snapshot
    /// shows is kept while the snapshot is.
    pub(super) fn mentions(&self, text: &str) -> bool {
        use std::io::Read;
        self.list.iter().any(|snapshot| {
            let mut history = Vec::new();
            flate2::read::GzDecoder::new(snapshot.history.as_slice())
                .read_to_end(&mut history)
                .is_ok()
                && history
                    .windows(text.len().max(1))
                    .any(|part| part == text.as_bytes())
        })
    }

    /// Whether a snapshot holds exactly `history`.
    fn holds(&self, history: &[u8]) -> bool {
        self.list.iter().any(|snapshot| snapshot.history == history)
    }

    /// Takes a snapshot of `history` at `taken`, named `name` or by its
    /// number, and returns its id.
    pub(super) fn take(
        &mut self,
        name: Option<String>,
        history: &History,
        taken: u64,
        automatic: bool,
    ) -> Uuid {
        let (done, undone) = history.words();
        let name = name
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.next_name());
        let snapshot = Snapshot {
            id: Uuid::new_v4(),
            name,
            taken,
            done: done.len(),
            undone: undone.len(),
            automatic,
            history: history.to_file(),
        };
        let id = snapshot.id;
        self.list.push(snapshot);
        if self.list.len() > MOST {
            let oldest = self
                .list
                .iter()
                .position(|snapshot| snapshot.automatic)
                .unwrap_or(0);
            self.list.remove(oldest);
        }
        self.changes += 1;
        id
    }

    /// Deletes the snapshot `id`. Returns whether there was one.
    pub(super) fn delete(&mut self, id: Uuid) -> bool {
        let before = self.list.len();
        self.list.retain(|snapshot| snapshot.id != id);
        let deleted = self.list.len() != before;
        if deleted {
            self.changes += 1;
        }
        deleted
    }

    /// Names the snapshot `id`. A name of nothing but spaces is refused.
    pub(super) fn rename(&mut self, id: Uuid, name: &str) -> bool {
        let name = name.trim();
        let Some(snapshot) = self.list.iter_mut().find(|snapshot| snapshot.id == id) else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        if snapshot.name != name {
            snapshot.name = name.to_string();
            // A snapshot a person named is theirs to keep.
            snapshot.automatic = false;
            self.changes += 1;
        }
        true
    }

    /// The snapshots as their file holds them.
    pub(super) fn to_file(&self) -> Vec<u8> {
        let kept = Kept {
            version: 1,
            snapshots: self
                .list
                .iter()
                .map(|snapshot| KeptSnapshot {
                    id: snapshot.id,
                    name: snapshot.name.clone(),
                    taken: snapshot.taken,
                    done: snapshot.done,
                    undone: snapshot.undone,
                    automatic: snapshot.automatic,
                    history: hex(&snapshot.history),
                })
                .collect(),
        };
        serde_json::to_vec(&kept).unwrap_or_default()
    }

    /// The snapshots a file holds, or `None` for a file that is not one
    /// this build reads. A snapshot whose history cannot be read is left
    /// out.
    pub(super) fn from_file(file: &[u8]) -> Option<Self> {
        let kept = serde_json::from_slice::<Kept>(file).ok()?;
        if kept.version != 1 {
            return None;
        }
        let list = kept
            .snapshots
            .into_iter()
            .filter_map(|snapshot| {
                let history = from_hex(&snapshot.history)?;
                History::of_file(&history)?;
                Some(Snapshot {
                    id: snapshot.id,
                    name: snapshot.name,
                    taken: snapshot.taken,
                    done: snapshot.done,
                    undone: snapshot.undone,
                    automatic: snapshot.automatic,
                    history,
                })
            })
            .collect();
        Some(Self { list, changes: 0 })
    }
}

/// How long ago `taken` was at `now`, both in seconds since 1970, in a
/// word or two.
pub(super) fn age(taken: u64, now: u64) -> String {
    let seconds = now.saturating_sub(taken);
    let count = |number: u64, unit: &str| format!("{number} {unit} ago");
    match seconds {
        0..60 => "just now".to_string(),
        60..3600 => count(seconds / 60, "min"),
        3600..86_400 => count(seconds / 3600, "h"),
        _ => count(seconds / 86_400, "d"),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The file a document's snapshots are kept in: beside the document, named
/// after it.
pub(super) fn snapshots_file(document: &std::path::Path) -> std::path::PathBuf {
    psf_studio_core::workspace::snapshots_path(document)
}

impl Studio {
    fn snapshots_path(&self) -> Option<std::path::PathBuf> {
        self.document_path().map(snapshots_file)
    }

    /// Takes in the snapshots kept beside the picture just opened. A
    /// picture with none, or with a file this build does not read, starts
    /// with none.
    pub(super) fn restore_snapshots(&mut self) {
        self.snapshot_deleting = None;
        self.snapshots = self
            .snapshots_path()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|file| Snapshots::from_file(&file))
            .unwrap_or_default();
        self.snapshots_kept = self.snapshots.changes();
    }

    /// Writes the snapshots beside the document when they have changed.
    /// With none left, their file is deleted.
    pub(super) fn keep_snapshots(&mut self) {
        if self.snapshots.changes() == self.snapshots_kept {
            return;
        }
        let Some(path) = self.snapshots_path() else {
            return;
        };
        if self.snapshots.list().is_empty() {
            let _ = std::fs::remove_file(&path);
        } else {
            let temporary = path.with_extension("json.saving");
            let written = std::fs::write(&temporary, self.snapshots.to_file())
                .and_then(|()| std::fs::rename(&temporary, &path));
            if written.is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
        }
        // A file that could not be written is tried again after the next
        // change, not four times a second.
        self.snapshots_kept = self.snapshots.changes();
    }

    /// Takes a snapshot of the document and its history as they are now,
    /// wherever the History panel stands, and returns its id.
    pub(super) fn take_snapshot(&mut self, name: Option<String>) -> Uuid {
        // The edit under way is part of what is kept.
        self.note_edit();
        let id = self.snapshots.take(name, &self.history, now(), false);
        self.keep_snapshots();
        id
    }

    /// Goes back to the snapshot `id`: the document and the History panel
    /// become what they were when it was taken. What is open now is kept
    /// first, as a snapshot Studio takes itself, unless a snapshot already
    /// holds exactly that.
    pub(super) fn go_to_snapshot(&mut self, id: Uuid) -> Result<(), String> {
        self.note_edit();
        let snapshot = self
            .snapshots
            .get(id)
            .ok_or("no snapshot has that id")?
            .clone();
        let mut history = History::of_file(&snapshot.history)
            .ok_or("the snapshot's history could not be read")?;
        if !self.snapshots.holds(&self.history.to_file()) {
            self.snapshots.take(
                Some(format!("Before “{}”", snapshot.name)),
                &self.history,
                now(),
                true,
            );
        }
        // The history's file is behind whatever it held.
        history.follow(&self.history);
        let text = history.current().to_string();
        self.history = history;
        self.snapshot_deleting = None;
        self.restore_document(&text);
        self.keep_snapshots();
        Ok(())
    }

    pub(super) fn delete_snapshot(&mut self, id: Uuid) -> bool {
        self.snapshot_deleting = None;
        let deleted = self.snapshots.delete(id);
        self.keep_snapshots();
        deleted
    }

    pub(super) fn rename_snapshot(&mut self, id: Uuid, name: &str) -> bool {
        let renamed = self.snapshots.rename(id, name);
        self.keep_snapshots();
        renamed
    }

    /// Starts naming the snapshot `id` in its row: a field that holds
    /// `typed`, which Return saves and Esc leaves as it was.
    fn start_snapshot_rename(
        &mut self,
        id: Uuid,
        typed: String,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let focus = self
            .snapshot_rename_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        self.snapshot_deleting = None;
        self.snapshot_renaming = Some((id, typed));
        focus.focus(window, cx);
    }

    /// Saves the name typed for the snapshot being named. An empty name
    /// keeps the one it has.
    fn finish_snapshot_rename(&mut self) {
        if let Some((id, typed)) = self.snapshot_renaming.take() {
            let name: String = typed
                .chars()
                .filter(|letter| !letter.is_control())
                .collect();
            if !name.trim().is_empty() {
                self.rename_snapshot(id, &name);
            }
        }
    }

    /// The field a snapshot is named in: what is typed, the name it keeps
    /// when nothing is, and how to finish.
    fn snapshot_name_field(
        &self,
        typed: &str,
        kept: &str,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        use super::panes::{CONTROL, QUIET, SELECTED, TEXT};
        use gpui::{div, prelude::*, px, rgb};
        let focus = self
            .snapshot_rename_focus
            .clone()
            .unwrap_or_else(|| cx.focus_handle());
        // The field takes the keyboard while it is open.
        let caret = "▏";
        let shown = if typed.is_empty() {
            div().text_color(rgb(QUIET)).child(format!("{caret}{kept}"))
        } else {
            div().text_color(rgb(TEXT)).child(format!("{typed}{caret}"))
        };
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div()
                    .id("snapshot-name-field")
                    .track_focus(&focus)
                    .min_w(px(120.0))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .bg(rgb(CONTROL))
                    .border_1()
                    .border_color(rgb(SELECTED))
                    .text_xs()
                    .cursor_text()
                    .child(shown)
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        let keystroke = &event.keystroke;
                        let Some((_, field)) = this.snapshot_renaming.as_mut() else {
                            return;
                        };
                        if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
                            if let Some(text) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                field.push_str(text.trim());
                            }
                        } else if keystroke.key == "backspace" {
                            if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                                field.clear();
                            } else {
                                field.pop();
                            }
                        } else if keystroke.key == "enter" {
                            this.finish_snapshot_rename();
                        } else if keystroke.key == "escape" {
                            this.snapshot_renaming = None;
                        } else if !keystroke.modifiers.secondary(cx)
                            && !keystroke.modifiers.control
                            && let Some(letters) = &keystroke.key_char
                        {
                            field.push_str(letters);
                        } else {
                            return;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })),
            )
            .child(Self::note("Return to save, Esc to keep"))
    }

    /// The snapshots as the control socket lists them, oldest first.
    pub(super) fn control_snapshots(&self) -> serde_json::Value {
        let now = now();
        let current = self.history.to_file();
        serde_json::json!({
            "snapshots": self.snapshots.list().iter().map(|snapshot| serde_json::json!({
                "id": snapshot.id.to_string(),
                "name": snapshot.name,
                "taken": snapshot.taken,
                "age": age(snapshot.taken, now),
                "edits_done": snapshot.done,
                "edits_undone": snapshot.undone,
                "automatic": snapshot.automatic,
                // Whether the document and its history are this snapshot's.
                "current": snapshot.history == current,
            })).collect::<Vec<_>>(),
        })
    }

    /// The snapshots as the panel lists them, newest first: a button that
    /// takes one, then each with its name, what it holds and how old it
    /// is. A click goes back to it; its × asks, then deletes it.
    pub(super) fn snapshot_rows(&self, cx: &mut gpui::Context<Self>) -> gpui::Div {
        use super::panes::{QUIET, SELECTED, TEXT};
        use gpui::{div, prelude::*, rgb};
        let now = now();
        let current = self.history.to_file();
        let rows = self
            .snapshots
            .list()
            .iter()
            .rev()
            .enumerate()
            .map(|(index, snapshot)| {
                let id = snapshot.id;
                let asking = self.snapshot_deleting == Some(id);
                if let Some((_, typed)) = self
                    .snapshot_renaming
                    .as_ref()
                    .filter(|(renaming, _)| *renaming == id)
                {
                    return self.snapshot_name_field(typed, &snapshot.name, cx);
                }
                let holds = match snapshot.undone {
                    0 => format!("{} edits", snapshot.done),
                    undone => format!("{} edits, {undone} undone", snapshot.done),
                };
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id(("snapshot", index))
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .when(snapshot.history == current, |row| row.bg(rgb(SELECTED)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(TEXT))
                                    .truncate()
                                    .child(snapshot.name.clone()),
                            )
                            .child(Self::note(format!(
                                "{holds} · {}",
                                age(snapshot.taken, now)
                            )))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(error) = this.go_to_snapshot(id) {
                                    this.say(&format!("Not opened: {error}."));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Self::button("Rename", ("snapshot-rename", index), false)
                            .text_color(rgb(QUIET))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let name = this
                                    .snapshots
                                    .get(id)
                                    .map(|snapshot| snapshot.name.clone())
                                    .unwrap_or_default();
                                this.start_snapshot_rename(id, name, window, cx);
                                cx.stop_propagation();
                                cx.notify();
                            })),
                    )
                    .child(if asking {
                        Self::act(
                            "Delete",
                            ("snapshot-delete", index),
                            true,
                            cx,
                            move |this| {
                                this.delete_snapshot(id);
                            },
                        )
                    } else {
                        Self::act("×", ("snapshot-ask", index), false, cx, move |this| {
                            this.snapshot_deleting = Some(id);
                        })
                        .text_color(rgb(QUIET))
                    })
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_0p5()
            .child(
                div().flex().child(
                    Self::button("Take snapshot", "snapshot-take", false).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.finish_snapshot_rename();
                            let id = this.take_snapshot(None);
                            // Named at once, or left with its number.
                            this.start_snapshot_rename(id, String::new(), window, cx);
                            cx.notify();
                        },
                    )),
                ),
            )
            .children(rows)
            .children(Self::help(
                "A snapshot keeps the picture and its whole History, with the edits you have undone. Type a name as you take one, or click Rename later. Click a snapshot to go back to it; what is open is kept as a snapshot first. × deletes a snapshot.",
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn history(texts: &[&str]) -> History {
        let mut history = History::default();
        history.reset(texts[0].to_string());
        for text in &texts[1..] {
            history.note(
                text.to_string(),
                Instant::now(),
                Default::default(),
                |_, after| format!("to {after}"),
            );
        }
        history
    }

    /// A snapshot taken after going back holds the edits ahead too, and
    /// going back to it brings them back after a new edit dropped them.
    #[test]
    fn a_snapshot_keeps_the_edits_a_new_edit_drops() {
        let mut edited = history(&["a", "b", "c", "d"]);
        edited.undo();
        edited.undo();
        let mut snapshots = Snapshots::default();
        let id = snapshots.take(None, &edited, 100, false);
        let kept = snapshots.get(id).unwrap();
        assert_eq!(
            (kept.name.as_str(), kept.done, kept.undone),
            ("Snapshot 1", 1, 2)
        );

        // A new edit from there drops "to c" and "to d".
        edited.note(
            "x".to_string(),
            Instant::now(),
            Default::default(),
            |_, _| "to x".to_string(),
        );
        assert_eq!(edited.words(), (vec!["to b", "to x"], vec![]));

        let back = History::of_file(&snapshots.get(id).unwrap().history).unwrap();
        assert_eq!(back.current(), "b");
        assert_eq!(back.words(), (vec!["to b"], vec!["to c", "to d"]));
    }

    /// The snapshots come back from their file as they were, and a file
    /// of another version, or of something else, holds none to read.
    #[test]
    fn snapshots_are_read_back_from_their_file() {
        let mut snapshots = Snapshots::default();
        let first = snapshots.take(
            Some("  Before the stars  ".to_string()),
            &history(&["a", "b"]),
            5,
            false,
        );
        snapshots.take(None, &history(&["a", "b", "c"]), 9, true);
        let read = Snapshots::from_file(&snapshots.to_file()).unwrap();
        assert_eq!(read.list(), snapshots.list());
        assert_eq!(read.get(first).unwrap().name, "Before the stars");
        assert_eq!(read.changes(), 0);

        assert!(Snapshots::from_file(b"not a file of snapshots").is_none());
        assert!(Snapshots::from_file(br#"{"version":2,"snapshots":[]}"#).is_none());
        // A snapshot whose history cannot be read is left out.
        let broken = br#"{"version":1,"snapshots":[{"id":"7b0e2f0c-6d0f-4b53-9d2a-0f3c3a3d2b11","name":"x","taken":1,"done":0,"undone":0,"history":"zz"}]}"#;
        assert!(Snapshots::from_file(broken).unwrap().list().is_empty());
    }

    /// Names count up, a snapshot can be renamed and deleted, and each
    /// change is one more to write.
    #[test]
    fn snapshots_are_named_renamed_and_deleted() {
        let edited = history(&["a", "b"]);
        let mut snapshots = Snapshots::default();
        let first = snapshots.take(None, &edited, 1, false);
        let second = snapshots.take(None, &edited, 2, false);
        assert_eq!(snapshots.get(second).unwrap().name, "Snapshot 2");
        assert!(snapshots.rename(first, " Stars done "));
        assert_eq!(snapshots.get(first).unwrap().name, "Stars done");
        assert!(!snapshots.rename(first, "   "));
        assert!(!snapshots.rename(Uuid::new_v4(), "x"));
        // The next number follows the largest in use, not the count.
        assert!(snapshots.delete(first));
        assert!(!snapshots.delete(first));
        let third = snapshots.take(None, &edited, 3, false);
        assert_eq!(snapshots.get(third).unwrap().name, "Snapshot 3");
        assert_eq!(snapshots.changes(), 5);
        assert!(snapshots.holds(&edited.to_file()));
        assert!(!snapshots.holds(&history(&["a"]).to_file()));
    }

    /// A file a snapshot's history shows is found in it, so its copy is
    /// kept while the snapshot is.
    #[test]
    fn a_snapshot_mentions_what_its_history_holds() {
        let mut snapshots = Snapshots::default();
        assert!(!snapshots.mentions("abc123"));
        let id = snapshots.take(None, &history(&["a file abc123", "none"]), 1, false);
        assert!(snapshots.mentions("abc123"));
        assert!(snapshots.mentions("none"));
        assert!(!snapshots.mentions("def456"));
        snapshots.delete(id);
        assert!(!snapshots.mentions("abc123"));
    }

    /// Past the most a picture keeps, the oldest Studio took itself goes
    /// first, and a person's oldest only when there is none.
    #[test]
    fn the_oldest_automatic_snapshot_makes_room() {
        let edited = history(&["a"]);
        let mut snapshots = Snapshots::default();
        let mine = snapshots.take(Some("Mine".to_string()), &edited, 0, false);
        let automatic = snapshots.take(None, &edited, 1, true);
        for at in 0..MOST - 1 {
            snapshots.take(None, &edited, 2 + at as u64, false);
        }
        assert_eq!(snapshots.list().len(), MOST);
        assert!(snapshots.get(mine).is_some());
        assert!(snapshots.get(automatic).is_none());
        snapshots.take(None, &edited, 500, false);
        assert!(snapshots.get(mine).is_none());
    }

    #[test]
    fn an_age_is_a_word_or_two() {
        assert_eq!(age(100, 130), "just now");
        assert_eq!(age(100, 100 + 5 * 60), "5 min ago");
        assert_eq!(age(100, 100 + 3 * 3600 + 5), "3 h ago");
        assert_eq!(age(100, 100 + 2 * 86_400), "2 d ago");
        // A clock set back does not make a snapshot of the future.
        assert_eq!(age(200, 100), "just now");
    }

    #[test]
    fn bytes_go_to_hexadecimal_and_back() {
        let bytes = [0u8, 1, 0x7f, 0x80, 0xff];
        assert_eq!(hex(&bytes), "00017f80ff");
        assert_eq!(from_hex("00017f80ff").unwrap(), bytes);
        assert!(from_hex("0").is_none());
        assert!(from_hex("zz").is_none());
    }
}
