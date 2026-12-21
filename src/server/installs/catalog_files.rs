//! The catalog and model files this server has, for a PSF Studio that is
//! linked to it: a list of them, and each one as a download.
//!
//! PSF Studio calibrates colors, plate solves and runs Seiza's noise model
//! and sharpen model on its own computer, from the same files this server
//! reads. A Studio on
//! this computer reads them where they are, from the folders the list
//! gives. A Studio on another computer downloads them, a file at a time,
//! and may ask for a range to go on with a download that broke off.
//!
//! A file is asked for by its key in the list, never by a path: a key that
//! is not in the list answers 404.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use psf_studio_core::calibration::{catalog_files, GaiaSource};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::server::state::AppState;
use psf_guard_api::error::AppError;
use psf_guard_api::response::ApiResponse;

/// The keys of the catalogs, in the order
/// [`psf_studio_core::calibration::catalog_files`] lists them. A test checks
/// that the two lists are the same length, as a catalog without a key is
/// left out of the list.
const CATALOG_KEYS: [&str; 7] = [
    "gaia_photometry",
    "star_catalog",
    "blind_index",
    "gaia_spectra",
    "object_catalog",
    "star_distances",
    "object_distances",
];
/// The kind of a noise model's file, and the start of its key; the file's
/// path under the models folder follows the key's `/`.
const NOISE_MODEL_KIND: &str = "noise_model";
/// The kind of a sharpen model's file, and the start of its key.
const SHARPEN_MODEL_KIND: &str = "sharpen_model";
/// The most model files listed: a models folder holds two models' few
/// files.
const MOST_MODEL_FILES: usize = 64;

/// One file a linked PSF Studio may read or download.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ServedFile {
    /// What the file is asked for by.
    pub key: String,
    /// `catalog`, `noise_model` or `sharpen_model`.
    pub kind: &'static str,
    /// The file's name on disk. A model's file keeps its path under the
    /// models folder, with `/` between its parts.
    pub name: String,
    /// What the file is, for a person: "Gaia photometry".
    pub label: String,
    pub used_for: String,
    pub bytes: u64,
    /// When the file last changed, in seconds since 1970: with its size,
    /// what tells a changed file from the one a client has.
    pub modified: u64,
}

/// What `GET /api/astrometry/catalogs/files` answers.
#[derive(Debug, Clone, Serialize)]
pub struct ServedFiles {
    /// The folder the catalogs are in, for a PSF Studio on this computer,
    /// which reads them there. `None` when the catalogs are not in one
    /// folder, or none is installed.
    pub catalog_folder: Option<String>,
    /// The folder of the noise model, the sharpen model and ONNX Runtime,
    /// for a PSF Studio on this computer.
    pub noise_model_folder: Option<String>,
    pub files: Vec<ServedFile>,
}

/// A file in the list, with where it is.
struct Listed {
    file: ServedFile,
    path: PathBuf,
}

fn modified_seconds(metadata: &std::fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_secs())
}

/// The catalogs under `source` that are installed.
fn listed_catalogs(source: &GaiaSource) -> Vec<Listed> {
    catalog_files(source)
        .into_iter()
        .zip(CATALOG_KEYS)
        .filter_map(|(catalog, key)| {
            let path = catalog.path?;
            let metadata = std::fs::metadata(&path)
                .ok()
                .filter(|file| file.is_file())?;
            Some(Listed {
                file: ServedFile {
                    key: key.to_string(),
                    kind: "catalog",
                    name: path.file_name()?.to_string_lossy().into_owned(),
                    label: catalog.name.to_string(),
                    used_for: catalog.used_for.to_string(),
                    bytes: metadata.len(),
                    modified: modified_seconds(&metadata),
                },
                path,
            })
        })
        .collect()
}

/// What the model in `folder` is, by its card: a sharpen model's files are
/// listed as such, and any other folder's as the noise model's, as every
/// file here was before the sharpen model.
fn model_kind(folder: &std::path::Path) -> (&'static str, &'static str, &'static str) {
    let sharpens = seiza_model::ModelBundle::open(folder)
        .is_ok_and(|bundle| bundle.card().task == seiza_model::Task::Sharpen);
    if sharpens {
        (SHARPEN_MODEL_KIND, "Seiza sharpen model", "sharpening")
    } else {
        (NOISE_MODEL_KIND, "Seiza noise model", "noise reduction")
    }
}

/// The files of the models under `models`, the folder Seiza's model store
/// keeps: every regular file beneath it, by its path from it.
fn listed_models(models: &std::path::Path) -> Vec<Listed> {
    let mut found = Vec::new();
    // Each model is one folder; its card is read once.
    let mut kinds = std::collections::HashMap::new();
    let mut folders = vec![models.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // A link is not followed: the list names files under the
            // models folder and nothing else.
            let Ok(metadata) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if metadata.is_dir() {
                folders.push(path);
                continue;
            }
            let Ok(inside) = path.strip_prefix(models) else {
                continue;
            };
            let name: Vec<String> = inside
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            // A partial download or a hidden file is not part of a model.
            if !metadata.is_file() || name.iter().any(|part| part.starts_with('.')) {
                continue;
            }
            let (kind, label, used_for) = *kinds
                .entry(name[0].clone())
                .or_insert_with(|| model_kind(&models.join(&name[0])));
            let name = name.join("/");
            found.push(Listed {
                file: ServedFile {
                    key: format!("{kind}/{name}"),
                    kind,
                    name,
                    label: label.to_string(),
                    used_for: used_for.to_string(),
                    bytes: metadata.len(),
                    modified: modified_seconds(&metadata),
                },
                path,
            });
        }
    }
    found.sort_by(|a, b| a.file.key.cmp(&b.file.key));
    found.truncate(MOST_MODEL_FILES);
    found
}

/// Where this server's catalogs are looked for: the folder its settings
/// give, or Seiza's standard places.
pub(crate) fn catalog_source(state: &AppState) -> GaiaSource {
    state.astrometry.catalog_source()
}

/// Every file a linked PSF Studio may ask for, read from disk now.
fn listed(state: &AppState) -> Vec<Listed> {
    let mut files = listed_catalogs(&catalog_source(state));
    files.extend(listed_models(
        &crate::server::installs::noise_model::config().models(),
    ));
    files
}

/// The catalog and model files this server has.
pub async fn list(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ApiResponse<ServedFiles>>, AppError> {
    let served = tokio::task::spawn_blocking(move || {
        let files = listed(&state);
        // One folder holds the catalogs when every one of them is in it.
        let mut folders = files
            .iter()
            .filter(|listed| listed.file.kind == "catalog")
            .filter_map(|listed| listed.path.parent().map(PathBuf::from));
        let first = folders.next();
        let catalog_folder = first
            .filter(|first| folders.all(|other| other == *first))
            .map(|folder| folder.to_string_lossy().into_owned());
        let model = crate::server::installs::noise_model::config();
        ServedFiles {
            catalog_folder,
            noise_model_folder: model
                .folder
                .is_dir()
                .then(|| model.folder.to_string_lossy().into_owned()),
            files: files.into_iter().map(|listed| listed.file).collect(),
        }
    })
    .await
    .map_err(|error| AppError::InternalError(format!("Listing the catalogs failed: {error}")))?;
    Ok(Json(ApiResponse::success(served)))
}

/// The bytes a `Range` header asks for, of a file `bytes` long: the first
/// and the last, both counted from 0. `Ok(None)` for no header, which is
/// the whole file. `Err` for a range the file does not have, or a header
/// that asks for several ranges or is not understood.
fn range_of(header: Option<&str>, bytes: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(header) = header else {
        return Ok(None);
    };
    let spec = header.trim().strip_prefix("bytes=").ok_or(())?;
    if spec.contains(',') {
        return Err(());
    }
    let (first, last) = spec.split_once('-').ok_or(())?;
    let (first, last) = (first.trim(), last.trim());
    let range = if first.is_empty() {
        // The last N bytes.
        let count: u64 = last.parse().map_err(|_| ())?;
        if count == 0 {
            return Err(());
        }
        (bytes.saturating_sub(count), bytes.saturating_sub(1))
    } else {
        let first: u64 = first.parse().map_err(|_| ())?;
        let last = if last.is_empty() {
            bytes.saturating_sub(1)
        } else {
            last.parse::<u64>()
                .map_err(|_| ())?
                .min(bytes.saturating_sub(1))
        };
        (first, last)
    };
    (bytes > 0 && range.0 <= range.1 && range.0 < bytes)
        .then_some(Some(range))
        .ok_or(())
}

/// One listed file as a response: the whole of it, or the range asked for.
async fn serve(listed: Listed, range: Option<&str>) -> Response {
    let bytes = listed.file.bytes;
    let Ok(mut file) = tokio::fs::File::open(&listed.path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let range = match range_of(range, bytes) {
        Ok(range) => range,
        Err(()) => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{bytes}"))],
            )
                .into_response()
        }
    };
    let (first, last) = range.unwrap_or((0, bytes.saturating_sub(1)));
    let length = if bytes == 0 { 0 } else { last - first + 1 };
    if first > 0 && file.seek(std::io::SeekFrom::Start(first)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(
        file.take(length),
        psf_guard_core::file_body::CHUNK,
    ));
    let mut response = Response::new(body);
    *response.status_mut() = if range.is_some() {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/octet-stream"),
    );
    headers.insert(
        header::ACCEPT_RANGES,
        header::HeaderValue::from_static("bytes"),
    );
    headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from(length));
    if range.is_some()
        && let Ok(value) = header::HeaderValue::from_str(&format!("bytes {first}-{last}/{bytes}"))
    {
        headers.insert(header::CONTENT_RANGE, value);
    }
    response
}

/// One catalog or model file, by its key in the list.
pub async fn download(
    State(state): State<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Response {
    let found = tokio::task::spawn_blocking(move || {
        listed(&state)
            .into_iter()
            .find(|listed| listed.file.key == key)
    })
    .await
    .ok()
    .flatten();
    let Some(listed) = found else {
        return AppError::NotFoundMessage("This server has no such catalog or model file".into())
            .into_response();
    };
    let range = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    serve(listed, range.as_deref()).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    fn listed_file(path: &std::path::Path, key: &str) -> Listed {
        let metadata = std::fs::metadata(path).unwrap();
        Listed {
            file: ServedFile {
                key: key.to_string(),
                kind: "catalog",
                name: path.file_name().unwrap().to_string_lossy().into_owned(),
                label: "Test".to_string(),
                used_for: "tests".to_string(),
                bytes: metadata.len(),
                modified: modified_seconds(&metadata),
            },
            path: path.to_path_buf(),
        }
    }

    #[test]
    fn a_range_is_read_as_the_bytes_it_asks_for() {
        assert_eq!(range_of(None, 100), Ok(None));
        assert_eq!(range_of(Some("bytes=10-19"), 100), Ok(Some((10, 19))));
        assert_eq!(range_of(Some("bytes=90-"), 100), Ok(Some((90, 99))));
        // Past the end, the last byte is the file's last.
        assert_eq!(range_of(Some("bytes=90-500"), 100), Ok(Some((90, 99))));
        assert_eq!(range_of(Some("bytes=-10"), 100), Ok(Some((90, 99))));
        // A start at or past the end, several ranges, and other units are
        // refused.
        assert_eq!(range_of(Some("bytes=100-"), 100), Err(()));
        assert_eq!(range_of(Some("bytes=20-10"), 100), Err(()));
        assert_eq!(range_of(Some("bytes=0-1,5-6"), 100), Err(()));
        assert_eq!(range_of(Some("pages=1-2"), 100), Err(()));
        assert_eq!(range_of(Some("bytes=0-"), 0), Err(()));
    }

    #[tokio::test]
    async fn a_file_is_served_whole_or_as_the_range_asked_for() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("stars.bin");
        let body: Vec<u8> = (0..1000_u32).map(|at| (at % 251) as u8).collect();
        std::fs::write(&path, &body).unwrap();

        let whole = serve(listed_file(&path, "star_catalog"), None).await;
        assert_eq!(whole.status(), StatusCode::OK);
        assert_eq!(whole.headers()[header::CONTENT_LENGTH], "1000");
        assert_eq!(whole.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(
            whole
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
            body
        );

        let part = serve(listed_file(&path, "star_catalog"), Some("bytes=400-")).await;
        assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(part.headers()[header::CONTENT_RANGE], "bytes 400-999/1000");
        assert_eq!(part.headers()[header::CONTENT_LENGTH], "600");
        assert_eq!(
            part.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
            body[400..]
        );

        let refused = serve(listed_file(&path, "star_catalog"), Some("bytes=1000-")).await;
        assert_eq!(refused.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(refused.headers()[header::CONTENT_RANGE], "bytes */1000");
    }

    #[test]
    fn a_model_s_files_are_listed_by_their_place_under_the_models_folder() {
        let folder = tempfile::tempdir().unwrap();
        let models = folder.path().join("models");
        std::fs::create_dir_all(models.join("noise-v1")).unwrap();
        std::fs::write(models.join("noise-v1/model.onnx"), b"weights").unwrap();
        std::fs::write(models.join("noise-v1/card.json"), b"{}").unwrap();
        std::fs::write(models.join("noise-v1/.model.onnx.part"), b"half").unwrap();
        // A file beside the models folder is not a model's.
        std::fs::write(folder.path().join("secret.txt"), b"no").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(folder.path().join("secret.txt"), models.join("link")).unwrap();

        let keys: Vec<String> = listed_models(&models)
            .into_iter()
            .map(|listed| listed.file.key)
            .collect();
        assert_eq!(
            keys,
            [
                "noise_model/noise-v1/card.json",
                "noise_model/noise-v1/model.onnx"
            ]
        );
        // A key that is not in the list is no file, whatever it spells.
        let asked = "noise_model/../secret.txt";
        assert!(!listed_models(&models)
            .iter()
            .any(|listed| listed.file.key == asked));
        assert!(listed_models(&folder.path().join("absent")).is_empty());
    }

    #[test]
    fn a_sharpen_model_s_files_are_listed_as_its_own_kind() {
        let folder = tempfile::tempdir().unwrap();
        let models = folder.path().join("models");
        let card = |file: &str| {
            let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("crates/shared/psf-studio-core/tests/fixtures/models");
            std::fs::read_to_string(fixtures.join(file)).unwrap()
        };
        for (name, file, graph) in [
            ("noise-v1", "noise-card.json", "model-f32.onnx"),
            ("sharpen-v1", "sharpen-card.json", "body-f32.onnx"),
        ] {
            std::fs::create_dir_all(models.join(name)).unwrap();
            std::fs::write(
                models.join(name).join("card.json"),
                card(file).replace("NAME", name),
            )
            .unwrap();
            std::fs::write(models.join(name).join(graph), b"weights").unwrap();
        }
        let listed: Vec<(String, &str, String)> = listed_models(&models)
            .into_iter()
            .map(|listed| (listed.file.key, listed.file.kind, listed.file.label))
            .collect();
        let row =
            |key: &str, kind: &'static str, label: &str| (key.to_string(), kind, label.to_string());
        assert_eq!(
            listed,
            [
                row(
                    "noise_model/noise-v1/card.json",
                    "noise_model",
                    "Seiza noise model"
                ),
                row(
                    "noise_model/noise-v1/model-f32.onnx",
                    "noise_model",
                    "Seiza noise model"
                ),
                row(
                    "sharpen_model/sharpen-v1/body-f32.onnx",
                    "sharpen_model",
                    "Seiza sharpen model"
                ),
                row(
                    "sharpen_model/sharpen-v1/card.json",
                    "sharpen_model",
                    "Seiza sharpen model"
                ),
            ]
        );
        // The name is the file's place under the models folder, whatever
        // its kind, so a Studio on this computer finds it there.
        assert!(listed_models(&models)
            .iter()
            .all(|listed| models.join(&listed.file.name) == listed.path));
    }

    #[test]
    fn only_installed_catalogs_are_listed() {
        let folder = tempfile::tempdir().unwrap();
        assert!(listed_catalogs(&GaiaSource::At(folder.path().to_path_buf())).is_empty());
        std::fs::write(
            folder
                .path()
                .join(psf_studio_core::calibration::GAIA_PHOTOMETRY_FILE),
            b"gaia",
        )
        .unwrap();
        let listed = listed_catalogs(&GaiaSource::At(folder.path().to_path_buf()));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].file.key, "gaia_photometry");
        assert_eq!(listed[0].file.bytes, 4);
        assert_eq!(listed[0].file.kind, "catalog");
    }

    #[test]
    fn every_catalog_has_a_key() {
        let folder = tempfile::tempdir().unwrap();
        let source = GaiaSource::At(folder.path().to_path_buf());
        assert_eq!(catalog_files(&source).len(), CATALOG_KEYS.len());
        // The last two added are listed when installed.
        std::fs::write(folder.path().join("stars-gaia-spectra.bin"), b"spectra").unwrap();
        std::fs::write(folder.path().join("objects.bin"), b"objects").unwrap();
        let listed = listed_catalogs(&source);
        let named: Vec<(&str, &str)> = listed
            .iter()
            .map(|listed| (listed.file.key.as_str(), listed.file.label.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                ("gaia_spectra", "Gaia spectra"),
                ("object_catalog", "Object catalog"),
            ]
        );
    }
}
