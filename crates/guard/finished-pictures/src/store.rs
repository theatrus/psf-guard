//! The finished pictures' folder, beside the registry:
//!
//! ```text
//! finished-pictures/
//!     <id>/record.json        what is kept of the picture
//!     <id>/original-<n>.tif   the file a person added, as it was
//!     <id>/drawn-<n>.jpg      the image the Sky draws
//! ```
//!
//! `n` is the revision that wrote the file, so that a browser never shows
//! a replaced picture from its cache. Every file is written beside its
//! place and renamed into it.

use crate::model::{Drawn, FinishedPicture, FinishedPictureId, OriginalFile, ProjectKey};
use psf_guard_api::error::AppError;
use psf_stacking::ids::DatabaseId;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

const RECORD: &str = "record.json";
const INCOMING: &str = "incoming-";

/// Why the store could not do what it was asked.
#[derive(Debug)]
pub enum StoreError {
    NotFound,
    Io(PathBuf, std::io::Error),
    Record(PathBuf, String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("That picture is no longer there"),
            Self::Io(path, error) => write!(f, "{}: {error}", path.display()),
            Self::Record(path, error) => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<StoreError> for AppError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::NotFound => AppError::NotFoundMessage(error.to_string()),
            _ => AppError::InternalError(error.to_string()),
        }
    }
}

type Result<T> = std::result::Result<T, StoreError>;

/// Tells which file an error is about.
fn at<T>(path: &Path, result: std::io::Result<T>) -> Result<T> {
    result.map_err(|error| StoreError::Io(path.to_path_buf(), error))
}

/// A file that has arrived and is not yet part of a picture. It is removed
/// when it is dropped unkept.
#[derive(Debug)]
pub struct Incoming {
    path: PathBuf,
}

impl Incoming {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Incoming {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A file to keep as a picture's original.
pub struct NewFile {
    pub incoming: Incoming,
    /// What the person's file was called.
    pub name: String,
    pub extension: &'static str,
}

/// The finished pictures of one server.
pub struct PictureStore {
    root: PathBuf,
    writing: Mutex<()>,
}

impl PictureStore {
    pub fn at(root: PathBuf) -> Self {
        Self {
            root,
            writing: Mutex::default(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folder(&self, id: FinishedPictureId) -> PathBuf {
        self.root.join(id.to_string())
    }

    /// Where one of a picture's files is.
    pub fn file(&self, id: FinishedPictureId, stored: &str) -> PathBuf {
        self.folder(id).join(stored)
    }

    /// Every picture, the newest first. One whose record cannot be read is
    /// left out, and logged.
    pub fn pictures(&self) -> Result<Vec<FinishedPicture>> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(StoreError::Io(self.root.clone(), error)),
        };
        let mut pictures: Vec<FinishedPicture> = entries
            .filter_map(|entry| uuid::Uuid::parse_str(entry.ok()?.file_name().to_str()?).ok())
            .filter_map(|id| match self.picture(FinishedPictureId(id)) {
                Ok(picture) => Some(picture),
                Err(StoreError::NotFound) => None,
                Err(error) => {
                    tracing::warn!("A finished picture could not be read: {error}");
                    None
                }
            })
            .collect();
        pictures.sort_by_key(|picture| (std::cmp::Reverse(picture.added_at), picture.id));
        Ok(pictures)
    }

    pub fn picture(&self, id: FinishedPictureId) -> Result<FinishedPicture> {
        let path = self.file(id, RECORD);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::NotFound)
            }
            Err(error) => return Err(StoreError::Io(path, error)),
        };
        serde_json::from_slice(&bytes).map_err(|error| StoreError::Record(path, error.to_string()))
    }

    /// A place for a file that is about to arrive.
    pub fn incoming(&self) -> Result<Incoming> {
        at(&self.root, std::fs::create_dir_all(&self.root))?;
        Ok(Incoming {
            path: self
                .root
                .join(format!("{INCOMING}{}", uuid::Uuid::new_v4())),
        })
    }

    /// Adds `picture`, with its original when that has arrived.
    pub fn add(
        &self,
        mut picture: FinishedPicture,
        file: Option<NewFile>,
    ) -> Result<FinishedPicture> {
        let _one_at_a_time = self.lock();
        let folder = self.folder(picture.id);
        at(&folder, std::fs::create_dir_all(&folder))?;
        if let Some(file) = file {
            picture.file = Some(self.keep(&picture, file)?);
        }
        self.write(&picture)?;
        Ok(picture)
    }

    /// Changes a picture because a person asked, with a new original when
    /// one is given. Files that its record no longer has are removed, and
    /// work on the revision before changes nothing.
    pub fn change(
        &self,
        id: FinishedPictureId,
        file: Option<NewFile>,
        change: impl FnOnce(&mut FinishedPicture),
    ) -> Result<FinishedPicture> {
        let _one_at_a_time = self.lock();
        let mut picture = self.picture(id)?;
        picture.revision += 1;
        change(&mut picture);
        if let Some(file) = file {
            picture.file = Some(self.keep(&picture, file)?);
        }
        self.write(&picture)?;
        self.tidy(&picture);
        Ok(picture)
    }

    /// Gives a picture another name. Work on it goes on.
    pub fn rename(&self, id: FinishedPictureId, name: String) -> Result<FinishedPicture> {
        let _one_at_a_time = self.lock();
        let mut picture = self.picture(id)?;
        picture.name = name;
        self.write(&picture)?;
        Ok(picture)
    }

    /// Records what work on `revision` found, with the original it copied
    /// when there is one. `None` when a person has changed or removed the
    /// picture since.
    pub fn finish(
        &self,
        id: FinishedPictureId,
        revision: u32,
        file: Option<NewFile>,
        change: impl FnOnce(&mut FinishedPicture),
    ) -> Result<Option<FinishedPicture>> {
        let _one_at_a_time = self.lock();
        let mut picture = match self.picture(id) {
            Ok(picture) if picture.revision == revision => picture,
            Ok(_) | Err(StoreError::NotFound) => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(file) = file {
            picture.file = Some(self.keep(&picture, file)?);
        }
        change(&mut picture);
        self.write(&picture)?;
        self.tidy(&picture);
        Ok(Some(picture))
    }

    /// Writes the image the Sky draws of `revision`. The record has it only
    /// once [`Self::finish`] puts it there.
    pub fn write_drawn(&self, id: FinishedPictureId, revision: u32, jpeg: &[u8]) -> Result<String> {
        let stored = format!("drawn-{revision}.jpg");
        let path = self.file(id, &stored);
        write_file(&path, jpeg)?;
        Ok(stored)
    }

    pub fn remove(&self, id: FinishedPictureId) -> Result<()> {
        let _one_at_a_time = self.lock();
        let folder = self.folder(id);
        // Without its record it is gone, whatever happens to the rest.
        match std::fs::remove_file(folder.join(RECORD)) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StoreError::NotFound)
            }
            Err(error) => return Err(StoreError::Io(folder, error)),
        }
        at(&folder, std::fs::remove_dir_all(&folder))
    }

    /// Follows a catalog whose registry id changed.
    pub fn catalog_renamed(&self, before: &DatabaseId, after: &DatabaseId) -> Result<()> {
        self.move_all(|of| of.catalog == *before, |of| of.catalog = after.clone())
    }

    /// Follows a project that was merged into another.
    pub fn project_merged(&self, from: &ProjectKey, into: &ProjectKey) -> Result<()> {
        self.move_all(|of| of.is(from), |of| *of = into.clone())
    }

    fn move_all(
        &self,
        moves: impl Fn(&ProjectKey) -> bool,
        change: impl Fn(&mut ProjectKey),
    ) -> Result<()> {
        let _one_at_a_time = self.lock();
        for mut picture in self.pictures()? {
            if moves(&picture.of) {
                change(&mut picture.of);
                self.write(&picture)?;
            }
        }
        Ok(())
    }

    /// Removes files whose upload ended with the server. Call it before the
    /// server takes requests.
    pub fn remove_unfinished_uploads(&self) {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(INCOMING) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }

    fn keep(&self, picture: &FinishedPicture, file: NewFile) -> Result<OriginalFile> {
        let stored = format!("original-{}.{}", picture.revision, file.extension);
        let path = self.file(picture.id, &stored);
        let bytes = at(&file.incoming.path, std::fs::metadata(&file.incoming.path))?.len();
        at(&path, std::fs::rename(&file.incoming.path, &path))?;
        Ok(OriginalFile {
            name: file.name,
            stored,
            bytes,
        })
    }

    fn write(&self, picture: &FinishedPicture) -> Result<()> {
        let path = self.file(picture.id, RECORD);
        let text = serde_json::to_vec_pretty(picture)
            .map_err(|error| StoreError::Record(path.clone(), error.to_string()))?;
        write_file(&path, &text)
    }

    /// Removes files in a picture's folder that its record does not have.
    fn tidy(&self, picture: &FinishedPicture) {
        let kept = [
            Some(RECORD),
            picture.file.as_ref().map(|file| file.stored.as_str()),
            picture.drawn.as_ref().map(|drawn| drawn.stored.as_str()),
        ];
        let Ok(entries) = std::fs::read_dir(self.folder(picture.id)) else {
            return;
        };
        for entry in entries.flatten() {
            if !kept.contains(&entry.file_name().to_str()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// Writes a file beside its place and moves it there.
fn write_file(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let beside = path.with_extension(format!("{}.part", uuid::Uuid::new_v4()));
    let written = std::fs::File::create(&beside)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&beside, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    at(path, written)
}

/// What a backup copies of a picture: its record and the image the Sky
/// draws, below the pictures' folder. The original stays out, as every
/// image file does.
pub fn backed_up(root: &Path) -> Vec<PathBuf> {
    let store = PictureStore::at(root.to_path_buf());
    store
        .pictures()
        .unwrap_or_default()
        .iter()
        .flat_map(|picture| {
            let folder = PathBuf::from(picture.id.to_string());
            let drawn = picture
                .drawn
                .as_ref()
                .map(|drawn: &Drawn| folder.join(&drawn.stored));
            drawn.into_iter().chain([folder.join(RECORD)])
        })
        .collect()
}

#[cfg(test)]
mod tests;
