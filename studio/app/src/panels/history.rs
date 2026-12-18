//! Undo, Redo and the History panel: the document as it was before each
//! edit, and each edit in a few words.

use super::Studio;
use crate::studio_model::{Document, Row};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Changes of one continuing edit closer together than this are one edit,
/// so a slider dragged across its range is undone at once.
const MERGE: Duration = Duration::from_millis(700);

/// The most edits Undo goes back through.
const DEPTH: usize = 200;

/// Who made an edit: a person in the window, or a program through the MCP
/// server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Maker {
    #[default]
    Person,
    Mcp,
}

impl Maker {
    fn is_person(&self) -> bool {
        *self == Self::Person
    }
}

/// One edit: the document's text on one side of it, the edit in a few
/// words, and who made it.
struct Edit {
    text: String,
    words: String,
    by: Maker,
    /// The continuing edit it was, such as one slider's drag, which later
    /// changes of the same edit join.
    continuing: Option<u64>,
}

/// An edit as the History panel lists it: its words and who made it.
pub(super) type EditRow<'a> = (&'a str, Maker);

/// One edit as the history's file keeps it.
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptEdit {
    text: String,
    words: String,
    /// Absent for a person's edit, and in a file written before edits
    /// recorded who made them.
    #[serde(default, skip_serializing_if = "Maker::is_person")]
    by: Maker,
}

/// The history as a file keeps it beside the document: the edits to undo,
/// the edits to redo, and the document they lead to.
#[derive(serde::Serialize, serde::Deserialize)]
struct Kept {
    version: u32,
    current: String,
    undo: Vec<KeptEdit>,
    redo: Vec<KeptEdit>,
}

/// What an edit made while the history was not kept is called: the
/// document changed on another computer, or in a Studio that kept no
/// history.
const CHANGED_ELSEWHERE: &str = "Changed outside this history";

/// The document's edits, kept as the document's text before each.
#[derive(Default)]
pub(super) struct History {
    /// How many times the edits changed: what tells the history's file is
    /// behind.
    changes: u64,
    /// The document before each edit, the last edit last.
    undo: Vec<Edit>,
    /// The document after each edit undone, the last undone last.
    redo: Vec<Edit>,
    /// The document as it is now.
    current: String,
    /// When the document last changed, while a change may still join it.
    changed_at: Option<Instant>,
    /// The continuing edit the next change belongs to, when it is one.
    next_continues: Option<u64>,
}

impl History {
    /// Starts again from `document`, with nothing to undo.
    pub(super) fn reset(&mut self, document: String) {
        *self = Self {
            current: document,
            ..Self::default()
        };
    }

    /// Marks the next change as part of the continuing edit `key`, such as
    /// one slider's drag: it joins the last edit when that was the same
    /// continuing edit, soon before.
    pub(super) fn continues(&mut self, key: u64) {
        self.next_continues = Some(key);
    }

    /// Records the document as it is `now`. A change joins the last edit
    /// only when both are the same continuing edit, marked by
    /// [`Self::continues`], and it comes soon after. Any other change, such
    /// as a click or a request from the control socket, is an edit of its
    /// own. `describe` words the edit from the document's text before it
    /// and after it, and `by` is who made it. Returns whether the document
    /// changed.
    pub(super) fn note(
        &mut self,
        now: String,
        at: Instant,
        by: Maker,
        describe: impl FnOnce(&str, &str) -> String,
    ) -> bool {
        let continuing = self.next_continues.take();
        if now == self.current {
            return false;
        }
        let joins = continuing.is_some()
            && self
                .changed_at
                .is_some_and(|last| at.saturating_duration_since(last) < MERGE)
            && self
                .undo
                .last()
                .is_some_and(|last| last.continuing == continuing);
        self.changes += 1;
        let before = std::mem::replace(&mut self.current, now);
        if joins {
            let last = self.undo.last_mut().expect("an edit to join");
            last.words = describe(&last.text, &self.current);
        } else {
            let words = describe(&before, &self.current);
            self.undo.push(Edit {
                text: before,
                words,
                by,
                continuing,
            });
            if self.undo.len() > DEPTH {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.changed_at = Some(at);
        true
    }

    /// Takes the document as it is `now` into the last edit, when the
    /// edits have not changed since `changes`: Studio finishing an edit
    /// it started, such as a new step's measured starting values. Undo
    /// then goes back to before that edit. Returns false, and changes
    /// nothing, when another edit came between.
    pub(super) fn amend(&mut self, now: String, changes: u64) -> bool {
        if self.changes != changes || self.undo.is_empty() {
            return false;
        }
        if now != self.current {
            self.changes += 1;
            self.current = now;
        }
        true
    }

    /// Takes the document as it is `now` without an edit to undo: a change
    /// Studio made itself, such as the inputs a new store brought or the
    /// file an external editor saved. The edits before it keep their
    /// places, and the next change is an edit of its own. A change counts
    /// as one, so the history's file is written again with the document it
    /// leads to.
    pub(super) fn absorb(&mut self, now: String) {
        if now != self.current {
            self.changes += 1;
        }
        self.current = now;
        self.changed_at = None;
        self.next_continues = None;
    }

    /// The document before the last edit, which becomes the document.
    pub(super) fn undo(&mut self) -> Option<&str> {
        let Edit {
            text,
            words,
            by,
            continuing,
        } = self.undo.pop()?;
        self.changes += 1;
        let after = std::mem::replace(&mut self.current, text);
        self.redo.push(Edit {
            text: after,
            words,
            by,
            continuing,
        });
        self.changed_at = None;
        Some(&self.current)
    }

    /// The document after the last edit undone, which becomes the
    /// document.
    pub(super) fn redo(&mut self) -> Option<&str> {
        let Edit {
            text,
            words,
            by,
            continuing,
        } = self.redo.pop()?;
        self.changes += 1;
        let before = std::mem::replace(&mut self.current, text);
        self.undo.push(Edit {
            text: before,
            words,
            by,
            continuing,
        });
        self.changed_at = None;
        Some(&self.current)
    }

    /// Every edit in a few words, oldest first: those done, then those
    /// undone that Redo makes again. The document is after the last done.
    pub(super) fn words(&self) -> (Vec<&str>, Vec<&str>) {
        (
            self.undo.iter().map(|edit| edit.words.as_str()).collect(),
            self.redo
                .iter()
                .rev()
                .map(|edit| edit.words.as_str())
                .collect(),
        )
    }

    /// Every edit as [`Self::words`] lists them, each with who made it.
    pub(super) fn rows(&self) -> (Vec<EditRow<'_>>, Vec<EditRow<'_>>) {
        fn row(edit: &Edit) -> EditRow<'_> {
            (edit.words.as_str(), edit.by)
        }
        (
            self.undo.iter().map(row).collect(),
            self.redo.iter().rev().map(row).collect(),
        )
    }

    /// The last edit done, in a few words: what [`Self::note`] just
    /// recorded, or what Redo just made again.
    pub(super) fn last_done(&self) -> Option<&str> {
        self.undo.last().map(|edit| edit.words.as_str())
    }

    /// The last edit undone, in a few words.
    pub(super) fn last_undone(&self) -> Option<&str> {
        self.redo.last().map(|edit| edit.words.as_str())
    }

    /// Whether the document as it is now, or as any edit to undo or redo
    /// has it, contains `text`: a file's SHA-256, to tell whether Undo or
    /// Redo can bring back a layer that shows that file.
    pub(super) fn mentions(&self, text: &str) -> bool {
        self.current.contains(text)
            || self
                .undo
                .iter()
                .chain(&self.redo)
                .any(|edit| edit.text.contains(text))
    }

    /// [`Self::note`] with every edit worded alike, for the tests.
    #[cfg(test)]
    fn note_plain(&mut self, now: String, at: Instant) -> bool {
        self.note(now, at, Maker::Person, |_, after| format!("to {after}"))
    }

    /// How many times the edits changed since Studio started.
    pub(super) fn changes(&self) -> u64 {
        self.changes
    }

    /// The history as its file holds it: the edits and the document they
    /// lead to, compressed, since each edit is the whole document.
    pub(super) fn to_file(&self) -> Vec<u8> {
        self.kept().bytes()
    }

    /// What the history's file holds, to be written later
    /// ([`HistoryFile::bytes`]).
    pub(super) fn kept(&self) -> HistoryFile {
        let keep = |edits: &[Edit]| -> Vec<KeptEdit> {
            edits
                .iter()
                .map(|edit| KeptEdit {
                    text: edit.text.clone(),
                    words: edit.words.clone(),
                    by: edit.by,
                })
                .collect()
        };
        HistoryFile(Kept {
            version: 1,
            current: self.current.clone(),
            undo: keep(&self.undo),
            redo: keep(&self.redo),
        })
    }

    /// Takes in the edits a history file holds, for the document as it is
    /// now, which this history was reset to. When the file's edits lead to
    /// another document, because the document changed on another computer
    /// or in a Studio that kept no history, the document they lead to is
    /// one more edit to undo, and nothing is left to redo. Returns whether
    /// the file was read.
    pub(super) fn restore_file(&mut self, file: &[u8]) -> bool {
        use std::io::Read;
        let mut text = Vec::new();
        if flate2::read::GzDecoder::new(file)
            .read_to_end(&mut text)
            .is_err()
        {
            return false;
        }
        let Ok(kept) = serde_json::from_slice::<Kept>(&text) else {
            return false;
        };
        if kept.version != 1 {
            return false;
        }
        let edits = |kept: Vec<KeptEdit>| -> Vec<Edit> {
            kept.into_iter()
                .map(|edit| Edit {
                    text: edit.text,
                    words: edit.words,
                    by: edit.by,
                    continuing: None,
                })
                .collect()
        };
        self.undo = edits(kept.undo);
        // A document an older build kept is read in this build's form, as
        // the one that opened was.
        if kept.current == self.current || as_read(&kept.current) == self.current {
            self.redo = edits(kept.redo);
        } else {
            self.redo = Vec::new();
            self.undo.push(Edit {
                text: kept.current,
                words: CHANGED_ELSEWHERE.to_string(),
                by: Maker::Person,
                continuing: None,
            });
        }
        if self.undo.len() > DEPTH {
            let extra = self.undo.len() - DEPTH;
            self.undo.drain(..extra);
        }
        self.changed_at = None;
        self.next_continues = None;
        true
    }

    /// The history a file holds, with the document it leads to: what a
    /// snapshot goes back to. `None` for a file that is not a history.
    pub(super) fn of_file(file: &[u8]) -> Option<Self> {
        use std::io::Read;
        let mut text = Vec::new();
        flate2::read::GzDecoder::new(file)
            .read_to_end(&mut text)
            .ok()?;
        let kept = serde_json::from_slice::<Kept>(&text).ok()?;
        let mut history = Self::default();
        history.reset(kept.current);
        history.restore_file(file).then_some(history)
    }

    /// The document as it is now.
    pub(super) fn current(&self) -> &str {
        &self.current
    }

    /// Counts this history as one change after `before`, which it takes
    /// the place of, so its file is written again.
    pub(super) fn follow(&mut self, before: &Self) {
        self.changes = before.changes + 1;
    }

    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

/// A history as its file holds it, not yet written as text and compressed.
pub(super) struct HistoryFile(Kept);

impl HistoryFile {
    /// The file's bytes. With up to [`DEPTH`] copies of the document this
    /// is slow, so it is done on the history writer's thread
    /// ([`HistoryWriter`]).
    pub(super) fn bytes(&self) -> Vec<u8> {
        use std::io::Write;
        let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = packed.write_all(&serde_json::to_vec(&self.0).unwrap_or_default());
        packed.finish().unwrap_or_default()
    }

    /// Writes the file at `path`, through a temporary file renamed over
    /// it.
    fn write(&self, path: &Path) -> std::io::Result<()> {
        let temporary = path.with_extension("gz.saving");
        let written = std::fs::write(&temporary, self.bytes())
            .and_then(|()| std::fs::rename(&temporary, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        written
    }
}

/// Writes history files on a thread of its own, so the window is not held
/// up while a long history is compressed. The thread runs while files
/// wait to be written.
#[derive(Clone, Default)]
pub(super) struct HistoryWriter(Arc<WriterShared>);

#[derive(Default)]
struct WriterShared {
    /// The files waiting to be written: the newest for each path.
    waiting: Mutex<Vec<(PathBuf, HistoryFile)>>,
    /// Held while a file is written. A file is taken from `waiting` only
    /// while this is held, so an older file of a path is never written
    /// after a newer one.
    writing: Mutex<()>,
    /// Whether the thread is running.
    running: AtomicBool,
}

impl HistoryWriter {
    /// Writes `file` at `path` on the writer's thread. A file of the same
    /// path that is still waiting is dropped for it.
    pub(super) fn write_later(&self, path: PathBuf, file: HistoryFile) {
        {
            let mut waiting = self.0.waiting.lock().expect("history writer");
            waiting.retain(|(at, _)| *at != path);
            waiting.push((path, file));
        }
        if self.0.running.swap(true, Ordering::AcqRel) {
            return;
        }
        let shared = self.0.clone();
        let started = std::thread::Builder::new()
            .name("history".into())
            .spawn(move || shared.run());
        if started.is_err() {
            // With no thread, the files are written here.
            self.0.running.store(false, Ordering::Release);
            self.0.write_waiting();
        }
    }

    /// Writes `file` at `path` now, after a write under way. A file of the
    /// same path that is still waiting is dropped, since `file` is newer.
    pub(super) fn write_now(&self, path: &Path, file: &HistoryFile) -> std::io::Result<()> {
        let _writing = self.0.writing.lock().expect("history writer");
        self.0
            .waiting
            .lock()
            .expect("history writer")
            .retain(|(at, _)| at != path);
        file.write(path)
    }

    /// Whether a file is waiting or being written.
    pub(super) fn busy(&self) -> bool {
        self.0.running.load(Ordering::Acquire)
            || !self.0.waiting.lock().expect("history writer").is_empty()
    }
}

impl WriterShared {
    fn run(&self) {
        loop {
            self.write_waiting();
            self.running.store(false, Ordering::Release);
            // A file that came after the list was found empty, but before
            // `running` was cleared, found the thread running: it is
            // written now.
            let more = !self.waiting.lock().expect("history writer").is_empty();
            if !more || self.running.swap(true, Ordering::AcqRel) {
                return;
            }
        }
    }

    /// Writes the files waiting, oldest first. A file that could not be
    /// written is tried again with the next edit's.
    fn write_waiting(&self) {
        loop {
            let _writing = self.writing.lock().expect("history writer");
            let next = {
                let mut waiting = self.waiting.lock().expect("history writer");
                (!waiting.is_empty()).then(|| waiting.remove(0))
            };
            let Some((path, file)) = next else {
                return;
            };
            let _ = file.write(&path);
        }
    }
}

/// A document's text as this build reads it and writes it again, or the
/// text as it is when it is not a document.
fn as_read(text: &str) -> String {
    Document::from_json(text).map_or_else(|_| text.to_string(), |document| document.to_json())
}

impl Studio {
    /// The file the open picture's history is kept in, beside its
    /// document.
    pub(super) fn history_path(&self) -> Option<std::path::PathBuf> {
        self.document_path().map(history_file)
    }

    /// Takes in the history kept beside the picture just opened, so Undo
    /// and the History panel go back through the edits of earlier
    /// sessions. Called once the document is as it opened.
    pub(super) fn restore_history(&mut self) {
        let Some(path) = self.history_path() else {
            return;
        };
        if let Ok(file) = std::fs::read(&path) {
            self.history.restore_file(&file);
        }
        // The file holds what was just read.
        self.history_kept = self.history.changes();
    }

    /// Writes the history beside the document when it has changed, a
    /// moment after the last edit, so a slider's drag is written once. The
    /// history writer's thread writes it.
    pub(super) fn keep_history(&mut self) {
        if self
            .history
            .changed_at
            .is_some_and(|last| last.elapsed() < Duration::from_secs(1))
        {
            return;
        }
        if let Some((path, file)) = self.history_to_keep() {
            self.history_writer.write_later(path, file);
        }
    }

    /// Writes the history beside the document now, when it has changed:
    /// as Studio quits, however soon after the last edit, and before a
    /// workspace export reads the picture's files.
    pub(super) fn keep_history_now(&mut self) {
        if let Some((path, file)) = self.history_to_keep() {
            let _ = self.history_writer.write_now(&path, &file);
        }
    }

    /// The history file to write, and where, when the history changed
    /// since it was last written.
    fn history_to_keep(&mut self) -> Option<(PathBuf, HistoryFile)> {
        // The edit under way is part of what is kept.
        self.note_edit();
        if self.history.changes() == self.history_kept {
            return None;
        }
        let path = self.history_path()?;
        // A file that could not be written is tried again after the next
        // edit, not four times a second.
        self.history_kept = self.history.changes();
        Some((path, self.history.kept()))
    }

    /// Whether the document as it is now, as an edit to undo or redo has
    /// it, or as a snapshot holds it, contains `text`, such as a kept
    /// file's SHA-256. An edit not recorded yet is recorded first.
    pub(super) fn history_mentions(&mut self, text: &str) -> bool {
        self.note_edit();
        self.history.mentions(text) || self.snapshots.mentions(text)
    }

    /// How many edits Undo and Redo have to act on, and how many times
    /// the edits changed.
    pub(super) fn history_counts(&self) -> (usize, usize, u64) {
        (
            self.history.undo.len(),
            self.history.redo.len(),
            self.history.changes(),
        )
    }

    /// Whether Redo, or else Undo, has an edit to act on.
    pub(super) fn history_can(&self, redo: bool) -> bool {
        if redo {
            self.history.can_redo()
        } else {
            self.history.can_undo()
        }
    }

    /// Marks the next change to the document as part of the continuing
    /// edit `key`, such as the drag of one slider, so the changes of that
    /// edit are undone at once.
    pub(super) fn edit_continues(&mut self, key: impl std::hash::Hash) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        self.history.continues(std::hash::Hasher::finish(&hasher));
    }

    /// Makes a change to the document that Studio makes itself, such as
    /// taking in the inputs a store brought, which Undo does not take back.
    /// Edits a person made before it are recorded first.
    pub(super) fn studio_change(&mut self, change: impl FnOnce(&mut Self)) {
        self.note_edit();
        change(self);
        self.history.absorb(self.document.to_json());
    }

    /// Records the document in the history after an edit, as made by
    /// whoever is editing now.
    pub(super) fn note_edit(&mut self) {
        let now = self.document.to_json();
        let by = self.editing;
        self.history.note(now, Instant::now(), by, |before, after| {
            match (Document::from_json(before), Document::from_json(after)) {
                (Ok(before), Ok(after)) => crate::studio_model::describe_edit(&before, &after),
                _ => "Changed the document".to_string(),
            }
        });
    }

    /// Goes to the document after the edit at `position` in the History
    /// panel, 0 being the document as opened: undoing back to it, or
    /// redoing up to it. The edits after it stay to be redone.
    pub(super) fn go_to_history(&mut self, position: usize) {
        self.note_edit();
        let mut text = None;
        while self.history.undo.len() > position {
            text = self.history.undo().map(str::to_string);
        }
        while self.history.undo.len() < position {
            let Some(next) = self.history.redo().map(str::to_string) else {
                break;
            };
            text = Some(next);
        }
        if let Some(text) = text {
            self.restore(&text);
        }
    }

    /// Puts the document back as it was before the last edit.
    pub(super) fn undo(&mut self) {
        self.note_edit();
        let Some(text) = self.history.undo().map(str::to_string) else {
            return;
        };
        self.restore(&text);
    }

    /// Makes the last edit undone again.
    pub(super) fn redo(&mut self) {
        self.note_edit();
        let Some(text) = self.history.redo().map(str::to_string) else {
            return;
        };
        self.restore(&text);
    }

    /// Makes the document what `text` holds, as going back to a snapshot
    /// does once the history is the snapshot's.
    pub(super) fn restore_document(&mut self, text: &str) {
        self.restore(text);
    }

    fn restore(&mut self, text: &str) {
        if let Ok(document) = Document::from_json(text) {
            self.document = document;
            // An edit from an older build is in that build's form. The
            // document is in this build's, which is no edit of its own.
            self.history.absorb(self.document.to_json());
            self.keep_selection();
            self.refresh_canvas();
        }
    }

    /// Selects what is left of the selected row when the document no longer
    /// has it: its input or layer, else the combined picture.
    pub(super) fn keep_selection(&mut self) {
        let has_step = |document: &Document, step: uuid::Uuid| document.step(step).is_some();
        let has_layer = |document: &Document, layer: uuid::Uuid| {
            document.layers().iter().any(|other| other.id == layer)
        };
        let channels = self.document.channels();
        let kept = match &self.selected {
            Row::Input(channel)
            | Row::InputStack(channel)
            | Row::InputGroup { first: channel, .. } => {
                channels.contains(channel).then(|| self.selected.clone())
            }
            Row::InputStep { channel, step } => {
                if has_step(&self.document, *step) {
                    Some(self.selected.clone())
                } else {
                    channels
                        .contains(channel)
                        .then(|| Row::Input(channel.clone()))
                }
            }
            Row::Layer(layer) => has_layer(&self.document, *layer).then(|| self.selected.clone()),
            Row::LayerStep { layer, step } => {
                if self.document.layer_of_step(*step) == Some(*layer) {
                    Some(self.selected.clone())
                } else {
                    has_layer(&self.document, *layer).then_some(Row::Layer(*layer))
                }
            }
            Row::Mask(mask) => self.document.mask(*mask).map(|_| self.selected.clone()),
            // A layer whose mask is gone, with the layer still there, is
            // selected in its mask's place.
            Row::LayerMask(layer) => {
                if crate::studio_model::LayerMask::of(&self.document, *layer).is_some() {
                    Some(self.selected.clone())
                } else {
                    has_layer(&self.document, *layer).then_some(Row::Layer(*layer))
                }
            }
            Row::Final => Some(self.selected.clone()),
            // The layers combined have no row.
            Row::Combined => None,
        };
        self.selected = kept.unwrap_or(Row::Final);
    }
}

/// The file a document's history is kept in: beside the document, named
/// after it.
pub(super) fn history_file(document: &std::path::Path) -> std::path::PathBuf {
    document.with_extension("history.gz")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_writer_leaves_the_newest_history_in_the_file() {
        let folder =
            std::env::temp_dir().join(format!("psf-studio-history-writer-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("picture.history.gz");
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        let writer = HistoryWriter::default();
        for (at, text) in ["b", "c", "d"].into_iter().enumerate() {
            history.note_plain(text.to_string(), start + MERGE * (at as u32 + 1));
            writer.write_later(path.clone(), history.kept());
        }
        history.note_plain("e".to_string(), start + MERGE * 5);
        // Written now, after any file under way, and not overwritten by a
        // file that was waiting.
        writer.write_now(&path, &history.kept()).unwrap();
        let wait = Instant::now();
        while writer.busy() && wait.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!writer.busy());
        let mut read = History::default();
        read.reset("e".to_string());
        assert!(read.restore_file(&std::fs::read(&path).unwrap()));
        assert_eq!(read.undo.len(), 4);
        assert!(!folder.join("picture.history.gz.saving").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn edits_undo_and_redo_in_turn_and_a_drag_is_one_edit() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        assert!(!history.can_undo());
        assert!(!history.note_plain("a".to_string(), start));
        history.continues(1);
        assert!(history.note_plain("b".to_string(), start));
        // A drag: changes of one slider in quick succession join the first.
        for (at, text) in [(100, "c"), (200, "d"), (300, "e")] {
            history.continues(1);
            assert!(history.note_plain(text.to_string(), start + Duration::from_millis(at)));
        }
        // A later change is an edit of its own.
        assert!(history.note_plain("f".to_string(), start + Duration::from_secs(2)));
        assert_eq!(history.undo(), Some("e"));
        assert_eq!(history.undo(), Some("a"));
        assert_eq!(history.undo(), None);
        assert_eq!(history.redo(), Some("e"));
        // An edit after an undo drops what could be redone.
        assert!(history.note_plain("g".to_string(), start + Duration::from_secs(5)));
        assert!(!history.can_redo());
        assert_eq!(history.undo(), Some("e"));
        assert!(history.can_redo());
    }

    /// A step's measured settings join the edit that added it, so one
    /// Undo goes back to before it, unless another edit came between.
    #[test]
    fn studio_finishes_its_own_last_edit() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        assert!(history.note_plain("b".to_string(), start));
        let changes = history.changes();
        assert!(history.amend("c".to_string(), changes));
        assert_eq!(history.words().0.len(), 1);
        assert_eq!(history.undo(), Some("a"));
        assert_eq!(history.redo(), Some("c"));
        let changes = history.changes();
        assert!(history.note_plain("d".to_string(), start + Duration::from_secs(1)));
        assert!(!history.amend("e".to_string(), changes));
        assert_eq!(history.undo(), Some("c"));
    }

    #[test]
    fn only_changes_of_one_continuing_edit_join() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut history = History::default();
        history.reset("a".to_string());
        // Requests from the control socket, a few milliseconds apart, are
        // an edit each.
        for (millis, text) in [(0, "b"), (5, "c"), (10, "d")] {
            assert!(history.note_plain(text.to_string(), at(millis)));
        }
        assert_eq!(history.words().0.len(), 3);
        // A slider's drag joins itself, but not the request before it, nor
        // another slider moved straight after it.
        history.continues(7);
        history.note_plain("e".to_string(), at(20));
        history.continues(7);
        history.note_plain("f".to_string(), at(40));
        history.continues(8);
        history.note_plain("g".to_string(), at(60));
        // A click straight after a drag is an edit of its own.
        history.note_plain("h".to_string(), at(80));
        assert_eq!(history.words().0.len(), 6);
        assert_eq!(history.undo(), Some("g"));
        assert_eq!(history.undo(), Some("f"));
        assert_eq!(history.undo(), Some("d"));
        // A mark for a change that changed nothing is not kept for the
        // change after it.
        history.continues(9);
        assert!(!history.note_plain("d".to_string(), at(100)));
        history.continues(9);
        history.note_plain("x".to_string(), at(110));
        history.note_plain("y".to_string(), at(120));
        assert_eq!(history.undo(), Some("x"));
    }

    #[test]
    fn a_change_studio_makes_is_not_an_edit_to_undo() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("opened".to_string());
        history.absorb("opened with its stars".to_string());
        assert!(!history.can_undo());
        history.note_plain("edited".to_string(), start);
        assert_eq!(history.undo(), Some("opened with its stars"));
        assert!(!history.can_undo());
    }

    #[test]
    fn a_change_studio_makes_is_kept_in_the_history_file() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        history.note_plain("b".to_string(), start);
        history.undo();
        let kept = history.changes();
        // Studio's own change that changes nothing leaves the file as it is.
        history.absorb("a".to_string());
        assert_eq!(history.changes(), kept);
        // One that changes the document has the file written again, so the
        // next session opens with the document the file leads to and keeps
        // Redo.
        history.absorb("a, with a new file".to_string());
        assert!(history.changes() > kept);
        let mut opened = History::default();
        opened.reset("a, with a new file".to_string());
        assert!(opened.restore_file(&history.to_file()));
        assert_eq!(opened.words(), (vec![], vec!["to b"]));
    }

    #[test]
    fn the_history_tells_which_content_undo_and_redo_can_bring_back() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("layer shows aaa".to_string());
        history.note_plain("layer shows aaa, dimmed".to_string(), start);
        // The followed file was saved again: Studio's change, not an edit.
        history.absorb("layer shows bbb, dimmed".to_string());
        assert!(history.mentions("bbb"));
        // Undo goes back to a document that shows the content before.
        assert!(history.mentions("aaa"));
        assert_eq!(history.undo(), Some("layer shows aaa"));
        // The edit undone is kept for Redo, with the content it showed.
        assert!(history.mentions("bbb"));
        history.note_plain("no layer".to_string(), start + MERGE * 4);
        assert!(history.mentions("aaa"));
        assert!(!history.mentions("bbb"));
    }

    #[test]
    fn the_history_keeps_its_depth() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("0".to_string());
        for edit in 1..=(DEPTH + 10) {
            history.note_plain(edit.to_string(), start + Duration::from_secs(edit as u64));
        }
        let mut undone = 0;
        while history.undo().is_some() {
            undone += 1;
        }
        assert_eq!(undone, DEPTH);
    }

    #[test]
    fn the_panel_lists_edits_done_then_undone() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        for (at, text) in [(0, "b"), (2, "c"), (4, "d")] {
            history.note_plain(text.to_string(), start + Duration::from_secs(at));
        }
        assert_eq!(history.words(), (vec!["to b", "to c", "to d"], vec![]));
        history.undo();
        history.undo();
        // Undone edits come after, in the order Redo makes them again.
        assert_eq!(history.words(), (vec!["to b"], vec!["to c", "to d"]));
        history.redo();
        assert_eq!(history.words(), (vec!["to b", "to c"], vec!["to d"]));
    }

    #[test]
    fn the_history_is_kept_in_a_file_and_read_back() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        for (at, text) in ["b", "c", "d"].into_iter().enumerate() {
            history.note_plain(text.to_string(), start + MERGE * (at as u32 + 1) * 2);
        }
        history.undo();
        let file = history.to_file();

        // Opened again with the document as the history left it: Undo and
        // Redo go on from there.
        let mut opened = History::default();
        opened.reset("c".to_string());
        assert!(opened.restore_file(&file));
        assert_eq!(opened.words(), (vec!["to b", "to c"], vec!["to d"]));
        assert_eq!(opened.undo(), Some("b"));
        assert_eq!(opened.redo(), Some("c"));
        assert_eq!(opened.redo(), Some("d"));

        // The document changed where no history was kept: the document
        // the history led to is one more edit to undo, and nothing is
        // left to redo.
        let mut elsewhere = History::default();
        elsewhere.reset("z".to_string());
        assert!(elsewhere.restore_file(&file));
        assert_eq!(
            elsewhere.words(),
            (vec!["to b", "to c", CHANGED_ELSEWHERE], vec![])
        );
        assert_eq!(elsewhere.undo(), Some("c"));
        assert_eq!(elsewhere.undo(), Some("b"));

        // A file that is not a history leaves the history as it is.
        let mut kept = History::default();
        kept.reset("a".to_string());
        assert!(!kept.restore_file(b"not a history"));
        assert!(!kept.can_undo());
        assert_eq!(
            history_file(std::path::Path::new("/pictures/m27.json")),
            std::path::Path::new("/pictures/m27.history.gz")
        );
    }

    /// A picture an older build saved, in its form, opens in this build's:
    /// its history is of the same document, and Undo goes through it.
    #[test]
    fn an_older_build_s_history_is_of_the_document_it_kept() {
        use psf_studio_core::color::StackColorRole::{Blue, Green, Red};
        let start = Instant::now();
        let mut picture =
            psf_studio_core::prepare::new_document("M 42", &[Red, Green, Blue]).unwrap();
        let mut older = |name: &str| {
            picture.name = name.to_string();
            let mut text: serde_json::Value = serde_json::from_str(&picture.to_json()).unwrap();
            text["version"] = 1.into();
            text.to_string()
        };
        let texts = ["a", "b", "c"].map(&mut older);
        let mut history = History::default();
        history.reset(texts[0].clone());
        for (at, text) in texts[1..].iter().enumerate() {
            history.note(
                text.clone(),
                start + MERGE * (at as u32 + 1) * 2,
                Maker::Person,
                |_, _| "Renamed".to_string(),
            );
        }
        history.undo();
        let mut opened = History::default();
        opened.reset(as_read(&texts[1]));
        assert!(opened.restore_file(&history.to_file()));
        assert_eq!(opened.words(), (vec!["Renamed"], vec!["Renamed"]));
        // As `Studio::restore` does: the older text becomes the document,
        // which is no edit, so Undo has gone back and Redo is left.
        let text = opened.undo().unwrap().to_string();
        assert_eq!(text, texts[0]);
        opened.absorb(as_read(&text));
        assert!(!opened.note_plain(as_read(&text), start + MERGE * 9));
        assert_eq!(opened.words(), (vec![], vec!["Renamed", "Renamed"]));
    }

    #[test]
    fn the_history_counts_its_changes() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        assert_eq!(history.changes(), 0);
        history.note_plain("a".to_string(), start);
        assert_eq!(history.changes(), 0);
        history.note_plain("b".to_string(), start);
        history.undo();
        history.redo();
        assert_eq!(history.changes(), 3);
        // A long history is cut to its depth when it is read back.
        for at in 0..DEPTH + 20 {
            history.note_plain(format!("{at}"), start + MERGE * (at as u32 + 2) * 2);
        }
        let mut opened = History::default();
        opened.reset(history.current.clone());
        assert!(opened.restore_file(&history.to_file()));
        assert_eq!(opened.words().0.len(), DEPTH);
    }
    /// Who made each edit is kept in the history's file and through Undo
    /// and Redo. A file from before edits recorded it reads as a
    /// person's edits.
    #[test]
    fn who_made_an_edit_is_kept_in_the_file_and_through_undo() {
        let start = Instant::now();
        let mut history = History::default();
        history.reset("a".to_string());
        history.note_plain("b".to_string(), start);
        history.note("c".to_string(), start, Maker::Mcp, |_, _| {
            "set c".to_string()
        });
        assert_eq!(
            history.rows().0,
            [("to b", Maker::Person), ("set c", Maker::Mcp)]
        );
        assert_eq!(history.last_done(), Some("set c"));
        history.undo();
        assert_eq!(history.last_undone(), Some("set c"));
        assert_eq!(history.rows().1, [("set c", Maker::Mcp)]);

        let mut read = History::default();
        read.reset("b".to_string());
        assert!(read.restore_file(&history.to_file()));
        assert_eq!(read.rows(), history.rows());

        // A person's edit is written as it was before, with no `by`.
        let kept = serde_json::to_string(&KeptEdit {
            text: "a".to_string(),
            words: "to b".to_string(),
            by: Maker::Person,
        })
        .unwrap();
        assert_eq!(kept, r#"{"text":"a","words":"to b"}"#);
        let old: KeptEdit = serde_json::from_str(&kept).unwrap();
        assert_eq!(old.by, Maker::Person);
    }
}
