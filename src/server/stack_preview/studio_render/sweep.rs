//! Removing what the server no longer needs of its Studio pictures.
//!
//! Everything below `<cache>/<database>/studio/` can be made again from
//! the stacks and the documents, so it goes when nothing uses it:
//!
//! - **A store a document no longer uses.** A document gets a store under
//!   a new name when its stacks are built again or its Linear steps change.
//!   Once a new store is written, the document's other stores that no
//!   render has read for an hour go, with their sources and tool results.
//! - **A deleted document's folder**, when its document is deleted, and
//!   again in each sweep.
//! - **A rendered file** nobody has asked for in 30 days.
//! - **A temporary file** a stopped server left, after a day.
//!
//! The storage budget culls from the same folders when a volume is over
//! its limit, least recently used first ([`candidates`]).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::picture::{self, FILES, FOLDER, RENDERS};
use crate::server::database_context::DatabaseContext;
use crate::server::state::AppState;

/// How long a store stays after a render last read it, once its document
/// has a newer one: an earlier revision may still be on someone's screen.
const STORE_UNUSED: Duration = Duration::from_secs(60 * 60);
/// How long a rendered file stays after it was last asked for.
const RENDER_UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// How long a temporary file stays: no write takes a day.
const TEMPORARY_KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// When a file was last used: read, when the volume records that, else
/// written.
fn last_used(path: &Path) -> Option<SystemTime> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok();
    match (metadata.accessed().ok(), modified) {
        (Some(accessed), Some(modified)) => Some(accessed.max(modified)),
        (accessed, modified) => accessed.or(modified),
    }
}

fn unused_for(path: &Path, now: SystemTime, age: Duration) -> bool {
    last_used(path)
        .and_then(|used| now.duration_since(used).ok())
        .is_some_and(|elapsed| elapsed >= age)
}

fn remove(path: &Path) -> bool {
    let removed = if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match removed {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            tracing::warn!("Could not remove {}: {error}", path.display());
            false
        }
    }
}

/// Everything kept with the store at `store`: the store, its record, its
/// sources folder and its late tools' results.
pub(crate) fn store_group(store: &Path) -> Vec<PathBuf> {
    vec![
        store.to_path_buf(),
        psf_studio_core::prepare::prepared_record_path(store),
        store.with_extension("sources"),
        psf_studio_scene::late_tools::folder(store),
    ]
}

/// The stores in a document's cache folder.
fn stores_in(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "pgtiles")
                && path.is_file()
        })
        .collect()
}

/// What is left of a store whose `.pgtiles` file is gone: a record, a
/// sources folder or tool results with no store beside them.
fn orphaned_store_parts(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            let stem = [".prepared.json", ".sources", ".late"]
                .iter()
                .find_map(|end| name.strip_suffix(end));
            stem.is_some_and(|stem| !folder.join(format!("{stem}.pgtiles")).is_file())
        })
        .collect()
}

/// Removes from a document's cache folder the stores other than `keep`
/// that no render has read for [`STORE_UNUSED`], the rendered files nobody
/// asked for in [`RENDER_UNUSED`], and old temporary files. Returns how
/// many it removed.
pub(crate) fn prune_document(folder: &Path, keep: Option<&Path>, now: SystemTime) -> usize {
    let mut removed = 0;
    for store in stores_in(folder) {
        if keep == Some(store.as_path()) || !unused_for(&store, now, STORE_UNUSED) {
            continue;
        }
        removed += store_group(&store)
            .iter()
            .filter(|path| remove(path))
            .count();
    }
    for part in orphaned_store_parts(folder) {
        // A preparation under way writes its sources folder before its
        // store.
        if unused_for(&part, now, TEMPORARY_KEPT) && remove(&part) {
            removed += 1;
        }
    }
    for sub in [RENDERS, FILES] {
        let Ok(entries) = std::fs::read_dir(folder.join(sub)) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let age = if name.starts_with('.') {
                TEMPORARY_KEPT
            } else {
                RENDER_UNUSED
            };
            // A rendered file's record goes with it.
            if name.ends_with(".json") && sub == RENDERS {
                continue;
            }
            if unused_for(&path, now, age) && remove(&path) {
                removed += 1;
                let _ = std::fs::remove_file(picture::sidecar_path(&path));
            }
        }
    }
    // A store's partial file, left by a server that stopped mid-write.
    if let Ok(entries) = std::fs::read_dir(folder) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains(".partial-")
                && unused_for(&entry.path(), now, TEMPORARY_KEPT)
                && remove(&entry.path())
            {
                removed += 1;
            }
        }
    }
    removed
}

/// Removes the cache folders of documents that are not in `live`.
pub(crate) fn prune_deleted(cache_dir: &Path, live: &HashSet<String>) -> usize {
    let Ok(entries) = std::fs::read_dir(cache_dir.join(FOLDER)) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            // Only a folder named as a document is the server's to remove.
            crate::studio_documents::valid_id(&name) && !live.contains(&name)
        })
        .filter(|entry| remove(&entry.path()))
        .count()
}

/// Removes everything the server prepared and rendered of one document,
/// when the document is deleted.
pub(crate) fn forget(cache_dir: &Path, document_id: &str) {
    if crate::studio_documents::valid_id(document_id) {
        remove(&picture::document_cache(cache_dir, document_id));
    }
}

/// After a document's store is written: sweeps that document's folder,
/// keeping the new store, and removes the folders of deleted documents.
pub(super) fn after_store(
    state: &Arc<AppState>,
    ctx: &Arc<DatabaseContext>,
    document_id: &str,
    store: &Path,
) {
    let now = SystemTime::now();
    prune_document(
        &picture::document_cache(&ctx.cache_dir_path, document_id),
        Some(store),
        now,
    );
    let live = {
        let _one_at_a_time = state
            .studio_documents_write
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        picture::documents(state, ctx)
            .ok()
            .and_then(|documents| documents.list(None, None).ok())
    };
    // An unreadable Studio folder says nothing of which documents are
    // gone, so nothing is removed then.
    if let Some(live) = live {
        let live: HashSet<String> = live.into_iter().map(|document| document.id).collect();
        prune_deleted(&ctx.cache_dir_path, &live);
    }
}

/// What the storage budget may remove together: a store with its record,
/// sources and tool results, or a rendered file with its record.
pub(crate) struct Cullable {
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
    pub last_used: SystemTime,
}

/// Every store and rendered file below a database's cache folder that was
/// not used in the last `recent`, least recently used first. All of it can
/// be made again.
pub(crate) fn candidates(cache_dir: &Path, now: SystemTime, recent: Duration) -> Vec<Cullable> {
    let mut found = Vec::new();
    let Ok(documents) = std::fs::read_dir(cache_dir.join(FOLDER)) else {
        return found;
    };
    let idle = |used: SystemTime| now.duration_since(used).is_ok_and(|age| age >= recent);
    for document in documents.flatten() {
        let folder = document.path();
        for store in stores_in(&folder) {
            let Some(used) = last_used(&store).filter(|used| idle(*used)) else {
                continue;
            };
            let paths = store_group(&store);
            found.push(Cullable {
                bytes: paths
                    .iter()
                    .map(|path| crate::server::cache_budget::tree_bytes(path))
                    .sum(),
                paths,
                last_used: used,
            });
        }
        let Ok(renders) = std::fs::read_dir(folder.join(RENDERS)) else {
            continue;
        };
        for render in renders.flatten() {
            let path = render.path();
            let name = render.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") || name.starts_with('.') {
                continue;
            }
            let Some(used) = last_used(&path).filter(|used| idle(*used)) else {
                continue;
            };
            let paths = vec![path.clone(), picture::sidecar_path(&path)];
            found.push(Cullable {
                bytes: paths
                    .iter()
                    .map(|path| crate::server::cache_budget::tree_bytes(path))
                    .sum(),
                paths,
                last_used: used,
            });
        }
    }
    found.sort_by_key(|cullable| cullable.last_used);
    found
}
