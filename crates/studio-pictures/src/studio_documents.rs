//! PSF Studio documents saved to a database: each document's revisions, the
//! files they use, and the exports saved from them.
//!
//! The store keeps what a person made and Studio cannot make again: the
//! document, the file an external editor saved, exports and a preview. It
//! keeps none of what Studio computes from the document, such as tile
//! stores, stacks or tool results.
//!
//! A database's documents sit in its Studio folder, which is
//! `studio-documents/<database id>/` beside the database registry unless
//! Settings chose another (see `crate::studio_home`). It is not a cache
//! directory, so cache cleanup never removes them:
//!
//! ```text
//! <Studio folder>/
//!     <document id>/record.json        the record and its revision list
//!     <document id>/revisions/<n>.json each revision's document
//!     files/<sha256>                   files, stored once by content
//! ```
//!
//! Every write goes to a temporary file that is renamed into place.
//!
//! A revision lists the files it uses by role, content hash and name. The
//! store keeps no list of roles: PSF Studio chooses them (`edited` for the
//! file an external editor saved, others for the files a picture's layers
//! show), and a file is kept for as long as a kept revision or an export
//! uses it.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The revisions a document keeps, besides those an export refers to.
pub const KEPT_REVISIONS: usize = 50;
/// The largest document a revision may hold.
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
/// The largest file: an export of a large mosaic at 32 bits.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// How long a file no revision uses yet is kept: the time between
/// uploading a file and saving the revision that uses it.
pub const UNUSED_FILE_SECONDS: i64 = 60 * 60;
const MAX_NAME_CHARS: usize = 120;
/// The most characters of a file's role, and of its name.
const MAX_ROLE_CHARS: usize = 64;
const MAX_FILE_NAME_CHARS: usize = 255;

/// A channel stack a document was made from, as the color stack list
/// identifies it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioStackFingerprint")]
pub struct StackFingerprint {
    pub filter_name: String,
    /// Whether the stack was made on a comet. The server lists such a
    /// stack apart from the target's other stacks of its filter.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub comet: bool,
    pub job_id: String,
    pub group_index: usize,
    pub artifact_revision: String,
    /// The frame the stack was registered to. Masks, heals and the crop
    /// are in its pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reference_image_id: Option<psf_stacking::ids::ImageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub width: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub height: Option<usize>,
}

/// A file a revision uses, by what it is for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioFileUse")]
pub struct FileUse {
    /// What the file is for, as PSF Studio words it: `edited` for the file
    /// an external editor saved at the Finish junction, and a role of
    /// Studio's choosing for a file a layer shows. Any role is kept.
    pub role: String,
    pub sha256: String,
    /// The file's name, for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
}

/// The role of a picture's history file: the steps a person can undo.
pub const HISTORY_ROLE: &str = "history";

/// What a revision saved from PSF Guard's web page records as the computer
/// it was saved from. PSF Studio reads it to say a picture was changed in
/// PSF Guard.
pub const SAVED_FROM_WEB: &str = "PSF Guard web";

impl FileUse {
    /// Whether the file is part of the picture's project data, which a
    /// backup holds, and not one of its image files, which a backup leaves
    /// out as it leaves out FITS and XISF frames.
    ///
    /// The history file is project data. Every other file a revision uses
    /// is taken as an image file: the file an editor saved, a file a layer
    /// shows, and any role added later. A new kind of project data is named
    /// here and nowhere else.
    pub fn is_project_data(&self) -> bool {
        self.role == HISTORY_ROLE
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioRevisionEntry")]
pub struct RevisionEntry {
    pub revision: u32,
    pub saved_at: i64,
    pub saved_by: String,
    /// The computer the revision was saved from, as PSF Studio gives its
    /// name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub saved_from: Option<String>,
    #[serde(default)]
    pub files: Vec<FileUse>,
    /// A small image of the picture, when one was saved with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview: Option<String>,
    /// The SHA-256 of the revision's document text, as the store wrote it.
    /// A save or create sent again after its reply was lost is recognized
    /// by it. Revisions saved before this was kept have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text_sha256: Option<String>,
}

/// An export saved to the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioDocumentExport")]
pub struct ExportEntry {
    pub sha256: String,
    /// The revision the export was made from.
    pub revision: u32,
    pub name: String,
    pub format: String,
    pub size: u64,
    pub saved_at: i64,
    pub saved_by: String,
}

/// A document's record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "StudioDocumentRecord")]
pub struct DocumentRecord {
    pub id: String,
    pub name: String,
    pub project_id: psf_stacking::ids::ProjectId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    /// The channel stacks the document was made from.
    #[serde(default)]
    pub stacks: Vec<StackFingerprint>,
    /// The color card the document started from, as PSF Guard records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(type = "unknown")]
    pub card: Option<Value>,
    pub created_at: i64,
    pub created_by: String,
    /// Oldest first. Never empty.
    pub revisions: Vec<RevisionEntry>,
    #[serde(default)]
    pub exports: Vec<ExportEntry>,
}

impl DocumentRecord {
    pub fn current(&self) -> &RevisionEntry {
        self.revisions.last().expect("a document has a revision")
    }

    /// Why a save that started from an older revision was refused.
    pub fn saved_since_message(&self) -> String {
        format!(
            "Revision {} was saved after the one this save started from",
            self.current().revision
        )
    }

    /// Every file the record uses.
    fn files(&self) -> impl Iterator<Item = &str> {
        self.revisions
            .iter()
            .flat_map(|revision| {
                revision
                    .files
                    .iter()
                    .map(|file| file.sha256.as_str())
                    .chain(revision.preview.as_deref())
            })
            .chain(self.exports.iter().map(|export| export.sha256.as_str()))
    }
}

/// A document as a list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioDocumentSummary")]
pub struct DocumentSummary {
    pub id: String,
    pub name: String,
    pub project_id: psf_stacking::ids::ProjectId,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    pub revision: u32,
    pub saved_at: i64,
    pub saved_by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub saved_from: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview: Option<String>,
    /// Exports saved to the project, newest first.
    pub exports: Vec<ExportEntry>,
}

impl From<&DocumentRecord> for DocumentSummary {
    fn from(record: &DocumentRecord) -> Self {
        let current = record.current();
        Self {
            id: record.id.clone(),
            name: record.name.clone(),
            project_id: record.project_id,
            target_id: record.target_id,
            revision: current.revision,
            saved_at: current.saved_at,
            saved_by: current.saved_by.clone(),
            saved_from: current.saved_from.clone(),
            preview: record
                .revisions
                .iter()
                .rev()
                .find_map(|revision| revision.preview.clone()),
            exports: record.exports.iter().rev().cloned().collect(),
        }
    }
}

/// A new document and its first revision.
#[derive(Clone, Debug, Deserialize)]
pub struct NewDocument {
    /// The id PSF Studio chose for the document. When a document with this
    /// id is already saved, the create was sent again after its reply was
    /// lost, and the store answers that document instead of making a
    /// second one. The store chooses an id when none is given.
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    pub project_id: psf_stacking::ids::ProjectId,
    #[serde(default)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    #[serde(default)]
    pub stacks: Vec<StackFingerprint>,
    #[serde(default)]
    pub card: Option<Value>,
    pub document: Value,
    #[serde(default)]
    pub files: Vec<FileUse>,
    #[serde(default)]
    pub preview: Option<String>,
    /// The computer the document is saved from.
    #[serde(default)]
    pub saved_from: Option<String>,
}

/// A save of an existing document.
#[derive(Clone, Debug, Deserialize)]
pub struct Save {
    /// The revision the save started from. A save that started from an
    /// older revision than the current one is a conflict.
    pub base_revision: u32,
    pub document: Value,
    #[serde(default)]
    pub files: Vec<FileUse>,
    #[serde(default)]
    pub preview: Option<String>,
    /// A new name, when the document was renamed.
    #[serde(default)]
    pub name: Option<String>,
    /// The stacks, when the document was opened with newer ones.
    #[serde(default)]
    pub stacks: Option<Vec<StackFingerprint>>,
    /// The computer the document is saved from.
    #[serde(default)]
    pub saved_from: Option<String>,
}

#[derive(Debug, PartialEq)]
pub enum Saved {
    Saved(DocumentRecord),
    /// Another save arrived first: the record as it is.
    Conflict(DocumentRecord),
}

/// The SHA-256 of a document's text, in lowercase hex.
fn text_sha256(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An export recorded against a revision. The file is uploaded first.
#[derive(Clone, Debug, Deserialize)]
pub struct NewExport {
    pub sha256: String,
    pub revision: u32,
    pub name: String,
    pub format: String,
    /// A small image of the export, uploaded first, which becomes the
    /// preview of the revision it came from.
    #[serde(default)]
    pub preview: Option<String>,
}

/// How much a database's Studio folder holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "StudioHomeUsage")]
pub struct Usage {
    pub pictures: usize,
    /// The revisions kept, over every picture.
    pub revisions: usize,
    pub exports: usize,
    /// The files stored by content: editor files, layer files, exports
    /// and previews.
    pub files: usize,
    /// Every file the store keeps in the folder, documents and revisions
    /// included. Other files a person keeps in the folder are not counted.
    pub bytes: u64,
}

/// One database's Studio documents.
pub struct StudioDocuments {
    root: PathBuf,
}

/// The folder in a Studio folder that holds the files stored by content.
pub const FILES_FOLDER: &str = "files";

/// Whether `sha` is the name of a file stored by content: a SHA-256 in
/// lowercase hex.
pub fn valid_sha256(sha: &str) -> bool {
    sha.len() == 64 && lowercase_hex(sha)
}

/// Whether `id` is a document id, which is also the name of the document's
/// folder in a Studio folder.
pub fn valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id)
}

fn lowercase_hex(text: &str) -> bool {
    text.bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The start of an upload's temporary file name; see `incoming_file`.
const INCOMING_PREFIX: &str = ".incoming-";
/// The end of a save's temporary file name; see `write_atomically`.
const SAVING_SUFFIX: &str = ".saving";

/// Whether `name` is a random part the store adds to a temporary file's
/// name: a UUID as 32 hex characters.
fn random_part(name: &str) -> bool {
    name.len() == 32 && lowercase_hex(name)
}

/// Whether `name` is the temporary file of an upload to `files/`.
pub fn is_unfinished_upload(name: &str) -> bool {
    name.strip_prefix(INCOMING_PREFIX).is_some_and(random_part)
}

/// Whether `name` is the temporary file of a save in a document's folder.
pub fn is_unfinished_save(name: &str) -> bool {
    name.starts_with('.')
        && name
            .strip_suffix(SAVING_SUFFIX)
            .and_then(|rest| rest.rsplit_once('.'))
            .is_some_and(|(_, random)| random_part(random))
}

/// The most characters kept of a computer's name.
const MAX_COMPUTER_CHARS: usize = 64;

/// A computer's name as a revision keeps it: without control characters,
/// trimmed, and cut to `MAX_COMPUTER_CHARS`. `None` when nothing is left.
fn clean_computer(name: Option<&str>) -> Option<String> {
    let name: String = name?
        .chars()
        .filter(|letter| !letter.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_COMPUTER_CHARS)
        .collect();
    (!name.is_empty()).then_some(name)
}

fn clean_name(name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .filter(|letter| !letter.is_control())
        .collect::<String>()
        .trim()
        .to_string();
    if name.is_empty() {
        bail!("a document needs a name");
    }
    if name.chars().count() > MAX_NAME_CHARS {
        bail!("a document's name is at most {MAX_NAME_CHARS} characters");
    }
    Ok(name)
}

/// The document as text, once it reads as a Studio document.
fn document_text(document: &Value) -> Result<String> {
    let text = serde_json::to_string(document)?;
    if text.len() > MAX_DOCUMENT_BYTES {
        bail!(
            "the document is larger than {} MB",
            MAX_DOCUMENT_BYTES / 1024 / 1024
        );
    }
    psf_studio_core::studio::Document::from_json(&text)
        .map_err(|error| anyhow!("this is not a PSF Studio document: {error}"))?;
    Ok(text)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| anyhow!("{} has no folder", path.display()))?;
    std::fs::create_dir_all(folder).with_context(|| format!("creating {}", folder.display()))?;
    let temporary = folder.join(format!(
        ".{}.{}{SAVING_SUFFIX}",
        path.file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().to_string()),
        uuid::Uuid::new_v4().simple()
    ));
    let mut file = std::fs::File::create(&temporary)
        .with_context(|| format!("creating {}", temporary.display()))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, path).with_context(|| format!("writing {}", path.display()))
}

/// Copies `source` to `path` through a temporary file beside `path`, so a
/// copy that stops part way leaves no file under the final name.
fn copy_into_place(source: &Path, path: &Path) -> Result<()> {
    let temporary = path.with_file_name(format!(
        "{INCOMING_PREFIX}{}",
        uuid::Uuid::new_v4().simple()
    ));
    let copy = || -> Result<()> {
        std::fs::copy(source, &temporary)
            .with_context(|| format!("copying {} to {}", source.display(), path.display()))?;
        // Windows flushes a file only through a handle opened for writing.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&temporary)?
            .sync_all()?;
        std::fs::rename(&temporary, path).with_context(|| format!("keeping {}", path.display()))
    };
    copy().inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

impl StudioDocuments {
    /// The documents of `database`, beside the database registry at
    /// `registry_path`.
    pub fn for_database(registry_path: &Path, database: &str) -> Result<Self> {
        Ok(Self {
            root: crate::studio_home::default_folder(registry_path, database)?,
        })
    }

    /// The documents in `folder`, a database's Studio folder.
    pub fn at(folder: PathBuf) -> Self {
        Self { root: folder }
    }

    /// The folder the documents are in.
    pub fn folder(&self) -> &Path {
        &self.root
    }

    /// How much the folder holds.
    pub fn usage(&self) -> Result<Usage> {
        let records = self.records()?;
        let mut usage = Usage {
            pictures: records.len(),
            revisions: records.iter().map(|record| record.revisions.len()).sum(),
            exports: records.iter().map(|record| record.exports.len()).sum(),
            files: 0,
            bytes: 0,
        };
        let files_folder = self.files_folder();
        // Only the store's own folders are measured. A folder a person
        // chose may hold other files, which are not Studio's.
        let mut folders: Vec<PathBuf> = std::fs::read_dir(&self.root)
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| {
                        let name = entry.file_name().to_string_lossy().to_string();
                        name == FILES_FOLDER || valid_id(&name)
                    })
                    .map(|entry| entry.path())
                    .filter(|path| {
                        std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
                    })
                    .collect()
            })
            .unwrap_or_default();
        while let Some(folder) = folders.pop() {
            let Ok(entries) = std::fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
                    continue;
                };
                if metadata.is_dir() {
                    folders.push(entry.path());
                } else if metadata.is_file() {
                    usage.bytes += metadata.len();
                    if folder == files_folder && valid_sha256(&entry.file_name().to_string_lossy())
                    {
                        usage.files += 1;
                    }
                }
            }
        }
        Ok(usage)
    }

    fn document_folder(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            bail!("{id:?} is not a document id");
        }
        Ok(self.root.join(id))
    }

    fn files_folder(&self) -> PathBuf {
        self.root.join(FILES_FOLDER)
    }

    /// Where a file is kept, whether or not it is there.
    pub fn file_path(&self, sha256: &str) -> Result<PathBuf> {
        if !valid_sha256(sha256) {
            bail!("{sha256:?} is not a SHA-256 in lowercase hex");
        }
        Ok(self.files_folder().join(sha256))
    }

    pub fn has_file(&self, sha256: &str) -> Result<bool> {
        Ok(self.file_path(sha256)?.is_file())
    }

    /// A new temporary file in the files folder, for an upload.
    pub fn incoming_file(&self) -> Result<PathBuf> {
        let folder = self.files_folder();
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("creating {}", folder.display()))?;
        Ok(folder.join(format!(
            "{INCOMING_PREFIX}{}",
            uuid::Uuid::new_v4().simple()
        )))
    }

    /// Keeps an uploaded file under its hash, which the caller computed
    /// while it was written.
    ///
    /// The upload may be in another folder than this store's: a folder move
    /// can finish while the file arrives, and the new folder may be on
    /// another drive. A rename cannot cross drives, so the file is then
    /// copied to this store and removed from where it was uploaded.
    pub fn keep_file(&self, incoming: &Path, sha256: &str) -> Result<()> {
        let path = self.file_path(sha256)?;
        let folder = self.files_folder();
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("creating {}", folder.display()))?;
        match std::fs::rename(incoming, &path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::CrossesDevices => {
                copy_into_place(incoming, &path)?;
                let _ = std::fs::remove_file(incoming);
                Ok(())
            }
            Err(error) => Err(error).with_context(|| format!("keeping {}", path.display())),
        }
    }

    pub fn record(&self, id: &str) -> Result<Option<DocumentRecord>> {
        let path = self.document_folder(id)?.join("record.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(
                serde_json::from_str(&text)
                    .with_context(|| format!("reading {}", path.display()))?,
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Every document's record, in no order.
    pub fn all_records(&self) -> Result<Vec<DocumentRecord>> {
        self.records()
    }

    fn records(&self) -> Result<Vec<DocumentRecord>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).context("listing Studio documents"),
        };
        let mut records = Vec::new();
        for entry in entries {
            let name = entry?.file_name().to_string_lossy().to_string();
            if valid_id(&name)
                && let Some(record) = self.record(&name)?
            {
                records.push(record);
            }
        }
        Ok(records)
    }

    /// The documents of a project, or of one target, most recently saved
    /// first.
    pub fn list(
        &self,
        project: Option<psf_stacking::ids::ProjectId>,
        target: Option<psf_stacking::ids::TargetId>,
    ) -> Result<Vec<DocumentSummary>> {
        let mut summaries: Vec<DocumentSummary> = self
            .records()?
            .iter()
            .filter(|record| project.is_none_or(|project| record.project_id == project))
            .filter(|record| target.is_none_or(|target| record.target_id == Some(target)))
            .map(DocumentSummary::from)
            .collect();
        summaries.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then(a.id.cmp(&b.id)));
        Ok(summaries)
    }

    /// A revision's document, as text.
    pub fn revision(&self, id: &str, revision: u32) -> Result<Option<String>> {
        let path = self
            .document_folder(id)?
            .join("revisions")
            .join(format!("{revision}.json"));
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    fn check_files(&self, files: &[FileUse], preview: Option<&str>) -> Result<()> {
        for file in files {
            let role = file.role.trim();
            if role.is_empty()
                || role.chars().count() > MAX_ROLE_CHARS
                || role.chars().any(char::is_control)
            {
                bail!(
                    "a file's role is 1 to {MAX_ROLE_CHARS} characters, not {:?}",
                    file.role
                );
            }
            if file.name.as_ref().is_some_and(|name| {
                name.chars().count() > MAX_FILE_NAME_CHARS || name.chars().any(char::is_control)
            }) {
                bail!("a file's name is at most {MAX_FILE_NAME_CHARS} characters");
            }
        }
        for sha in files.iter().map(|file| file.sha256.as_str()).chain(preview) {
            if !self.has_file(sha)? {
                bail!("the file {sha} is not on the server: upload it first");
            }
        }
        Ok(())
    }

    fn write_record(&self, record: &DocumentRecord) -> Result<()> {
        let path = self.document_folder(&record.id)?.join("record.json");
        write_atomically(&path, serde_json::to_string_pretty(record)?.as_bytes())
    }

    fn write_revision(&self, id: &str, revision: u32, text: &str) -> Result<()> {
        let path = self
            .document_folder(id)?
            .join("revisions")
            .join(format!("{revision}.json"));
        write_atomically(&path, text.as_bytes())
    }

    /// Saves a new document. When `new` gives the id of a document already
    /// saved for the same project and target, the create was sent again:
    /// the document is answered as saved when its current revision holds
    /// the same text, and as a conflict when another save came after it.
    pub fn create(&self, new: NewDocument, by: &str, now: i64) -> Result<Saved> {
        let name = clean_name(&new.name)?;
        let text = document_text(&new.document)?;
        let id = match &new.id {
            Some(id) if !valid_id(id) => bail!("{id:?} is not a document id"),
            Some(id) => id.clone(),
            None => uuid::Uuid::new_v4().hyphenated().to_string(),
        };
        if let Some(record) = self.record(&id)? {
            if record.project_id != new.project_id || record.target_id != new.target_id {
                bail!("the document {id} belongs to another project or target");
            }
            let same = record.current().text_sha256.as_deref() == Some(text_sha256(&text).as_str());
            return Ok(if same {
                Saved::Saved(record)
            } else {
                Saved::Conflict(record)
            });
        }
        self.check_files(&new.files, new.preview.as_deref())?;
        let record = DocumentRecord {
            id,
            name,
            project_id: new.project_id,
            target_id: new.target_id,
            stacks: new.stacks,
            card: new.card,
            created_at: now,
            created_by: by.to_string(),
            revisions: vec![RevisionEntry {
                revision: 1,
                saved_at: now,
                saved_by: by.to_string(),
                saved_from: clean_computer(new.saved_from.as_deref()),
                files: new.files,
                preview: new.preview,
                text_sha256: Some(text_sha256(&text)),
            }],
            exports: Vec::new(),
        };
        self.write_revision(&record.id, 1, &text)?;
        self.write_record(&record)?;
        Ok(Saved::Saved(record))
    }

    /// Renames a document without a new revision. `None` when there is no
    /// such document.
    pub fn rename(&self, id: &str, name: &str) -> Result<Option<DocumentRecord>> {
        let Some(mut record) = self.record(id)? else {
            return Ok(None);
        };
        record.name = clean_name(name)?;
        self.write_record(&record)?;
        Ok(Some(record))
    }

    /// Saves a new revision, unless another save arrived first.
    ///
    /// A save sent again after its reply was lost finds the revision it
    /// made: the one after its base, current, with the same text. It is
    /// answered as saved, not as a conflict.
    pub fn save(&self, id: &str, save: Save, by: &str, now: i64) -> Result<Option<Saved>> {
        let Some(mut record) = self.record(id)? else {
            return Ok(None);
        };
        let text = document_text(&save.document)?;
        if record.current().revision != save.base_revision {
            let current = record.current();
            let repeated = current.revision == save.base_revision + 1
                && current.text_sha256.as_deref() == Some(text_sha256(&text).as_str());
            return Ok(Some(if repeated {
                Saved::Saved(record)
            } else {
                Saved::Conflict(record)
            }));
        }
        self.check_files(&save.files, save.preview.as_deref())?;
        if let Some(name) = &save.name {
            record.name = clean_name(name)?;
        }
        if let Some(stacks) = save.stacks {
            record.stacks = stacks;
        }
        let revision = save.base_revision + 1;
        self.write_revision(id, revision, &text)?;
        record.revisions.push(RevisionEntry {
            revision,
            saved_at: now,
            saved_by: by.to_string(),
            saved_from: clean_computer(save.saved_from.as_deref()),
            files: save.files,
            preview: save.preview,
            text_sha256: Some(text_sha256(&text)),
        });
        let dropped = self.prune(&mut record);
        self.write_record(&record)?;
        for old in dropped {
            let _ = std::fs::remove_file(
                self.document_folder(id)?
                    .join("revisions")
                    .join(format!("{old}.json")),
            );
        }
        self.collect_garbage(now)?;
        Ok(Some(Saved::Saved(record)))
    }

    /// Drops revisions beyond the kept number, except those an export was
    /// made from. Returns the dropped revision numbers.
    fn prune(&self, record: &mut DocumentRecord) -> Vec<u32> {
        let exported: HashSet<u32> = record
            .exports
            .iter()
            .map(|export| export.revision)
            .collect();
        let newest_kept = record.revisions.len().saturating_sub(KEPT_REVISIONS);
        let mut dropped = Vec::new();
        let mut kept = Vec::new();
        for (at, revision) in record.revisions.drain(..).enumerate() {
            if at >= newest_kept || exported.contains(&revision.revision) {
                kept.push(revision);
            } else {
                dropped.push(revision.revision);
            }
        }
        record.revisions = kept;
        dropped
    }

    pub fn add_export(
        &self,
        id: &str,
        export: NewExport,
        by: &str,
        now: i64,
    ) -> Result<Option<DocumentRecord>> {
        let Some(mut record) = self.record(id)? else {
            return Ok(None);
        };
        let Some(at) = record
            .revisions
            .iter()
            .position(|revision| revision.revision == export.revision)
        else {
            bail!("the document has no revision {}", export.revision);
        };
        if let Some(preview) = &export.preview {
            if !self.has_file(preview)? {
                bail!("the file {preview} is not on the server: upload it first");
            }
            record.revisions[at].preview = Some(preview.clone());
        }
        let path = self.file_path(&export.sha256)?;
        let size = std::fs::metadata(&path)
            .map_err(|_| {
                anyhow!(
                    "the file {} is not on the server: upload it first",
                    export.sha256
                )
            })?
            .len();
        let name = clean_name(&export.name)?;
        let format = export.format.trim().to_ascii_lowercase();
        if format.is_empty()
            || format.len() > 8
            || !format.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            bail!("{format:?} is not an export format");
        }
        record.exports.push(ExportEntry {
            sha256: export.sha256,
            revision: export.revision,
            name,
            format,
            size,
            saved_at: now,
            saved_by: by.to_string(),
        });
        self.write_record(&record)?;
        Ok(Some(record))
    }

    /// Deletes a document, its revisions, and the files no other document
    /// uses. Returns whether there was one.
    pub fn delete(&self, id: &str, now: i64) -> Result<bool> {
        let Some(record) = self.record(id)? else {
            return Ok(false);
        };
        std::fs::remove_dir_all(self.document_folder(id)?)
            .with_context(|| format!("deleting the document {id}"))?;
        let used = self.used_files()?;
        for sha in record.files() {
            if !used.contains(sha) {
                let _ = std::fs::remove_file(self.file_path(sha)?);
            }
        }
        self.collect_garbage(now)?;
        Ok(true)
    }

    fn used_files(&self) -> Result<HashSet<String>> {
        Ok(self
            .records()?
            .iter()
            .flat_map(|record| record.files().map(str::to_string).collect::<Vec<_>>())
            .collect())
    }

    /// Removes files no document uses that were uploaded more than an hour
    /// ago, and uploads that never finished.
    pub fn collect_garbage(&self, now: i64) -> Result<()> {
        let entries = match std::fs::read_dir(self.files_folder()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error).context("listing Studio files"),
        };
        let used = self.used_files()?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if used.contains(&name) {
                continue;
            }
            let age = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |since| now - since.as_secs() as i64);
            if age > UNUSED_FILE_SECONDS {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Saved {
        /// The record a save or create that was not a conflict saved.
        fn record(self) -> DocumentRecord {
            match self {
                Saved::Saved(record) => record,
                Saved::Conflict(record) => {
                    panic!("a conflict with revision {}", record.current().revision)
                }
            }
        }
    }

    fn document() -> Value {
        serde_json::from_str(&psf_studio_core::studio::Document::new("Nebula").to_json()).unwrap()
    }

    fn store(folder: &tempfile::TempDir) -> StudioDocuments {
        StudioDocuments::for_database(&folder.path().join("config.json"), "main").unwrap()
    }

    fn put_file(store: &StudioDocuments, bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let sha: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let incoming = store.incoming_file().unwrap();
        std::fs::write(&incoming, bytes).unwrap();
        store.keep_file(&incoming, &sha).unwrap();
        sha
    }

    fn new_document(files: Vec<FileUse>) -> NewDocument {
        NewDocument {
            id: None,
            name: "Nebula".to_string(),
            project_id: psf_stacking::ids::ProjectId(11),
            target_id: Some(psf_stacking::ids::TargetId(17)),
            stacks: Vec::new(),
            card: None,
            document: document(),
            files,
            preview: None,
            saved_from: None,
        }
    }

    #[test]
    fn a_document_is_saved_as_revisions_and_a_stale_save_conflicts() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let created = store
            .create(new_document(Vec::new()), "ana", 100)
            .unwrap()
            .record();
        assert_eq!(created.current().revision, 1);
        let save = |base| Save {
            base_revision: base,
            document: document(),
            files: Vec::new(),
            preview: None,
            name: None,
            stacks: None,
            saved_from: None,
        };
        let Some(Saved::Saved(saved)) = store.save(&created.id, save(1), "ben", 200).unwrap()
        else {
            panic!("saved");
        };
        assert_eq!(saved.current().revision, 2);
        assert_eq!(saved.current().saved_by, "ben");
        // A save of other text from revision 1 arrives after revision 2.
        let other = Save {
            document: serde_json::from_str(
                &psf_studio_core::studio::Document::new("Other").to_json(),
            )
            .unwrap(),
            ..save(1)
        };
        assert!(matches!(
            store.save(&created.id, other, "ana", 300).unwrap(),
            Some(Saved::Conflict(record)) if record.current().revision == 2
        ));
        assert!(store.revision(&created.id, 2).unwrap().is_some());
        assert_eq!(
            store
                .list(Some(psf_stacking::ids::ProjectId(11)), None)
                .unwrap()[0]
                .revision,
            2
        );
        assert!(store
            .list(Some(psf_stacking::ids::ProjectId(12)), None)
            .unwrap()
            .is_empty());
        assert!(
            store
                .list(None, Some(psf_stacking::ids::TargetId(17)))
                .unwrap()
                .len()
                == 1
        );
    }

    #[test]
    fn a_save_or_create_sent_again_after_a_lost_reply_is_saved_once() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let id = uuid::Uuid::new_v4().hyphenated().to_string();
        let new = || NewDocument {
            id: Some(id.clone()),
            ..new_document(Vec::new())
        };
        let created = store.create(new(), "ana", 100).unwrap().record();
        assert_eq!(created.id, id);
        // The same create again finds the document it made.
        let again = store.create(new(), "ana", 101).unwrap().record();
        assert_eq!(again, created);
        assert_eq!(
            store
                .list(Some(psf_stacking::ids::ProjectId(11)), None)
                .unwrap()
                .len(),
            1
        );
        // The same id for another target is refused.
        assert!(store
            .create(
                NewDocument {
                    target_id: Some(psf_stacking::ids::TargetId(18)),
                    ..new()
                },
                "ana",
                102
            )
            .is_err());
        assert!(store
            .create(
                NewDocument {
                    id: Some("../x".to_string()),
                    ..new_document(Vec::new())
                },
                "ana",
                102
            )
            .is_err());

        let text = |name: &str| -> Value {
            serde_json::from_str(&psf_studio_core::studio::Document::new(name).to_json()).unwrap()
        };
        let save = |base, name: &str| Save {
            base_revision: base,
            document: text(name),
            files: Vec::new(),
            preview: None,
            name: None,
            stacks: None,
            saved_from: None,
        };
        let saved = store
            .save(&id, save(1, "Nebula 2"), "ana", 200)
            .unwrap()
            .unwrap()
            .record();
        assert_eq!(saved.current().revision, 2);
        // The same save again is answered as saved, with no third revision.
        let again = store
            .save(&id, save(1, "Nebula 2"), "ana", 201)
            .unwrap()
            .unwrap()
            .record();
        assert_eq!(again.current().revision, 2);
        assert_eq!(again.revisions.len(), 2);
        // Other text from revision 1 is a conflict.
        assert!(matches!(
            store.save(&id, save(1, "Other"), "ben", 202).unwrap(),
            Some(Saved::Conflict(record)) if record.current().revision == 2
        ));
        // A create sent again after another save came is a conflict.
        assert!(matches!(
            store.create(new(), "ana", 203).unwrap(),
            Saved::Conflict(record) if record.current().revision == 2
        ));
        // A save from an older revision with the same text is still a
        // conflict once a later revision is current.
        store.save(&id, save(2, "Nebula 3"), "ben", 300).unwrap();
        assert!(matches!(
            store.save(&id, save(1, "Nebula 2"), "ana", 301).unwrap(),
            Some(Saved::Conflict(record)) if record.current().revision == 3
        ));
    }

    #[test]
    fn a_revision_keeps_the_computer_it_was_saved_from() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let created = store
            .create(
                NewDocument {
                    saved_from: Some("  Studio\u{7}Mac ".to_string()),
                    ..new_document(Vec::new())
                },
                "ana",
                100,
            )
            .unwrap()
            .record();
        assert_eq!(created.current().saved_from.as_deref(), Some("StudioMac"));
        let save = Save {
            base_revision: 1,
            document: document(),
            files: Vec::new(),
            preview: None,
            name: None,
            stacks: None,
            saved_from: Some("x".repeat(100)),
        };
        let Some(Saved::Saved(saved)) = store.save(&created.id, save, "ana", 200).unwrap() else {
            panic!("saved");
        };
        assert_eq!(
            saved.current().saved_from.as_ref().map(String::len),
            Some(64)
        );
        let listed = &store
            .list(Some(psf_stacking::ids::ProjectId(11)), None)
            .unwrap()[0];
        assert_eq!(listed.saved_from, saved.current().saved_from);
        // A save that gives no computer keeps none.
        let blank = Save {
            base_revision: 2,
            document: document(),
            files: Vec::new(),
            preview: None,
            name: None,
            stacks: None,
            saved_from: Some("   ".to_string()),
        };
        let Some(Saved::Saved(saved)) = store.save(&created.id, blank, "ana", 300).unwrap() else {
            panic!("saved");
        };
        assert_eq!(saved.current().saved_from, None);
    }

    #[test]
    fn only_a_studio_document_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let mut new = new_document(Vec::new());
        new.document = serde_json::json!({ "not": "a document" });
        assert!(store.create(new, "ana", 100).is_err());
        let mut new = new_document(Vec::new());
        new.name = "  ".to_string();
        assert!(store.create(new, "ana", 100).is_err());
    }

    #[test]
    fn a_revision_needs_its_files_on_the_server() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let missing = FileUse {
            role: "edited".to_string(),
            sha256: "a".repeat(64),
            name: None,
        };
        assert!(store
            .create(new_document(vec![missing]), "ana", 100)
            .is_err());
        let sha = put_file(&store, b"edited pixels");
        let created = store
            .create(
                new_document(vec![FileUse {
                    role: "edited".to_string(),
                    sha256: sha.clone(),
                    name: Some("Nebula.edit.tif".to_string()),
                }]),
                "ana",
                100,
            )
            .unwrap()
            .record();
        assert!(store.has_file(&sha).unwrap());
        assert!(store.file_path("../etc/passwd").is_err());
        assert!(store.record("../x").is_err());
        assert!(store.record(&created.id).unwrap().is_some());
    }

    #[test]
    fn old_revisions_go_but_an_exported_one_stays() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let created = store
            .create(new_document(Vec::new()), "ana", 100)
            .unwrap()
            .record();
        let export = put_file(&store, b"exported picture");
        store
            .add_export(
                &created.id,
                NewExport {
                    sha256: export.clone(),
                    revision: 1,
                    name: "Nebula.tif".to_string(),
                    format: "TIF".to_string(),
                    preview: Some(export.clone()),
                },
                "ana",
                100,
            )
            .unwrap();
        for base in 1..=(KEPT_REVISIONS as u32 + 5) {
            store
                .save(
                    &created.id,
                    Save {
                        base_revision: base,
                        document: document(),
                        files: Vec::new(),
                        preview: None,
                        name: None,
                        stacks: None,
                        saved_from: None,
                    },
                    "ana",
                    100,
                )
                .unwrap();
        }
        let record = store.record(&created.id).unwrap().unwrap();
        assert_eq!(record.revisions.len(), KEPT_REVISIONS + 1);
        assert_eq!(
            record.revisions[0].revision, 1,
            "the exported revision stays"
        );
        assert!(store.revision(&created.id, 1).unwrap().is_some());
        assert!(store.revision(&created.id, 2).unwrap().is_none());
        assert_eq!(record.exports[0].format, "tif");
        assert_eq!(record.exports[0].size, 16);
        assert_eq!(
            record.revisions[0].preview.as_deref(),
            Some(export.as_str())
        );
        assert_eq!(
            store.list(None, None).unwrap()[0].preview.as_deref(),
            Some(export.as_str()),
            "the newest revision with a preview gives the list's"
        );
    }

    #[test]
    fn deleting_a_document_removes_the_files_only_it_uses() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let shared = put_file(&store, b"shared");
        let own = put_file(&store, b"own");
        let uses = |sha: &str| FileUse {
            role: "edited".to_string(),
            sha256: sha.to_string(),
            name: None,
        };
        let first = store
            .create(new_document(vec![uses(&shared), uses(&own)]), "ana", 100)
            .unwrap()
            .record();
        store
            .create(new_document(vec![uses(&shared)]), "ana", 100)
            .unwrap()
            .record();
        // Uploaded now, used by nothing yet: kept for the save that uses it.
        let pending = put_file(&store, b"pending");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(store.delete(&first.id, now).unwrap());
        assert!(!store.has_file(&own).unwrap());
        assert!(store.has_file(&shared).unwrap());
        assert!(store.has_file(&pending).unwrap());
        assert!(store.record(&first.id).unwrap().is_none());
        // An hour on, an unused file goes.
        store
            .collect_garbage(now + UNUSED_FILE_SECONDS + 1)
            .unwrap();
        assert!(!store.has_file(&pending).unwrap());
        assert!(store.has_file(&shared).unwrap());
        assert!(!store.delete(&first.id, now).unwrap());
    }

    fn save_with(base: u32, files: Vec<FileUse>) -> Save {
        Save {
            base_revision: base,
            document: document(),
            files,
            preview: None,
            name: None,
            stacks: None,
            saved_from: None,
        }
    }

    #[test]
    fn a_file_of_any_role_is_kept_while_a_kept_revision_or_an_export_uses_it() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let layer = put_file(&store, b"a layer's image");
        let later_layer = put_file(&store, b"a later layer's image");
        let exported = put_file(&store, b"an export");
        let uses = |role: &str, sha: &str, name: &str| FileUse {
            role: role.to_string(),
            sha256: sha.to_string(),
            name: Some(name.to_string()),
        };
        // A role the server has never heard of is accepted.
        let created = store
            .create(
                new_document(vec![uses("layer:7f3a/image", &layer, "nebula.tif")]),
                "ana",
                100,
            )
            .unwrap()
            .record();
        let record = store.record(&created.id).unwrap().unwrap();
        let kept = &record.revisions[0].files[0];
        assert_eq!(
            (
                kept.role.as_str(),
                kept.name.as_deref(),
                kept.sha256.as_str()
            ),
            ("layer:7f3a/image", Some("nebula.tif"), layer.as_str()),
            "the record gives the role and the name beside the hash"
        );
        assert_eq!(
            std::fs::read(store.file_path(&layer).unwrap()).unwrap(),
            b"a layer's image"
        );
        // Revision 2 is exported; later revisions use another layer file.
        store
            .save(
                &created.id,
                save_with(1, vec![uses("layer:7f3a/image", &layer, "nebula.tif")]),
                "ana",
                100,
            )
            .unwrap();
        store
            .add_export(
                &created.id,
                NewExport {
                    sha256: exported.clone(),
                    revision: 2,
                    name: "Nebula.tif".to_string(),
                    format: "tif".to_string(),
                    preview: None,
                },
                "ana",
                100,
            )
            .unwrap();
        // Every later save comes long after the uploads.
        let far = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + UNUSED_FILE_SECONDS * 10;
        for base in 2..=(KEPT_REVISIONS as u32 + 4) {
            store
                .save(
                    &created.id,
                    save_with(
                        base,
                        vec![uses("layer:9c1d/image", &later_layer, "stars.tif")],
                    ),
                    "ana",
                    far,
                )
                .unwrap();
        }
        let record = store.record(&created.id).unwrap().unwrap();
        assert!(!record
            .revisions
            .iter()
            .any(|revision| revision.revision == 1));
        assert_eq!(
            record.revisions[0].revision, 2,
            "the exported revision stays"
        );
        // The exported revision still uses the first layer file, so it
        // stays; so do the export and the later layer file.
        store.collect_garbage(far).unwrap();
        assert!(store.has_file(&layer).unwrap());
        assert!(store.has_file(&exported).unwrap());
        assert!(store.has_file(&later_layer).unwrap());
        let usage = store.usage().unwrap();
        assert_eq!((usage.pictures, usage.exports, usage.files), (1, 1, 3));
        assert_eq!(usage.revisions, KEPT_REVISIONS + 1);
        assert!(usage.bytes > 15 + 21 + 9);
    }

    #[test]
    fn a_file_goes_only_after_the_last_revision_that_uses_it_is_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let old = put_file(&store, b"an old layer's image");
        let created = store
            .create(
                new_document(vec![FileUse {
                    role: "layer".to_string(),
                    sha256: old.clone(),
                    name: None,
                }]),
                "ana",
                100,
            )
            .unwrap()
            .record();
        let far = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            + UNUSED_FILE_SECONDS * 10;
        for base in 1..=(KEPT_REVISIONS as u32) {
            store
                .save(&created.id, save_with(base, Vec::new()), "ana", far)
                .unwrap();
            // While revision 1 is kept, so is its file.
            if base < KEPT_REVISIONS as u32 {
                assert!(store.has_file(&old).unwrap(), "after revision {}", base + 1);
            }
        }
        assert!(!store.has_file(&old).unwrap());
    }

    #[test]
    fn a_role_is_a_short_line_of_text() {
        let folder = tempfile::tempdir().unwrap();
        let store = store(&folder);
        let sha = put_file(&store, b"pixels");
        for role in [
            String::new(),
            "  ".to_string(),
            "a\nb".to_string(),
            "r".repeat(65),
        ] {
            let error = store
                .create(
                    new_document(vec![FileUse {
                        role: role.clone(),
                        sha256: sha.clone(),
                        name: None,
                    }]),
                    "ana",
                    100,
                )
                .unwrap_err()
                .to_string();
            assert!(error.contains("role"), "{role:?}: {error}");
        }
    }

    #[test]
    fn an_upload_is_kept_by_a_store_in_another_folder() {
        use sha2::{Digest, Sha256};
        let folder = tempfile::tempdir().unwrap();
        // The upload began in one folder; a folder move finished before it
        // was kept, and the new folder has no `files` folder yet.
        let old = StudioDocuments::at(folder.path().join("old"));
        let new = StudioDocuments::at(folder.path().join("new"));
        let bytes = b"edited pixels";
        let sha: String = Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let incoming = old.incoming_file().unwrap();
        std::fs::write(&incoming, bytes).unwrap();
        new.keep_file(&incoming, &sha).unwrap();
        assert_eq!(std::fs::read(new.file_path(&sha).unwrap()).unwrap(), bytes);
        assert!(!incoming.exists());

        // The copy a rename across drives falls back to leaves the file
        // under its name and no temporary file beside it.
        let source = old.incoming_file().unwrap();
        std::fs::write(&source, b"an export").unwrap();
        let kept = new.files_folder().join("b".repeat(64));
        copy_into_place(&source, &kept).unwrap();
        assert_eq!(std::fs::read(&kept).unwrap(), b"an export");
        let mut names: Vec<String> = std::fs::read_dir(new.files_folder())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec![sha, "b".repeat(64)]);
        // A copy that fails leaves nothing behind.
        let gone = old.files_folder().join("no-such-upload");
        assert!(copy_into_place(&gone, &new.files_folder().join("c".repeat(64))).is_err());
        assert_eq!(std::fs::read_dir(new.files_folder()).unwrap().count(), 2);
    }

    #[test]
    fn the_stores_temporary_names_are_recognized_and_no_other() {
        let folder = tempfile::tempdir().unwrap();
        let store = StudioDocuments::at(folder.path().to_path_buf());
        let incoming = store.incoming_file().unwrap();
        let name = incoming.file_name().unwrap().to_string_lossy().to_string();
        assert!(is_unfinished_upload(&name), "{name}");
        assert!(!is_unfinished_upload(".incoming-1"));
        assert!(!is_unfinished_upload(".incoming-notes.txt"));
        assert!(is_unfinished_save(
            ".record.json.0123456789abcdef0123456789abcdef.saving"
        ));
        assert!(!is_unfinished_save(".draft.saving"));
        assert!(!is_unfinished_save(
            "record.json.0123456789abcdef0123456789abcdef.saving"
        ));
    }

    #[test]
    fn usage_counts_only_what_the_store_keeps() {
        let folder = tempfile::tempdir().unwrap();
        let store = StudioDocuments::at(folder.path().to_path_buf());
        store
            .create(new_document(Vec::new()), "ana", 100)
            .unwrap()
            .record();
        let before = store.usage().unwrap();
        assert_eq!(before.pictures, 1);
        // A person's own files in the same folder.
        std::fs::create_dir_all(folder.path().join("M31")).unwrap();
        std::fs::write(folder.path().join("M31").join("light.fits"), [0u8; 4096]).unwrap();
        std::fs::write(folder.path().join("notes.txt"), b"mine").unwrap();
        assert_eq!(store.usage().unwrap(), before);
    }

    #[test]
    fn a_store_reads_the_folder_it_is_given() {
        let folder = tempfile::tempdir().unwrap();
        let chosen = StudioDocuments::at(folder.path().join("tank").join("studio"));
        let created = chosen
            .create(new_document(Vec::new()), "ana", 100)
            .unwrap()
            .record();
        assert!(folder
            .path()
            .join("tank")
            .join("studio")
            .join(&created.id)
            .join("record.json")
            .is_file());
        assert!(store(&folder).list(None, None).unwrap().is_empty());
        assert_eq!(chosen.usage().unwrap().pictures, 1);
    }

    #[test]
    fn a_database_id_cannot_leave_the_folder() {
        let registry = Path::new("/srv/psf-guard/config.json");
        assert!(StudioDocuments::for_database(registry, "../x").is_err());
        assert!(StudioDocuments::for_database(registry, "").is_err());
        assert!(StudioDocuments::for_database(registry, "db-1a2b").is_ok());
    }
}
