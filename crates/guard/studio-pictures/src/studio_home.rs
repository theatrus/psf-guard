//! The folder that holds one database's PSF Studio files, and moving those
//! files when a person chooses another folder.
//!
//! A database's Studio files are in `studio-documents/<database id>/` beside
//! the database registry unless Settings chose a folder for them
//! (`studio_dir` on the registry entry). See `crate::studio_documents` for
//! what the folder holds.
//!
//! A move carries only the store's own files: each picture's folder, which
//! has the picture's document id as its name, and the files in `files/`
//! that have a SHA-256 as their name. A folder a person chose may hold
//! other files and folders. A move does not count, copy or remove them.
//!
//! A move copies each of the store's files to the new folder while the old
//! folder stays whole and in use. Only when every file is copied does the
//! caller switch the database to the new folder, and only then are the old
//! copies removed. A journal beside the registry lists each file the move wrote,
//! so a move that stops part way can be finished, or undone without
//! touching a file that was in the new folder before the move began:
//!
//! ```text
//! studio-documents/<database id>.move.jsonl
//!     {"from": "...", "to": "...", "started_at": 1700000000}
//!     {"copied": "files/<sha256>"}
//!     {"copied": "<document id>/record.json"}
//! ```
//!
//! A file already in the new folder is never overwritten. One with the same
//! contents is taken as copied; one that differs is a conflict, which the
//! preview lists and which keeps the move from starting.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::studio_documents::{
    is_unfinished_save, is_unfinished_upload, valid_id, valid_sha256, FILES_FOLDER,
};
use psf_stacking::ids::DatabaseId;

/// The folder beside the registry that holds each database's default
/// Studio folder.
pub const DEFAULT_FOLDER_NAME: &str = "studio-documents";

/// The most conflicting files a preview lists by path.
const LISTED_CONFLICTS: usize = 20;

fn check_database_id(database: &DatabaseId) -> Result<()> {
    let id = database.as_str();
    if id.is_empty()
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        bail!("{database:?} is not a database id");
    }
    Ok(())
}

fn registry_folder(registry_path: &Path) -> Result<&Path> {
    registry_path
        .parent()
        .ok_or_else(|| anyhow!("the database registry has no folder"))
}

/// Where a database's Studio files are kept when no folder was chosen.
pub fn default_folder(registry_path: &Path, database: &DatabaseId) -> Result<PathBuf> {
    check_database_id(database)?;
    Ok(registry_folder(registry_path)?
        .join(DEFAULT_FOLDER_NAME)
        .join(database))
}

/// The folder in use: the chosen one, or the default.
pub fn folder_in_use(
    registry_path: &Path,
    database: &DatabaseId,
    chosen: Option<&Path>,
) -> Result<PathBuf> {
    match chosen {
        Some(folder) => Ok(folder.to_path_buf()),
        None => default_folder(registry_path, database),
    }
}

/// Where the journal of a database's move is kept.
pub fn journal_path(registry_path: &Path, database: &DatabaseId) -> Result<PathBuf> {
    check_database_id(database)?;
    Ok(registry_folder(registry_path)?
        .join(DEFAULT_FOLDER_NAME)
        .join(format!("{database}.move.jsonl")))
}

/// Checks that `folder` can hold Studio files: an absolute path the server
/// can create and write to. The error shows the folder and the reason.
pub fn check_folder(folder: &Path) -> Result<()> {
    let refuse = |why: String| {
        anyhow!(
            "The folder {} cannot hold PSF Studio files: {why}",
            folder.display()
        )
    };
    if folder.is_relative() {
        return Err(refuse("it is not an absolute path".to_string()));
    }
    if folder.is_file() {
        return Err(refuse("it is a file, not a folder".to_string()));
    }
    std::fs::create_dir_all(folder)
        .map_err(|error| refuse(format!("the server cannot create it ({error})")))?;
    let probe = folder.join(format!(".psf-guard-write-test-{}", std::process::id()));
    std::fs::write(&probe, b"")
        .map_err(|error| refuse(format!("the server cannot write to it ({error})")))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// The same check for a preview, which must change nothing: a folder the
/// check had to create is removed again.
pub fn could_use_folder(folder: &Path) -> Result<()> {
    let mut missing = Vec::new();
    let mut probe = folder;
    while !probe.exists() {
        missing.push(probe.to_path_buf());
        match probe.parent() {
            Some(parent) => probe = parent,
            None => break,
        }
    }
    let checked = check_folder(folder);
    // Deepest first. Each is removed only while it is empty.
    for created in &missing {
        let _ = std::fs::remove_dir(created);
    }
    checked
}

/// Whether a file name is one the store or a move writes while a save, an
/// upload or a copy is under way. Such a file is never moved.
fn is_temporary(name: &str) -> bool {
    name.starts_with('.')
}

/// The folders directly below `root` that are the store's: each picture's
/// folder, which has the picture's document id as its name, and `files`.
/// Returns each folder's name and path, sorted. A folder that does not
/// exist holds nothing.
///
/// A move reads, copies and removes only what is in these folders. A
/// Studio folder a person chose may hold other files and folders, and a
/// move leaves every one of them as it is.
fn store_folders(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("listing {}", root.display())),
    };
    let mut folders = Vec::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("listing {}", root.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name != FILES_FOLDER && !valid_id(&name) {
            continue;
        }
        // A link is not followed: the store writes none.
        let metadata = std::fs::symlink_metadata(entry.path())
            .with_context(|| format!("reading {}", entry.path().display()))?;
        if metadata.is_dir() {
            folders.push((name, entry.path()));
        }
    }
    folders.sort();
    Ok(folders)
}

/// Every file below `root` that a move carries, as paths relative to it
/// with `/` between parts, and each file's size: the files in each
/// picture's folder, and the files in `files` that have a SHA-256 as their
/// name. Sorted, so two walks of the same folder agree. A folder that does
/// not exist holds nothing.
fn walk(root: &Path) -> Result<Vec<(String, u64)>> {
    fn visit(folder: &Path, prefix: &str, found: &mut Vec<(String, u64)>) -> Result<()> {
        let entries = match std::fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => {
                return Err(error).with_context(|| format!("listing {}", folder.display()))
            }
        };
        for entry in entries {
            let entry = entry.with_context(|| format!("listing {}", folder.display()))?;
            let name = entry.file_name().to_string_lossy().to_string();
            if is_temporary(&name) {
                continue;
            }
            // A link is not followed: the store writes none.
            let metadata = std::fs::symlink_metadata(entry.path())
                .with_context(|| format!("reading {}", entry.path().display()))?;
            let relative = format!("{prefix}/{name}");
            if metadata.is_dir() {
                // `files` has no folders of the store's below it.
                if prefix != FILES_FOLDER {
                    visit(&entry.path(), &relative, found)?;
                }
            } else if metadata.is_file() && (prefix != FILES_FOLDER || valid_sha256(&name)) {
                found.push((relative, metadata.len()));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    for (name, folder) in store_folders(root)? {
        visit(&folder, &name, &mut found)?;
    }
    found.sort();
    Ok(found)
}

fn joined(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(root.to_path_buf(), |path, part| path.join(part))
}

fn in_files_folder(relative: &str) -> bool {
    relative
        .strip_prefix(FILES_FOLDER)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Whether `relative` is a picture's record: `<document id>/record.json`.
fn is_record(relative: &str) -> bool {
    relative
        .split_once('/')
        .is_some_and(|(folder, file)| valid_id(folder) && file == "record.json")
}

/// Whether the file at `target` holds what the file at `source` holds. A
/// file under `files/` is stored by the hash of its contents, so the same
/// name and size is the same file; any other file is compared byte by byte.
fn same_contents(source: &Path, target: &Path, relative: &str, size: u64) -> Result<bool> {
    let Ok(metadata) = std::fs::metadata(target) else {
        return Ok(false);
    };
    if !metadata.is_file() || metadata.len() != size {
        return Ok(false);
    }
    if in_files_folder(relative) {
        return Ok(true);
    }
    let read =
        |path: &Path| std::fs::read(path).with_context(|| format!("reading {}", path.display()));
    Ok(read(source)? == read(target)?)
}

/// What a move would do, before anything is done.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioMovePreviewCounts")]
pub struct MovePreview {
    pub from: String,
    pub to: String,
    /// The pictures in the folder in use.
    pub pictures: usize,
    /// The files the move would copy, and their size.
    pub files: usize,
    pub bytes: u64,
    /// Files the new folder already holds with the same contents, which
    /// the move leaves as they are.
    pub already_there: usize,
    /// Files the new folder holds with other contents. The move never
    /// overwrites a file, so it does not start while there is one.
    pub conflicts: usize,
    /// The first conflicting files, as paths below the new folder.
    pub conflicting_files: Vec<String>,
    /// The space free where the new folder is, when the server can read it.
    pub free_bytes: Option<u64>,
}

/// The move of a database's Studio files that is under way or stopped.
#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    path: PathBuf,
    pub from: PathBuf,
    pub to: PathBuf,
    pub started_at: i64,
    /// The files the move wrote to the new folder, as relative paths.
    copied: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum JournalLine {
    Start {
        from: PathBuf,
        to: PathBuf,
        started_at: i64,
    },
    Copied {
        copied: String,
    },
}

impl Journal {
    /// The journal at `path`, when a move was begun and not finished or
    /// undone. A last line cut short by a stop is left out.
    pub fn load(path: &Path) -> Result<Option<Self>> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        let mut lines = text.lines();
        let Some(Ok(JournalLine::Start {
            from,
            to,
            started_at,
        })) = lines.next().map(serde_json::from_str)
        else {
            bail!(
                "{} does not start as the journal of a folder move",
                path.display()
            );
        };
        let copied = lines
            .filter_map(|line| match serde_json::from_str(line) {
                Ok(JournalLine::Copied { copied }) => Some(copied),
                _ => None,
            })
            .collect();
        Ok(Some(Self {
            path: path.to_path_buf(),
            from,
            to,
            started_at,
            copied,
        }))
    }

    /// Begins the journal of a move. Fails when one is already there.
    pub fn begin(path: &Path, from: &Path, to: &Path, now: i64) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("creating {}", folder.display()))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("creating {}", path.display()))?;
        let start = JournalLine::Start {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            started_at: now,
        };
        writeln!(file, "{}", serde_json::to_string(&start)?)?;
        file.sync_all()?;
        Ok(Self {
            path: path.to_path_buf(),
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            started_at: now,
            copied: BTreeSet::new(),
        })
    }

    /// Records that the move is about to write `relative` in the new
    /// folder. Written before the file, so every file the move wrote is
    /// listed even when it stops between the two.
    fn record(&mut self, relative: &str) -> Result<()> {
        if self.copied.contains(relative) {
            return Ok(());
        }
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&self.path)
            .with_context(|| format!("writing {}", self.path.display()))?;
        let line = JournalLine::Copied {
            copied: relative.to_string(),
        };
        writeln!(file, "{}", serde_json::to_string(&line)?)?;
        file.sync_all()?;
        self.copied.insert(relative.to_string());
        Ok(())
    }

    /// Whether the journal is still on disk: `false` once its move was
    /// finished or undone.
    pub fn is_open(&self) -> bool {
        self.path.is_file()
    }

    /// How many files the move wrote to the new folder so far.
    pub fn copied_files(&self) -> usize {
        self.copied.len()
    }

    /// Removes the journal once its move is finished or undone.
    pub fn finish(self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).with_context(|| format!("removing {}", self.path.display())),
        }
    }
}

/// What moving the files from `from` to `to` would do. `journal` is the
/// stopped move to the same folder, when there is one: the files it wrote
/// are the move's own and are not conflicts.
pub fn preview(from: &Path, to: &Path, journal: Option<&Journal>) -> Result<MovePreview> {
    let mut preview = MovePreview {
        from: from.display().to_string(),
        to: to.display().to_string(),
        pictures: 0,
        files: 0,
        bytes: 0,
        already_there: 0,
        conflicts: 0,
        conflicting_files: Vec::new(),
        free_bytes: psf_stacking::hosted::free_bytes(to),
    };
    for (relative, size) in walk(from)? {
        if is_record(&relative) {
            preview.pictures += 1;
        }
        let target = joined(to, &relative);
        if same_contents(&joined(from, &relative), &target, &relative, size)? {
            preview.already_there += 1;
        } else if target.exists()
            && !journal.is_some_and(|journal| journal.copied.contains(&relative))
        {
            preview.conflicts += 1;
            if preview.conflicting_files.len() < LISTED_CONFLICTS {
                preview.conflicting_files.push(relative);
            }
        } else {
            preview.files += 1;
            preview.bytes += size;
        }
    }
    Ok(preview)
}

/// How far a copy has got.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CopyProgress {
    pub done_files: usize,
    pub total_files: usize,
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// How a copy ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Copied {
    /// Every file is in the new folder.
    Everything,
    /// Stop was asked for. The old folder is whole; the journal lists what
    /// was copied.
    Stopped,
}

fn temporary_sibling(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_string());
    target.with_file_name(format!(".{name}.moving"))
}

/// Copies one file into place through a temporary sibling.
fn copy_file(source: &Path, target: &Path) -> Result<()> {
    let folder = target
        .parent()
        .ok_or_else(|| anyhow!("{} has no folder", target.display()))?;
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let temporary = temporary_sibling(target);
    let copy = || -> Result<()> {
        std::fs::copy(source, &temporary)
            .with_context(|| format!("copying {} to {}", source.display(), folder.display()))?;
        // Windows flushes a file only through a handle opened for writing.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&temporary)?
            .sync_all()?;
        std::fs::rename(&temporary, target).with_context(|| format!("writing {}", target.display()))
    };
    copy().inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

/// Copies every file of the journal's old folder to its new one, asking
/// `stop` before each file and telling `progress` after each. The old
/// folder is only read.
///
/// A file the new folder already holds with the same contents is left. A
/// file there with other contents that this move did not write is an
/// error: nothing is overwritten. A file an earlier part of this move wrote
/// is written again when the old folder's file has changed since, and
/// removed when the old folder no longer has it.
pub fn copy(
    journal: &mut Journal,
    stop: &dyn Fn() -> bool,
    progress: &mut dyn FnMut(CopyProgress),
) -> Result<Copied> {
    let (from, to) = (journal.from.clone(), journal.to.clone());
    let files = walk(&from)?;
    let wanted: BTreeSet<&str> = files
        .iter()
        .map(|(relative, _)| relative.as_str())
        .collect();
    for stale in journal
        .copied
        .iter()
        .filter(|relative| !wanted.contains(relative.as_str()))
    {
        let _ = std::fs::remove_file(joined(&to, stale));
    }
    let mut state = CopyProgress {
        total_files: files.len(),
        total_bytes: files.iter().map(|(_, size)| size).sum(),
        ..CopyProgress::default()
    };
    progress(state);
    for (relative, size) in &files {
        if stop() {
            return Ok(Copied::Stopped);
        }
        let (source, target) = (joined(&from, relative), joined(&to, relative));
        if !same_contents(&source, &target, relative, *size)? {
            if target.exists() && !journal.copied.contains(relative) {
                bail!(
                    "{} is already there with other contents, and is not overwritten",
                    target.display()
                );
            }
            journal.record(relative)?;
            copy_file(&source, &target)?;
        }
        state.done_files += 1;
        state.done_bytes += size;
        progress(state);
    }
    Ok(Copied::Everything)
}

/// Removes one of the store's folders when the store left nothing in it.
/// A picture's folder goes with the empty folders below it. `files` has no
/// folders of the store's below it, so a folder found there is left.
fn remove_empty_store_folder(name: &str, folder: &Path) {
    if name == FILES_FOLDER {
        let _ = std::fs::remove_dir(folder);
    } else {
        remove_empty_tree(folder);
    }
}

/// Removes `folder` when it holds no file, with the folders below it.
fn remove_empty_tree(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if std::fs::symlink_metadata(entry.path()).is_ok_and(|metadata| metadata.is_dir()) {
            remove_empty_tree(&entry.path());
        }
    }
    let _ = std::fs::remove_dir(folder);
}

/// Removes the files a store leaves behind when a save or an upload stops:
/// they belong to no picture. Only the store's folders are searched, and
/// only for the names the store gives such a file.
fn remove_unfinished_writes(root: &Path) {
    fn unfinished_saves(folder: &Path) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if metadata.is_dir() {
                unfinished_saves(&entry.path());
            } else if is_unfinished_save(&entry.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    for (name, folder) in store_folders(root).unwrap_or_default() {
        if name != FILES_FOLDER {
            unfinished_saves(&folder);
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if is_unfinished_upload(&entry.file_name().to_string_lossy())
                && std::fs::symlink_metadata(entry.path()).is_ok_and(|metadata| metadata.is_file())
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// After the database was switched to the new folder: removes from the old
/// folder each of the store's files that the new folder holds with the same
/// contents, then the store's folders left empty, then the old folder
/// itself when nothing is left in it. A file or a folder in the old folder
/// that is not the store's is not removed, and keeps the old folder in
/// place. Returns how many of the store's files stayed in the old folder
/// because the new folder does not hold them.
pub fn remove_moved(journal: &Journal) -> Result<usize> {
    let mut left = 0;
    for (relative, size) in walk(&journal.from)? {
        let source = joined(&journal.from, &relative);
        if same_contents(&source, &joined(&journal.to, &relative), &relative, size)? {
            std::fs::remove_file(&source)
                .with_context(|| format!("removing {}", source.display()))?;
        } else {
            left += 1;
        }
    }
    if left == 0 {
        remove_unfinished_writes(&journal.from);
    }
    for (name, folder) in store_folders(&journal.from)? {
        remove_empty_store_folder(&name, &folder);
    }
    // Fails, as it should, while anything is left in the folder.
    let _ = std::fs::remove_dir(&journal.from);
    Ok(left)
}

/// Undoes a move that stopped before the database was switched: removes
/// from the new folder the files the move wrote, and each of the store's
/// folders the move wrote in that this leaves empty. A file that was in the
/// new folder before the move is not in the journal and stays, as does
/// every folder the move wrote no file in. Returns how many files it
/// removed.
pub fn undo(journal: &Journal) -> Result<usize> {
    let mut removed = 0;
    let mut written_in = BTreeSet::new();
    for relative in &journal.copied {
        let target = joined(&journal.to, relative);
        let _ = std::fs::remove_file(temporary_sibling(&target));
        match std::fs::remove_file(&target) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("removing {}", target.display()))
            }
        }
        if let Some((folder, _)) = relative.split_once('/') {
            written_in.insert(folder);
        }
    }
    for folder in written_in {
        if folder == FILES_FOLDER || valid_id(folder) {
            remove_empty_store_folder(folder, &journal.to.join(folder));
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, bytes: &[u8]) {
        let path = joined(root, relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    const DOCUMENT: &str = "0b0e4f0a-6f7e-4a52-9a53-1f6f0c1d2e3f";
    // Three files stored by content, by the names the store gives them.
    const AAAA: &str = "files/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const BBBB: &str = "files/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const CCCC: &str = "files/cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    /// An upload that never finished, by the name the store gives it.
    const INCOMING: &str = ".incoming-0123456789abcdef0123456789abcdef";

    /// A home with one picture of two revisions, and three files.
    fn home(folder: &Path) -> PathBuf {
        let root = folder.join("old");
        write(&root, &format!("{DOCUMENT}/record.json"), b"{\"record\":1}");
        write(&root, &format!("{DOCUMENT}/revisions/1.json"), b"{\"r\":1}");
        write(&root, &format!("{DOCUMENT}/revisions/2.json"), b"{\"r\":2}");
        write(&root, AAAA, b"edited pixels");
        write(&root, BBBB, b"an export");
        write(&root, CCCC, b"layer");
        // An upload that never finished is not a file of any picture.
        write(&root, &format!("files/{INCOMING}"), b"half");
        root
    }

    /// Every file and folder below `root`, the store's or not, as sorted
    /// relative paths. A folder ends in `/`.
    fn everything(root: &Path) -> Vec<String> {
        fn visit(folder: &Path, prefix: &str, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let relative = format!("{prefix}{}", entry.file_name().to_string_lossy());
                if entry.path().is_dir() {
                    found.push(format!("{relative}/"));
                    visit(&entry.path(), &format!("{relative}/"), found);
                } else {
                    found.push(relative);
                }
            }
        }
        let mut found = Vec::new();
        visit(root, "", &mut found);
        found.sort();
        found
    }

    /// Files and folders that are not the store's, as a person might keep
    /// them in a folder they chose: frames, notes, and files whose names
    /// only resemble the store's.
    fn write_foreign(root: &Path) {
        write(root, "M31/light_001.fits", b"a frame");
        write(root, "M31/night 2/light_002.fits", b"another frame");
        write(root, "notes.txt", b"mine");
        write(root, ".hidden", b"mine too");
        // In `files`, but not under a SHA-256.
        write(root, "files/readme.txt", b"not stored by content");
        write(root, "files/darks/master.xisf", b"a master");
        // A record, but not in a folder with a document id as its name.
        write(root, "not-a-document/record.json", b"{}");
        // The store's temporary names, outside the store's folders.
        write(root, &format!("M31/{INCOMING}"), b"not an upload");
        write(
            root,
            "M31/.light.0123456789abcdef0123456789abcdef.saving",
            b"not a save",
        );
        std::fs::create_dir_all(root.join("empty").join("inner")).unwrap();
    }

    fn journal(folder: &Path, from: &Path, to: &Path) -> Journal {
        Journal::begin(&folder.join("main.move.jsonl"), from, to, 100).unwrap()
    }

    #[test]
    fn the_default_folder_is_beside_the_registry_and_a_chosen_one_wins() {
        let registry = Path::new("/srv/psf-guard/config.json");
        assert_eq!(
            default_folder(registry, &DatabaseId::from("main")).unwrap(),
            Path::new("/srv/psf-guard/studio-documents/main")
        );
        assert_eq!(
            folder_in_use(registry, &DatabaseId::from("main"), None).unwrap(),
            Path::new("/srv/psf-guard/studio-documents/main")
        );
        assert_eq!(
            folder_in_use(
                registry,
                &DatabaseId::from("main"),
                Some(Path::new("/tank/studio"))
            )
            .unwrap(),
            Path::new("/tank/studio")
        );
        assert!(default_folder(registry, &DatabaseId::from("../x")).is_err());
        assert!(journal_path(registry, &DatabaseId::from("")).is_err());
        assert_eq!(
            journal_path(registry, &DatabaseId::from("main")).unwrap(),
            Path::new("/srv/psf-guard/studio-documents/main.move.jsonl")
        );
    }

    #[test]
    fn a_folder_that_cannot_be_used_is_refused_with_the_folder_and_the_reason() {
        let folder = tempfile::tempdir().unwrap();
        let relative = check_folder(Path::new("studio")).unwrap_err().to_string();
        assert!(relative.contains("studio") && relative.contains("not an absolute path"));
        let file = folder.path().join("a-file");
        std::fs::write(&file, b"x").unwrap();
        let error = check_folder(&file).unwrap_err().to_string();
        assert!(error.contains(&file.display().to_string()), "{error}");
        assert!(error.contains("a file, not a folder"), "{error}");
        // A folder below a file cannot be created.
        let below = file.join("studio");
        let error = check_folder(&below).unwrap_err().to_string();
        assert!(error.contains(&below.display().to_string()), "{error}");
        assert!(error.contains("cannot create it"), "{error}");
        let fine = folder.path().join("new").join("studio");
        check_folder(&fine).unwrap();
        assert!(fine.is_dir());
        assert_eq!(std::fs::read_dir(&fine).unwrap().count(), 0);
        // A preview's check leaves no folder behind, and refuses the same.
        let previewed = folder.path().join("later").join("studio");
        could_use_folder(&previewed).unwrap();
        assert!(!folder.path().join("later").exists());
        assert!(could_use_folder(&below).is_err());
        could_use_folder(&fine).unwrap();
        assert!(fine.is_dir(), "a folder that was there stays");
    }

    #[test]
    fn a_preview_counts_what_would_move_and_changes_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        let preview = preview(&from, &to, None).unwrap();
        assert_eq!(preview.pictures, 1);
        assert_eq!(preview.files, 6);
        assert_eq!(
            preview.bytes,
            (12 + 7 + 7 + 13 + 9 + 5) as u64,
            "the unfinished upload is not counted"
        );
        assert_eq!((preview.already_there, preview.conflicts), (0, 0));
        assert!(!to.exists(), "a preview writes nothing");
    }

    #[test]
    fn a_move_copies_everything_then_removes_the_old_copies() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        let mut journal = journal(folder.path(), &from, &to);
        let mut last = CopyProgress::default();
        let copied = copy(&mut journal, &|| false, &mut |progress| last = progress).unwrap();
        assert_eq!(copied, Copied::Everything);
        assert_eq!((last.done_files, last.total_files), (6, 6));
        assert_eq!(last.done_bytes, last.total_bytes);
        // Until the old copies are removed, both folders are whole.
        assert_eq!(walk(&from).unwrap(), walk(&to).unwrap());
        assert!(!to.join("files").join(INCOMING).exists());
        assert_eq!(remove_moved(&journal).unwrap(), 0);
        assert!(!from.exists(), "the old folder is removed once it is empty");
        assert_eq!(walk(&to).unwrap().len(), 6);
        assert_eq!(std::fs::read(joined(&to, AAAA)).unwrap(), b"edited pixels");
        let path = journal.path.clone();
        assert!(journal.is_open());
        let finished = journal.clone();
        journal.finish().unwrap();
        assert!(!finished.is_open());
        assert!(Journal::load(&path).unwrap().is_none());
    }

    #[test]
    fn a_file_already_there_is_never_overwritten() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        // The same file is taken as copied; another file of that name is a
        // conflict.
        write(&to, AAAA, b"edited pixels");
        write(&to, &format!("{DOCUMENT}/record.json"), b"{\"other\":1}");
        let before = preview(&from, &to, None).unwrap();
        assert_eq!(before.already_there, 1);
        assert_eq!(before.conflicts, 1);
        assert_eq!(
            before.conflicting_files,
            vec![format!("{DOCUMENT}/record.json")]
        );
        assert_eq!(before.files, 4);
        let mut journal = journal(folder.path(), &from, &to);
        let error = copy(&mut journal, &|| false, &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("not overwritten"), "{error}");
        assert_eq!(
            std::fs::read(joined(&to, &format!("{DOCUMENT}/record.json"))).unwrap(),
            b"{\"other\":1}"
        );
        // Undoing removes what the move wrote and leaves both files that
        // were there before it.
        undo(&journal).unwrap();
        assert_eq!(
            walk(&to).unwrap(),
            vec![
                (format!("{DOCUMENT}/record.json"), 11),
                (AAAA.to_string(), 13)
            ]
        );
        assert_eq!(walk(&from).unwrap().len(), 6, "the old folder is whole");
    }

    #[test]
    fn a_move_that_stops_part_way_is_finished_from_its_journal() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        let mut first = journal(folder.path(), &from, &to);
        let asked = std::cell::Cell::new(0);
        let stop_after_three = || {
            asked.set(asked.get() + 1);
            asked.get() > 3
        };
        assert_eq!(
            copy(&mut first, &stop_after_three, &mut |_| {}).unwrap(),
            Copied::Stopped
        );
        assert_eq!(first.copied_files(), 3);
        assert_eq!(walk(&to).unwrap().len(), 3);
        assert_eq!(walk(&from).unwrap().len(), 6, "the old folder is whole");

        // The old folder is still in use: a save changes the record and
        // adds a revision, and another picture is deleted meanwhile.
        write(&from, &format!("{DOCUMENT}/record.json"), b"{\"record\":2}");
        write(&from, &format!("{DOCUMENT}/revisions/3.json"), b"{\"r\":3}");
        std::fs::remove_file(joined(&from, &format!("{DOCUMENT}/revisions/1.json"))).unwrap();

        // After a restart the journal is read from disk.
        let path = first.path.clone();
        let mut resumed = Journal::load(&path).unwrap().unwrap();
        assert_eq!(resumed, first);
        assert_eq!(
            (resumed.from.as_path(), resumed.to.as_path()),
            (from.as_path(), to.as_path())
        );
        let again = preview(&from, &to, Some(&resumed)).unwrap();
        assert_eq!(again.conflicts, 0, "the move's own files are not conflicts");
        assert_eq!(
            copy(&mut resumed, &|| false, &mut |_| {}).unwrap(),
            Copied::Everything
        );
        assert_eq!(walk(&from).unwrap(), walk(&to).unwrap());
        assert_eq!(
            std::fs::read(joined(&to, &format!("{DOCUMENT}/record.json"))).unwrap(),
            b"{\"record\":2}"
        );
        assert!(!joined(&to, &format!("{DOCUMENT}/revisions/1.json")).exists());
        assert_eq!(remove_moved(&resumed).unwrap(), 0);
        assert!(!from.exists());
    }

    #[test]
    fn a_move_that_stops_part_way_is_undone_and_the_old_folder_is_whole() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        write(&to, "notes.txt", b"mine");
        let mut journal = journal(folder.path(), &from, &to);
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 4
        };
        assert_eq!(
            copy(&mut journal, &stop, &mut |_| {}).unwrap(),
            Copied::Stopped
        );
        assert_eq!(undo(&journal).unwrap(), 4);
        assert_eq!(everything(&to), vec!["notes.txt"]);
        assert_eq!(walk(&from).unwrap().len(), 6);
        journal.finish().unwrap();
    }

    #[test]
    fn a_move_leaves_files_that_are_not_the_stores_through_undo_and_finish() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        write_foreign(&from);
        write_foreign(&to);
        let foreign = everything(&to);
        let old_folder = everything(&from);

        // The preview counts the store's six files and no other.
        let before = preview(&from, &to, None).unwrap();
        assert_eq!((before.pictures, before.files), (1, 6));
        assert_eq!(before.bytes, (12 + 7 + 7 + 13 + 9 + 5) as u64);
        assert_eq!((before.already_there, before.conflicts), (0, 0));

        // A move that stops part way, then is undone, changes neither
        // folder.
        let mut stopped = journal(folder.path(), &from, &to);
        let asked = std::cell::Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() > 4
        };
        assert_eq!(
            copy(&mut stopped, &stop, &mut |_| {}).unwrap(),
            Copied::Stopped
        );
        assert_eq!(everything(&from), old_folder, "a copy only reads");
        assert_eq!(undo(&stopped).unwrap(), 4);
        assert_eq!(everything(&to), foreign);
        assert_eq!(everything(&from), old_folder);
        stopped.finish().unwrap();

        // A finished move carries the store's files and nothing else.
        let mut journal = journal(folder.path(), &from, &to);
        let mut last = CopyProgress::default();
        assert_eq!(
            copy(&mut journal, &|| false, &mut |progress| last = progress).unwrap(),
            Copied::Everything
        );
        assert_eq!((last.done_files, last.total_files), (6, 6));
        assert_eq!(journal.copied_files(), 6);
        assert_eq!(remove_moved(&journal).unwrap(), 0);
        // The old folder keeps every file and folder that is not the
        // store's, with its contents, and loses only the store's.
        assert_eq!(everything(&from), foreign);
        assert_eq!(
            std::fs::read(joined(&from, "M31/light_001.fits")).unwrap(),
            b"a frame"
        );
        assert_eq!(
            std::fs::read(joined(&from, &format!("M31/{INCOMING}"))).unwrap(),
            b"not an upload"
        );
        assert_eq!(
            std::fs::read(joined(&from, "files/readme.txt")).unwrap(),
            b"not stored by content"
        );
        // The new folder holds what it held, and the store's files.
        let mut expected = foreign.clone();
        expected.extend(walk(&to).unwrap().into_iter().map(|(file, _)| file));
        expected.push(format!("{DOCUMENT}/"));
        expected.push(format!("{DOCUMENT}/revisions/"));
        expected.sort();
        assert_eq!(everything(&to), expected);
        assert_eq!(walk(&to).unwrap().len(), 6);
    }

    #[test]
    fn removing_the_old_copies_keeps_a_file_the_new_folder_lacks() {
        let folder = tempfile::tempdir().unwrap();
        let from = home(folder.path());
        let to = folder.path().join("new");
        let mut journal = journal(folder.path(), &from, &to);
        copy(&mut journal, &|| false, &mut |_| {}).unwrap();
        std::fs::remove_file(joined(&to, CCCC)).unwrap();
        assert_eq!(remove_moved(&journal).unwrap(), 1);
        assert_eq!(walk(&from).unwrap(), vec![(CCCC.to_string(), 5)]);
    }

    #[test]
    fn a_second_journal_for_a_database_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let (from, to) = (folder.path().join("a"), folder.path().join("b"));
        let _first = journal(folder.path(), &from, &to);
        assert!(Journal::begin(&folder.path().join("main.move.jsonl"), &from, &to, 1).is_err());
    }
}
