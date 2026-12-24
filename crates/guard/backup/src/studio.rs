//! A catalog's PSF Studio project data in a full backup.
//!
//! The archive holds each picture's record, the documents of its revisions
//! and the files that are project data (see
//! [`FileUse::is_project_data`](psf_guard_studio_pictures::studio_documents::FileUse::is_project_data)),
//! laid out as the catalog's Studio folder is:
//!
//! ```text
//! catalogs/<slug>/studio/<document id>/record.json
//! catalogs/<slug>/studio/<document id>/revisions/<n>.json
//! catalogs/<slug>/studio/files/<sha256>
//! ```
//!
//! A picture's image files are left out, as FITS and XISF frames are:
//! exports, previews, files saved from an editor and files layers show.
//! The manifest lists each one with its hash and size.
//!
//! The backup takes no lock, so PSF Studio saves while it runs. The plan
//! lists a picture's revisions and project files before its record, and the
//! record is written last, cut down to the revisions the archive holds: a
//! revision saved after the plan was made, or one removed before it was
//! copied, is not in the archive's record. A revision's document never
//! changes once written, so each picture in the archive is one the Studio
//! folder held at some moment of the run.

use super::{FileKind, FileRole, ManifestFile, PlanItem};
use anyhow::{Context, Result};
use psf_guard_core::db_registry::DbEntry;
use psf_guard_studio_pictures::studio_documents::{DocumentRecord, StudioDocuments};
use psf_stacking::ids::DatabaseId;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// A Studio file that was in the plan and is gone: the picture was deleted
/// or the revision dropped while the backup ran. Not a problem.
#[derive(Debug)]
pub struct Gone;

impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("removed while the backup ran")
    }
}

impl std::error::Error for Gone {}

/// An image file of a PSF Studio picture that the archive leaves out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudioLeftOut {
    pub catalog_id: String,
    pub document_id: String,
    pub document_name: String,
    /// `export`, `preview`, or the role PSF Studio gave the file.
    pub what: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub sha256: String,
    /// `None` when the file is not in the Studio folder.
    pub bytes: Option<u64>,
    /// Where the file is: copy it from here to keep it.
    pub source: String,
}

/// The folder in the archive that mirrors a catalog's Studio folder.
pub fn archive_folder(catalog_id: &str) -> String {
    format!("catalogs/{catalog_id}/studio")
}

/// A catalog's Studio folder: the one its registry entry names, or the
/// default beside the registry.
pub fn folder(registry_path: &Path, entry: &DbEntry) -> Option<PathBuf> {
    psf_guard_studio_pictures::studio_home::folder_in_use(
        registry_path,
        &entry.id,
        entry
            .studio_dir
            .as_deref()
            .filter(|folder| !folder.trim().is_empty())
            .map(Path::new),
    )
    .ok()
}

/// The Studio folder a person chose for a catalog, when that folder is not
/// there: on a drive that is not connected, say. Its pictures cannot be
/// read, which is not the same as a catalog with no pictures.
pub fn missing_chosen_folder(entry: &DbEntry) -> Option<PathBuf> {
    let chosen = entry
        .studio_dir
        .as_deref()
        .filter(|folder| !folder.trim().is_empty())
        .map(PathBuf::from)?;
    (!chosen.is_dir()).then_some(chosen)
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |metadata| metadata.len())
}

/// What a full backup copies from a catalog's Studio folder.
pub fn plan_items(registry_path: &Path, entry: &DbEntry) -> Vec<PlanItem> {
    folder(registry_path, entry)
        .map(|folder| folder_items(folder, &entry.id))
        .unwrap_or_default()
}

/// What a full backup copies from the Studio folder of the fused projects,
/// which have no entry in the registry.
pub fn fused_plan_items(registry_path: &Path) -> Vec<PlanItem> {
    let id = DatabaseId::from(psf_guard_core::slug::FUSION);
    psf_guard_studio_pictures::studio_home::default_folder(registry_path, &id)
        .map(|folder| folder_items(folder, &id))
        .unwrap_or_default()
}

/// The files to copy from a Studio folder, each picture's record after its
/// revisions and project files. Nothing when the folder holds no picture.
fn folder_items(folder: PathBuf, catalog: &DatabaseId) -> Vec<PlanItem> {
    let store = StudioDocuments::at(folder.clone());
    let mut records = match store.all_records() {
        Ok(records) => records,
        Err(error) => {
            tracing::warn!(
                "Backup could not read the PSF Studio folder {}: {error:#}",
                folder.display()
            );
            return Vec::new();
        }
    };
    records.sort_by(|left, right| left.id.cmp(&right.id));
    let archive = archive_folder(catalog.as_str());
    let item = |role, kind, source: PathBuf, archive_path: String| PlanItem {
        role,
        kind,
        bytes: size(&source),
        source,
        archive_path,
        catalog_id: Some(catalog.to_string()),
        redacts: Vec::new(),
    };
    let mut items = Vec::new();
    let mut project_files = std::collections::BTreeSet::new();
    for record in &records {
        let document = folder.join(&record.id);
        for revision in &record.revisions {
            items.push(item(
                FileRole::StudioRevision,
                FileKind::Json,
                document
                    .join("revisions")
                    .join(format!("{}.json", revision.revision)),
                format!(
                    "{archive}/{}/revisions/{}.json",
                    record.id, revision.revision
                ),
            ));
            for file in revision.files.iter().filter(|file| file.is_project_data()) {
                if project_files.insert(file.sha256.clone())
                    && let Ok(source) = store.file_path(&file.sha256)
                {
                    items.push(item(
                        FileRole::StudioProjectFile,
                        FileKind::Data,
                        source,
                        format!("{archive}/files/{}", file.sha256),
                    ));
                }
            }
        }
        items.push(item(
            FileRole::StudioRecord,
            FileKind::Json,
            document.join("record.json"),
            format!("{archive}/{}/record.json", record.id),
        ));
    }
    items
}

/// Reads a planned Studio file. One that is gone is [`Gone`].
pub fn read(source: &Path) -> Result<Vec<u8>> {
    match std::fs::read(source) {
        Ok(bytes) => Ok(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(Gone.into()),
        Err(error) => Err(error).with_context(|| format!("reading {}", source.display())),
    }
}

/// A picture's record as the archive keeps it, and the image files it
/// names that the archive leaves out.
///
/// The record is read now and cut down to the revisions in `archived`, and
/// to the exports made from them. A record with no revision in the archive
/// is [`Gone`].
pub fn record_for_archive(
    item: &PlanItem,
    archived: &[ManifestFile],
) -> Result<(Vec<u8>, Vec<StudioLeftOut>)> {
    let bytes = read(&item.source)?;
    let mut record: DocumentRecord = serde_json::from_slice(&bytes)
        .with_context(|| format!("reading {}", item.source.display()))?;
    let prefix = item
        .archive_path
        .strip_suffix("/record.json")
        .unwrap_or(&item.archive_path);
    let in_archive = |revision: u32| {
        let path = format!("{prefix}/revisions/{revision}.json");
        archived.iter().any(|file| file.path == path)
    };
    let before = (record.revisions.len(), record.exports.len());
    record
        .revisions
        .retain(|revision| in_archive(revision.revision));
    if record.revisions.is_empty() {
        return Err(Gone.into());
    }
    record.exports.retain(|export| in_archive(export.revision));
    let bytes = if before == (record.revisions.len(), record.exports.len()) {
        bytes
    } else {
        serde_json::to_vec_pretty(&record)?
    };

    let catalog_id = item.catalog_id.clone().unwrap_or_default();
    let files = item
        .source
        .parent()
        .and_then(Path::parent)
        .map(|studio| studio.join("files"))
        .unwrap_or_default();
    let mut left_out = Vec::new();
    let mut leave = |what: &str, name: Option<&str>, sha256: &str| {
        let source = files.join(sha256);
        left_out.push(StudioLeftOut {
            catalog_id: catalog_id.clone(),
            document_id: record.id.clone(),
            document_name: record.name.clone(),
            what: what.to_string(),
            name: name.map(str::to_string),
            sha256: sha256.to_string(),
            bytes: std::fs::metadata(&source)
                .ok()
                .map(|metadata| metadata.len()),
            source: source.display().to_string(),
        });
    };
    for revision in &record.revisions {
        for file in revision.files.iter().filter(|file| !file.is_project_data()) {
            leave(&file.role, file.name.as_deref(), &file.sha256);
        }
        if let Some(preview) = &revision.preview {
            leave("preview", None, preview);
        }
    }
    for export in &record.exports {
        leave("export", Some(&export.name), &export.sha256);
    }
    Ok((bytes, left_out))
}

/// The left-out files with each file of a catalog listed once, however
/// many revisions and pictures use it.
pub fn listed_once(left_out: Vec<StudioLeftOut>) -> Vec<StudioLeftOut> {
    let mut seen = std::collections::BTreeSet::new();
    left_out
        .into_iter()
        .filter(|file| seen.insert((file.catalog_id.clone(), file.sha256.clone())))
        .collect()
}
