//! Where an uploaded light's file is: the upload mappings PSF Guard stores
//! for scheduler rows, read in one table scan, so pixel results measured
//! from an earlier upload are not reused.

use crate::error::Error;
use psf_guard_api::error::AppError;
use psf_stacking::ids::ImageId;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub fn metadata_text<'a>(metadata: &'a serde_json::Value, name: &str) -> Option<&'a str> {
    metadata.as_object()?.iter().find_map(|(key, value)| {
        key.eq_ignore_ascii_case(name)
            .then(|| value.as_str())
            .flatten()
    })
}

pub fn legacy_image_identity(
    project_id: i64,
    target_id: i64,
    acquired_date: Option<i64>,
    filter_name: Option<&str>,
    metadata: &str,
) -> Option<String> {
    let metadata = serde_json::from_str::<serde_json::Value>(metadata).ok();
    let capture_time = acquired_date.or_else(|| {
        metadata
            .as_ref()
            .and_then(|value| metadata_text(value, "ExposureStartTime"))
            .and_then(psf_stacking::frame_headers::parse_fits_datetime)
    })?;
    let filter_name = filter_name
        .filter(|value| !value.trim().is_empty())
        .or_else(|| {
            metadata
                .as_ref()
                .and_then(|value| metadata_text(value, "FilterName"))
        })?
        .trim()
        .to_ascii_lowercase();

    let mut hasher = Sha256::new();
    hasher.update(b"psf-guard-legacy-image-v2\0");
    hasher.update(project_id.to_le_bytes());
    hasher.update(target_id.to_le_bytes());
    hasher.update(capture_time.to_le_bytes());
    hasher.update(filter_name.as_bytes());
    if let Some(object) = metadata.and_then(|value| value.as_object().cloned()) {
        // Target Scheduler's metadata is not immutable: PSF Guard can add
        // DetectedStars/HFR after a quality scan and external tools can update
        // other derived measurements. Hash only acquisition settings that
        // identify the capture. FileName is intentionally absent because a
        // sync or operator may relocate the same row.
        const CAPTURE_KEYS: &[&str] = &[
            "SessionId",
            "ExposureStartTime",
            "ExposureDuration",
            "ExposureTime",
            "Gain",
            "Offset",
            "Binning",
            "ReadoutMode",
            "ROI",
            "FocuserPosition",
            "FocuserTemp",
            "RotatorPosition",
            "CameraTemp",
            "CameraTargetTemp",
            "PierSide",
        ];
        let stable = CAPTURE_KEYS
            .iter()
            .filter_map(|wanted| {
                object
                    .iter()
                    .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
                    .map(|(_, value)| (wanted.to_ascii_lowercase(), value))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        if let Ok(encoded) = serde_json::to_vec(&stable) {
            hasher.update(encoded);
        }
    }
    Some(format!("v2:{}", encode_digest(hasher.finalize())))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteImageFileMapping {
    pub acquiredimage_guid: Option<String>,
    pub acquiredimage_identity: Option<String>,
    pub source_path: String,
    pub source_sha256: String,
}

pub fn remote_mapping_artifact_revision(mapping: &RemoteImageFileMapping) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"remote-image-artifact-v1");
    hasher.update([0]);
    hasher.update(mapping.source_path.as_bytes());
    hasher.update([0]);
    hasher.update(mapping.source_sha256.to_ascii_lowercase().as_bytes());
    encode_digest(hasher.finalize())[..16].to_string()
}

pub fn mapping_matches_image(
    mapping: &RemoteImageFileMapping,
    image: &psf_stacking::models::AcquiredImage,
) -> bool {
    match image.guid.as_deref() {
        Some(guid) => mapping.acquiredimage_guid.as_deref() == Some(guid),
        None => {
            let legacy_identity = legacy_image_identity(
                i64::from(image.project_id),
                i64::from(image.target_id),
                image.acquired_date,
                Some(&image.filter_name),
                &image.metadata,
            );
            mapping.acquiredimage_guid.is_none()
                && legacy_identity.is_some()
                && mapping.acquiredimage_identity.as_deref() == legacy_identity.as_deref()
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MappedLightSource {
    pub revision: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct MappedLightSources {
    sources: std::collections::HashMap<ImageId, MappedLightSource>,
    invalid: std::collections::HashSet<ImageId>,
}

impl MappedLightSources {
    pub fn get(&self, image_id: &ImageId) -> Option<&MappedLightSource> {
        self.sources.get(image_id)
    }

    pub fn is_invalid(&self, image_id: ImageId) -> bool {
        self.invalid.contains(&image_id)
    }

    pub fn quality_revision(&self, image_id: ImageId) -> Option<&str> {
        if self.is_invalid(image_id) {
            Some("mapping:invalid")
        } else {
            self.get(&image_id).map(|source| source.revision.as_str())
        }
    }
}

/// Load live upload provenance for a set of scheduler rows in a single table
/// scan. Pixel-evidence consumers use this to reject stale caches after restart
/// without a per-image sidecar or one query per image.
pub fn mapped_light_sources<'a>(
    connection: &rusqlite::Connection,
    registered_roots: &[PathBuf],
    images: impl IntoIterator<Item = &'a psf_stacking::models::AcquiredImage>,
) -> Result<MappedLightSources, Error> {
    let images = images
        .into_iter()
        .map(|image| (image.id, image))
        .collect::<std::collections::HashMap<_, _>>();
    let mut sources = MappedLightSources::default();
    if images.is_empty()
        || !psf_stacking::ts_schema::table_exists(connection, "psf_guard_remote_image_file")
    {
        return Ok(sources);
    }

    let mut statement = connection.prepare(
        "SELECT acquiredimage_id, acquiredimage_guid, acquiredimage_identity,
                    source_path, source_sha256
             FROM psf_guard_remote_image_file",
    )?;
    let mappings = statement.query_map([], |row| {
        Ok((
            row.get::<_, ImageId>(0)?,
            RemoteImageFileMapping {
                acquiredimage_guid: row.get(1)?,
                acquiredimage_identity: row.get(2)?,
                source_path: row.get(3)?,
                source_sha256: row.get(4)?,
            },
        ))
    })?;
    for mapping in mappings {
        let (image_id, mapping) = mapping?;
        let Some(image) = images.get(&image_id) else {
            continue;
        };
        if mapping_matches_image(&mapping, image)
            && stored_path_is_registered(registered_roots, Path::new(&mapping.source_path))
        {
            sources.sources.insert(
                image_id,
                MappedLightSource {
                    revision: format!("mapping:{}", remote_mapping_artifact_revision(&mapping)),
                    path: PathBuf::from(&mapping.source_path),
                },
            );
        } else {
            sources.invalid.insert(image_id);
        }
    }
    Ok(sources)
}

pub fn stored_path_is_registered(registered_roots: &[PathBuf], stored_path: &Path) -> bool {
    registered_roots.iter().any(|root| {
        if stored_path.starts_with(root) {
            return true;
        }
        let Ok(canonical_root) = dunce::canonicalize(root) else {
            return false;
        };
        stored_path.starts_with(&canonical_root)
    })
}

pub fn encode_digest(digest: impl AsRef<[u8]>) -> String {
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(encoded, "{byte:02x}").expect("writing to a String cannot fail");
    }
    encoded
}

pub fn metadata_is_link(metadata: &std::fs::Metadata) -> bool {
    metadata.file_type().is_symlink() || is_reparse_point(metadata)
}

/// Whether Windows marks the entry as a reparse point, such as a junction,
/// which `is_symlink` does not report.
#[cfg(windows)]
fn is_reparse_point(metadata: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt as _;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse_point(_metadata: &std::fs::Metadata) -> bool {
    false
}

pub fn load_remote_image_file_mapping(
    connection: &rusqlite::Connection,
    image_id: i64,
) -> Result<Option<RemoteImageFileMapping>, AppError> {
    use rusqlite::OptionalExtension as _;

    connection
        .query_row(
            "SELECT acquiredimage_guid, acquiredimage_identity, source_path, source_sha256
             FROM psf_guard_remote_image_file
             WHERE acquiredimage_id = ?1",
            [image_id],
            |row| {
                Ok(RemoteImageFileMapping {
                    acquiredimage_guid: row.get(0)?,
                    acquiredimage_identity: row.get(1)?,
                    source_path: row.get(2)?,
                    source_sha256: row.get(3)?,
                })
            },
        )
        .optional()
        .map_err(AppError::db)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MappedLightFile {
    Absent,
    Invalid,
    Missing {
        artifact_revision: String,
    },
    Ready {
        path: PathBuf,
        sha256: String,
        artifact_revision: String,
    },
}

/// Resolve upload provenance for a scheduler image without hashing its file.
/// GUID presence is exact: a NULL mapping can only match a currently NULL
/// scheduler GUID, and legacy rows must retain their stored capture identity.
pub fn resolve_mapped_light_file(
    connection: &rusqlite::Connection,
    registered_roots: &[PathBuf],
    image: &psf_stacking::models::AcquiredImage,
) -> Result<MappedLightFile, AppError> {
    if !psf_stacking::ts_schema::table_exists(connection, "psf_guard_remote_image_file") {
        return Ok(MappedLightFile::Absent);
    }
    let Some(mapping) = load_remote_image_file_mapping(connection, i64::from(image.id))? else {
        return Ok(MappedLightFile::Absent);
    };
    if !mapping_matches_image(&mapping, image) {
        return Ok(MappedLightFile::Invalid);
    };
    let stored_path = Path::new(&mapping.source_path);
    if !stored_path_is_registered(registered_roots, stored_path) {
        return Ok(MappedLightFile::Invalid);
    }
    let artifact_revision = remote_mapping_artifact_revision(&mapping);
    match validated_existing_mapped_file(registered_roots, stored_path)? {
        Some(path) => Ok(MappedLightFile::Ready {
            path,
            sha256: mapping.source_sha256.clone(),
            artifact_revision,
        }),
        None => Ok(MappedLightFile::Missing { artifact_revision }),
    }
}

fn validated_existing_mapped_file(
    registered_roots: &[PathBuf],
    stored_path: &Path,
) -> Result<Option<PathBuf>, AppError> {
    for root in registered_roots {
        let Ok(canonical_root) = dunce::canonicalize(root) else {
            continue;
        };
        let relative = stored_path
            .strip_prefix(&canonical_root)
            .or_else(|_| stored_path.strip_prefix(root));
        let Ok(relative) = relative else {
            continue;
        };
        let mut current = canonical_root.clone();
        for component in relative.components() {
            let std::path::Component::Normal(segment) = component else {
                return Ok(None);
            };
            current.push(segment);
            let metadata = match std::fs::symlink_metadata(&current) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => {
                    return Err(AppError::InternalError(format!(
                        "checking mapped image path {}: {error}",
                        current.display()
                    )));
                }
            };
            if metadata_is_link(&metadata) {
                return Err(AppError::Conflict(
                    "mapped image path contains a symbolic link or junction".into(),
                ));
            }
        }
        let canonical_file = dunce::canonicalize(stored_path).map_err(|error| {
            AppError::InternalError(format!(
                "resolving mapped image file {}: {error}",
                stored_path.display()
            ))
        })?;
        return Ok(
            (canonical_file.is_file() && canonical_file.starts_with(&canonical_root))
                .then_some(canonical_file),
        );
    }
    Ok(None)
}
