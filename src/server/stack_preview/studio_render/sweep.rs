//! Removing what the server no longer needs of its Studio pictures.
//!
//! Everything below `<cache>/<database>/studio/` can be made again from
//! the stacks and the documents, so it goes when nothing uses it:
//!
//! - **A store a document no longer uses.** A document gets a store under
//!   a new name when its stacks are built again or its Linear steps change.
//!   The document's stores other than the one its newest revision is
//!   prepared into go once no render has read them for an hour, with their
//!   late tools' results. The results a newer store still uses are linked
//!   into its own folder when it is written, so they stay.
//! - **A deleted document's folder**, when its document is deleted, and
//!   again in each sweep.
//! - **A rendered file** nobody has asked for in 30 days.
//! - **A temporary file** a stopped server left, after a day.
//!
//! The document's sources folder (`picture::SOURCES`), which every store
//! of it is prepared from, stays while the document does: it keeps the
//! tools' results and the plate solve the next store reads.
//!
//! A sweep runs for every database once an hour, on the storage budget's
//! timer ([`sweep_database`]), and for one document when a store of it is
//! written ([`after_store`]).
//!
//! The storage budget culls from the same folders when a volume is over
//! its limit, least recently used first ([`candidates`]), and also the
//! sources folder of a document none of whose stores is in use.
//!
//! Neither removes a store a request waits for or a job works on
//! (`StudioRenderLine::stores_in_use`), nor its tool results, its
//! document's sources folder or its document's layer files. A file's access time says when
//! a render last read it, and a tool or a wait behind a person's work can
//! outlast any age limit.

#[allow(unused_imports)]
use crate::server::stack_preview::host::StackHost;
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

/// Whether a store in use is in `folder`: the document's layer files are
/// then in use too.
fn has_store_in_use(folder: &Path, in_use: &HashSet<PathBuf>) -> bool {
    in_use.iter().any(|store| store.parent() == Some(folder))
}

/// The store a part of it belongs to: `<name>.sources` is of
/// `<name>.pgtiles`.
fn store_of_part(part: &Path) -> Option<PathBuf> {
    let name = part.file_name()?.to_string_lossy().into_owned();
    let stem = [".prepared.json", ".sources", ".late"]
        .iter()
        .find_map(|end| name.strip_suffix(end))?;
    Some(part.with_file_name(format!("{stem}.pgtiles")))
}

/// Removes from a document's cache folder what nothing uses, and returns
/// how many files and folders it removed:
///
/// - the stores other than `keep` that no render has read for
///   [`STORE_UNUSED`]. `keep` is the store the document's newest revision
///   is prepared into; with none given, every store stays, because the
///   sweep cannot tell which one the document uses;
/// - the rendered files nobody asked for in [`RENDER_UNUSED`];
/// - old temporary files.
///
/// A store in `in_use` stays, with its parts and the document's layer
/// files.
pub(crate) fn prune_document(
    folder: &Path,
    keep: Option<&Path>,
    now: SystemTime,
    in_use: &HashSet<PathBuf>,
) -> usize {
    let mut removed = 0;
    let stores = if keep.is_some() {
        stores_in(folder)
    } else {
        Vec::new()
    };
    for store in stores {
        if keep == Some(store.as_path())
            || in_use.contains(&store)
            || !unused_for(&store, now, STORE_UNUSED)
        {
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
        let preparing = store_of_part(&part).is_some_and(|store| in_use.contains(&store));
        if !preparing && unused_for(&part, now, TEMPORARY_KEPT) && remove(&part) {
            removed += 1;
        }
    }
    let files_in_use = has_store_in_use(folder, in_use);
    for sub in [RENDERS, FILES] {
        if sub == FILES && files_in_use {
            continue;
        }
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

/// The ids of the database's documents, or none when its Studio folder
/// cannot be read: that says nothing of which documents are gone.
fn live_documents<S: StackHost>(state: &S, ctx: &DatabaseContext) -> Option<HashSet<String>> {
    let _one_at_a_time = state
        .studio
        .documents_write
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let listed = picture::documents(state, ctx)
        .ok()
        .and_then(|documents| documents.list(None, None).ok())?;
    Some(listed.into_iter().map(|document| document.id).collect())
}

/// After a document's store is written: sweeps that document's folder,
/// keeping the new store, and removes the folders of deleted documents.
pub(super) fn after_store<S: StackHost>(
    state: &Arc<S>,
    ctx: &Arc<DatabaseContext>,
    document_id: &str,
    store: &Path,
) {
    prune_document(
        &picture::document_cache(&ctx.cache_dir_path, document_id),
        Some(store),
        SystemTime::now(),
        &state.stack_previews().studio_renders.stores_in_use(),
    );
    if let Some(live) = live_documents(state, ctx) {
        prune_deleted(&ctx.cache_dir_path, &live);
    }
}

/// Sweeps one database's Studio cache: the folders of deleted documents
/// go, and each document's folder is pruned ([`prune_document`]) with the
/// store its newest revision is prepared into kept. Returns how many
/// files and folders it removed. Nothing is removed when the Studio
/// folder cannot be read.
///
/// It reads each document's record, its newest revision and the project's
/// list of stacks, and renders nothing.
pub(crate) fn sweep_database<S: StackHost>(state: &S, ctx: &DatabaseContext, now: SystemTime) -> usize {
    if !ctx.cache_dir_path.join(FOLDER).is_dir() {
        return 0;
    }
    let Some(live) = live_documents(state, ctx) else {
        return 0;
    };
    let mut removed = prune_deleted(&ctx.cache_dir_path, &live);
    for document_id in &live {
        let folder = picture::document_cache(&ctx.cache_dir_path, document_id);
        if !folder.is_dir() {
            continue;
        }
        // A picture the server cannot plan, as when its stacks are gone,
        // keeps its stores: which one it uses is not known.
        let current = super::look(state, ctx, document_id, &picture::Wanted::Newest)
            .ok()
            .map(|looked| looked.plan.store);
        // Read for each document: a request may have arrived meanwhile.
        let in_use = state.stack_previews().studio_renders.stores_in_use();
        removed += prune_document(&folder, current.as_deref(), now, &in_use);
    }
    removed
}

/// What the storage budget may remove together: a store with its record,
/// sources and tool results, a rendered file with its record, or a copy of
/// a layer file.
pub(crate) struct Cullable {
    pub paths: Vec<PathBuf>,
    pub bytes: u64,
    pub last_used: SystemTime,
}

/// Whether a layer file in a document's cache folder takes space of its
/// own. The server links each layer file from the Studio folder, which
/// takes none, and copies it when the cache is on another volume.
fn is_copy(metadata: &std::fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.nlink() == 1
    }
    // Where the link count cannot be read, a link is offered too. Removing
    // one frees nothing, so the next pass culls more; the next render
    // links the file again.
    #[cfg(not(unix))]
    {
        let _ = metadata;
        true
    }
}

/// Every store, rendered file and copied layer file below a database's
/// cache folder that was not used in the last `recent`, least recently
/// used first. All of it can be made again. A store in `in_use` is left
/// out, and so are the layer files of its document.
pub(crate) fn candidates(
    cache_dir: &Path,
    now: SystemTime,
    recent: Duration,
    in_use: &HashSet<PathBuf>,
) -> Vec<Cullable> {
    let mut found = Vec::new();
    let Ok(documents) = std::fs::read_dir(cache_dir.join(FOLDER)) else {
        return found;
    };
    let idle = |used: SystemTime| now.duration_since(used).is_ok_and(|age| age >= recent);
    let offer = |found: &mut Vec<Cullable>, paths: Vec<PathBuf>, used: SystemTime| {
        found.push(Cullable {
            bytes: paths
                .iter()
                .map(|path| crate::server::cache_budget::tree_bytes(path))
                .sum(),
            paths,
            last_used: used,
        });
    };
    for document in documents.flatten() {
        let folder = document.path();
        for store in stores_in(&folder) {
            if in_use.contains(&store) {
                continue;
            }
            let Some(used) = last_used(&store).filter(|used| idle(*used)) else {
                continue;
            };
            offer(&mut found, store_group(&store), used);
        }
        if let Ok(renders) = std::fs::read_dir(folder.join(RENDERS)) {
            for render in renders.flatten() {
                let path = render.path();
                let name = render.file_name().to_string_lossy().into_owned();
                if name.ends_with(".json") || name.starts_with('.') {
                    continue;
                }
                let Some(used) = last_used(&path).filter(|used| idle(*used)) else {
                    continue;
                };
                let sidecar = picture::sidecar_path(&path);
                offer(&mut found, vec![path, sidecar], used);
            }
        }
        if has_store_in_use(&folder, in_use) {
            continue;
        }
        // What every store of the document is prepared from: its tools'
        // kept results and its plate solve, which the next store reads.
        let sources = folder.join(picture::SOURCES);
        if let Some(used) = last_used(&sources).filter(|used| idle(*used)) {
            offer(&mut found, vec![sources], used);
        }
        let Ok(files) = std::fs::read_dir(folder.join(FILES)) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if file.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if !file.metadata().is_ok_and(|metadata| is_copy(&metadata)) {
                continue;
            }
            let Some(used) = last_used(&path).filter(|used| idle(*used)) else {
                continue;
            };
            offer(&mut found, vec![path], used);
        }
    }
    found.sort_by_key(|cullable| cullable.last_used);
    found
}
