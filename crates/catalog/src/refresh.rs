//! Refreshing a catalog's directory tree and file caches.
//!
//! The directory tree indexes the catalog's image folders; the file caches
//! record which projects and targets have files. A request serves the
//! cached tree and asks for a rebuild once it is five minutes old. The
//! functions here are generic over [`CatalogRefresh`]: the catalog, its
//! file caches, and the server's refresh runner.

use psf_stacking::ids::{ProjectId, TargetId};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use psf_guard_core::catalog::{lock_recover, Catalog};
use psf_guard_core::scheduler_connection::open_scheduler_connection;
use psf_stacking::directory_tree::DirectoryTree;
use rusqlite::Connection;

use crate::files::{
    publish_directory_tree_cache, publish_file_check_cache, CatalogFiles, FileCatalog,
    RefreshStage, RefreshStatus,
};

/// Which refresh a catalog asks its server's refresh runner for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    /// The file caches, after the directory tree.
    Files,
    /// The directory tree alone.
    Tree,
}

/// How a newly published directory tree was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreeBuild {
    /// For a request that found no tree or a stale one.
    OnDemand,
    /// As the first stage of a file-cache refresh.
    FileRefresh,
}

/// A catalog whose directory tree and file caches can be refreshed: the
/// catalog and its files, plus the server that runs refreshes for it.
pub trait CatalogRefresh: FileCatalog {
    /// Queue `refresh` on the server's refresh runner. Returns false when
    /// no server runs refreshes for this catalog; the caller then runs the
    /// refresh on a thread of its own.
    fn queue_refresh(&self, refresh: Refresh) -> bool;

    /// A directory tree was built and published.
    fn tree_published(&self, tree: &Arc<DirectoryTree>, build: TreeBuild);
}

/// A copy of a catalog and its files that no server runs refreshes for.
struct Detached {
    catalog: Catalog,
    files: CatalogFiles,
}

impl Detached {
    fn of<C: CatalogRefresh + ?Sized>(c: &C) -> Self {
        Self {
            catalog: c.catalog().clone(),
            files: c.files().clone(),
        }
    }
}

impl FileCatalog for Detached {
    fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    fn files(&self) -> &CatalogFiles {
        &self.files
    }
    fn directory_tree(&self) -> Result<Arc<DirectoryTree>> {
        directory_tree(self)
    }
}

impl<T: CatalogRefresh + ?Sized> CatalogRefresh for Arc<T> {
    fn queue_refresh(&self, refresh: Refresh) -> bool {
        (**self).queue_refresh(refresh)
    }
    fn tree_published(&self, tree: &Arc<DirectoryTree>, build: TreeBuild) {
        (**self).tree_published(tree, build)
    }
}

impl CatalogRefresh for Detached {
    fn queue_refresh(&self, _: Refresh) -> bool {
        false
    }
    fn tree_published(&self, _: &Arc<DirectoryTree>, _: TreeBuild) {}
}

/// Get the directory tree for file lookups. Never lets the request path
/// pay for a full filesystem scan when *any* tree exists: a fresh tree is
/// served as-is, a stale one is served immediately while the database's
/// refresh runner revalidates it (on a slow network mount a scan can take a minute —
/// blocking requests on it starves the UI). Only a cold cache (no tree at
/// all) blocks, and then all concurrent callers share a single scan.
pub fn directory_tree<C: CatalogRefresh + ?Sized>(c: &C) -> Result<Arc<DirectoryTree>> {
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache {
            let stale = tree.is_older_than(Duration::from_secs(300));
            let tree = Arc::clone(tree);
            if stale {
                spawn_directory_tree_rebuild(c);
            }
            return Ok(tree);
        }
    }

    // Cold cache: one caller scans; the rest wait here and reuse the result.
    let _guard = lock_recover(&c.files().tree_build_lock);
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache {
            return Ok(Arc::clone(tree));
        }
    }
    rebuild_directory_tree(c)
}

/// Ask for a background rebuild of the directory tree, on the
/// database's refresh runner. A request while one is queued or running
/// adds nothing.
fn spawn_directory_tree_rebuild<C: CatalogRefresh + ?Sized>(c: &C) {
    if c.queue_refresh(Refresh::Tree) {
        return;
    }
    // A catalog no server works for, such as in a unit test: a thread of
    // its own.
    let detached = Detached::of(c);
    std::thread::spawn(move || revalidate_directory_tree(&detached));
}

/// Rebuild a stale directory tree, unless another scan is under way or
/// refreshed it meanwhile.
pub fn revalidate_directory_tree<C: CatalogRefresh + ?Sized>(c: &C) {
    let Some(inflight) = c.files().try_mark_directory_tree_rebuild() else {
        return;
    };
    let _build_guard = lock_recover(c.files().tree_build_lock.as_ref());
    // Drop the in-flight marker before releasing the build lock. A
    // waiter that acquires the lock next can then own the marker for its
    // actual scan instead of observing the prior scanner's flag.
    let _inflight = inflight;
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache
            && !tree.is_older_than(Duration::from_secs(300))
        {
            tracing::debug!(
                "Background directory tree rebuild skipped for db={}; another scan refreshed it",
                c.catalog().id
            );
            return;
        }
    }

    if let Err(e) = rebuild_directory_tree(c) {
        tracing::warn!(
            "Background directory tree rebuild failed for db={}: {}",
            c.catalog().id,
            e
        );
    }
}

fn rebuild_directory_tree<C: CatalogRefresh + ?Sized>(c: &C) -> Result<Arc<DirectoryTree>> {
    tracing::debug!(
        "Building directory tree cache for db={} ({} directories, sync)",
        c.catalog().id,
        c.catalog().image_dirs.len()
    );
    let roots: Vec<&std::path::Path> = c
        .catalog()
        .image_dir_paths
        .iter()
        .map(|p| p.as_path())
        .collect();
    let tree = DirectoryTree::build_multiple(&roots)?;
    let tree = publish_directory_tree_cache(
        c.files().directory_tree_cache.as_ref(),
        c.files().directory_tree_additions.as_ref(),
        tree,
    );
    let stats = tree.stats();

    tracing::debug!(
        "Directory tree built for db={}: {} files, {} directories across {} roots (age: {})",
        c.catalog().id,
        stats.total_files,
        stats.total_directories,
        stats.roots.len(),
        stats.format_age()
    );

    c.tree_published(&tree, TreeBuild::OnDemand);
    Ok(tree)
}

pub fn refresh_directory_tree_if_needed<C: CatalogRefresh + ?Sized>(
    c: &C,
) -> Result<Arc<DirectoryTree>> {
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache {
            if !tree.is_older_than(Duration::from_secs(300)) {
                tracing::debug!(
                    "Directory tree cache is fresh for db={}, skipping rebuild",
                    c.catalog().id
                );
                return Ok(Arc::clone(tree));
            } else {
                tracing::debug!(
                    "Directory tree cache is stale (>5min) for db={}, rebuilding",
                    c.catalog().id
                );
            }
        } else {
            tracing::debug!(
                "Directory tree cache is empty for db={}, building",
                c.catalog().id
            );
        }
    }
    let _guard = lock_recover(c.files().tree_build_lock.as_ref());
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache
            && !tree.is_older_than(Duration::from_secs(300))
        {
            return Ok(Arc::clone(tree));
        }
    }
    rebuild_directory_tree(c)
}

pub fn ensure_cache_available<C: CatalogRefresh + ?Sized>(c: &C) -> RefreshStatus {
    let status = {
        let cache = c.files().file_check_cache.read().unwrap();
        cache.get_refresh_status()
    };

    match status {
        RefreshStatus::NeedsRefresh => spawn_background_refresh(c),
        _ => status,
    }
}

/// What one file-cache refresh checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileCheckCounts {
    /// Images whose files were looked for.
    pub checked: usize,
    pub found: usize,
    pub missing: usize,
    pub duration: Duration,
}

/// Rebuild the directory tree if it is stale, then record which projects
/// and targets have files. The caller marks the refresh started and
/// finished; [`run_cache_refresh`] does both.
pub async fn refresh_file_caches<C: CatalogRefresh + ?Sized>(
    c: &C,
) -> Result<FileCheckCounts, anyhow::Error> {
    let start_time = std::time::Instant::now();
    let organization_revision = c
        .files()
        .file_check_cache
        .read()
        .unwrap()
        .organization_revision;
    tracing::info!("Starting unified cache refresh for db={}", c.catalog().id);

    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache
            .refresh_progress
            .set_stage(RefreshStage::InitializingDirectoryTree);
        cache
            .refresh_progress
            .set_directories_info(c.catalog().image_dir_paths.len());
    }

    if let Err(e) = refresh_directory_tree_with_progress(c).await {
        tracing::warn!("Directory tree cache refresh failed during refresh: {}", e);
    } else {
        tracing::debug!("Directory tree cache ready for unified cache refresh");
    }

    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache
            .refresh_progress
            .set_stage(RefreshStage::LoadingProjects);
    }

    // All refresh queries run on a dedicated connection so their (possibly
    // slow — e.g. a network-mounted sqlite where every transaction pays
    // lock round-trips) transactions never hold the shared request
    // connection's mutex. API handlers keep answering while this walks the
    // database; two readers coexist at the SQLite level.
    let refresh_conn = open_scheduler_connection(&c.catalog().database_path)
        .map_err(|e| anyhow::anyhow!("Opening refresh connection: {}", e))?;

    let projects = {
        let db = psf_stacking::db::Database::new(&refresh_conn);
        db.get_projects_with_images()
            .map_err(|e| anyhow::anyhow!("Failed to get projects: {}", e))?
    };

    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache.refresh_progress.set_projects_info(projects.len());
    }

    tracing::debug!(
        "Checking {} projects and their targets for file existence",
        projects.len()
    );

    let directory_tree = directory_tree(c).map_err(|e| {
        tracing::error!("Failed to get directory tree cache: {}", e);
        anyhow::anyhow!("Directory cache error: {}", e)
    })?;

    let mut project_cache_updates = std::collections::HashMap::new();
    let mut project_latest_image_updates = std::collections::HashMap::new();
    let mut target_cache_updates = std::collections::HashMap::new();
    let mut projects_with_files = 0;
    let mut targets_with_files = 0;
    let mut total_targets = 0;

    for project in &projects {
        {
            let mut cache = c.files().file_check_cache.write().unwrap();
            cache.refresh_progress.process_project(&project.name);
        }

        tracing::debug!("Processing project '{}' (ID: {})", project.name, project.id);

        // One query per project; per-target tallies are grouped in memory
        // so the refresh never rescans the whole image table per target.
        let images = {
            let db = psf_stacking::db::Database::new(&refresh_conn);
            db.get_images_by_project_id(project.id).map_err(|e| {
                anyhow::anyhow!("Failed to get images for project {}: {}", project.id, e)
            })?
        };
        if let Some(latest) = images
            .iter()
            .filter_map(|(image, _, _)| image.acquired_date)
            .max()
        {
            project_latest_image_updates.insert(project.id, latest);
        }

        // target_id -> (files found, files missing)
        let mut per_target: std::collections::HashMap<TargetId, (usize, usize)> =
            std::collections::HashMap::new();
        for (image, _project_name, _target_name) in &images {
            let entry = per_target.entry(image.target_id).or_insert((0, 0));
            let Ok(metadata) = serde_json::from_str::<serde_json::Value>(&image.metadata) else {
                continue;
            };
            let Some(filename_path) = metadata["FileName"].as_str() else {
                continue;
            };
            let filename = filename_path
                .split(&['\\', '/'][..])
                .next_back()
                .unwrap_or(filename_path);
            if directory_tree.find_file_first(filename).is_some() {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }

        let project_files_found: usize = per_target.values().map(|(f, _)| f).sum();
        let project_files_missing: usize = per_target.values().map(|(_, m)| m).sum();
        let project_has_files = project_files_found > 0;
        if project_has_files {
            projects_with_files += 1;
        }
        project_cache_updates.insert(project.id, project_has_files);

        {
            let mut cache = c.files().file_check_cache.write().unwrap();
            cache.refresh_progress.set_targets_info(per_target.len());
        }

        total_targets += per_target.len();
        for (target_id, (found, missing)) in per_target {
            let target_has_files = found > 0;
            if target_has_files {
                targets_with_files += 1;
            }
            target_cache_updates.insert(target_id, target_has_files);

            {
                let mut cache = c.files().file_check_cache.write().unwrap();
                cache
                    .refresh_progress
                    .complete_target(target_has_files, found, missing);
            }
        }

        {
            let mut cache = c.files().file_check_cache.write().unwrap();
            cache.refresh_progress.complete_project(
                project_has_files,
                project_files_found,
                project_files_missing,
            );
        }
    }

    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache
            .refresh_progress
            .set_stage(RefreshStage::UpdatingCache);
    }

    publish_file_check_cache(
        c.files().file_check_cache.as_ref(),
        c.files().file_check_additions.as_ref(),
        project_cache_updates,
        project_latest_image_updates,
        target_cache_updates,
        organization_revision,
    );

    let duration = start_time.elapsed();
    let total_checked = projects.len() + total_targets;
    let total_found = projects_with_files + targets_with_files;
    let total_missing = total_checked - total_found;

    tracing::info!(
        "Unified cache refresh for db={} completed in {:?} - {}/{} projects have files, {}/{} targets have files",
        c.catalog().id,
        duration,
        projects_with_files,
        projects.len(),
        targets_with_files,
        total_targets
    );

    Ok(FileCheckCounts {
        checked: total_checked,
        found: total_found,
        missing: total_missing,
        duration,
    })
}

fn spawn_background_refresh<C: CatalogRefresh + ?Sized>(c: &C) -> RefreshStatus {
    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        if cache.refresh_in_progress {
            return if cache.has_initial_data {
                RefreshStatus::InProgressServeStale
            } else {
                RefreshStatus::InProgressWait
            };
        }
        cache.mark_refresh_started();
    }

    if !c.queue_refresh(Refresh::Files) {
        // A catalog no server works for, such as in a unit test: a task of
        // its own.
        let detached = Detached::of(c);
        tokio::spawn(async move { run_cache_refresh(&detached).await });
    }

    let cache = c.files().file_check_cache.read().unwrap();
    if cache.has_initial_data {
        RefreshStatus::InProgressServeStale
    } else {
        RefreshStatus::InProgressWait
    }
}

/// Refresh the file caches, then mark the refresh finished. The caller
/// marked it started.
pub async fn run_cache_refresh<C: CatalogRefresh + ?Sized>(c: &C) {
    tracing::info!("Starting singleton cache refresh for db={}", c.catalog().id);

    let refresh_result = refresh_file_caches(c).await;

    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache.mark_refresh_completed();
    }

    match refresh_result {
        Ok(counts) => {
            tracing::info!(
                "Singleton cache refresh for db={} completed: {} checked, {} found, {} missing in {}ms",
                c.catalog().id,
                counts.checked,
                counts.found,
                counts.missing,
                counts.duration.as_millis()
            );
        }
        Err(e) => {
            tracing::error!("Cache refresh for db={} failed: {:?}", c.catalog().id, e);
        }
    }
}

pub fn force_directory_tree_refresh<C: CatalogRefresh + ?Sized>(c: &C) -> RefreshStatus {
    {
        let mut dir_cache = c.files().directory_tree_cache.write().unwrap();
        *dir_cache = None;
        tracing::info!(
            "Directory tree cache cleared for db={}, forcing refresh",
            c.catalog().id
        );
    }

    {
        let mut file_cache = c.files().file_check_cache.write().unwrap();
        file_cache.clear();
        tracing::info!(
            "File cache cleared for db={}, forcing complete refresh",
            c.catalog().id
        );
    }

    request_cache_refresh(c)
}

/// [`ensure_cache_available`] for a person who asked for a
/// refresh: the refresh it starts, or one already under way that the
/// person now waits on, is listed as their work, not as automatic.
pub fn request_cache_refresh<C: CatalogRefresh + ?Sized>(c: &C) -> RefreshStatus {
    {
        let mut cache = c.files().file_check_cache.write().unwrap();
        if cache.refresh_in_progress {
            cache.refresh_progress.requested = true;
        } else {
            cache.refresh_requested = true;
        }
    }
    let status = ensure_cache_available(c);
    if matches!(status, RefreshStatus::NotNeeded) {
        // Nothing started: a later expiry is not this person's.
        c.files()
            .file_check_cache
            .write()
            .unwrap()
            .refresh_requested = false;
    }
    status
}

async fn refresh_directory_tree_with_progress<C: CatalogRefresh + ?Sized>(
    c: &C,
) -> Result<Arc<DirectoryTree>> {
    {
        let cache = c.files().directory_tree_cache.read().unwrap();
        if let Some(ref tree) = *cache
            && !tree.is_older_than(Duration::from_secs(300))
        {
            tracing::debug!("Directory tree cache is fresh, skipping rebuild");
            return Ok(Arc::clone(tree));
        }
    }

    tracing::info!(
        "Building directory tree cache for db={} ({} directories) with progress tracking",
        c.catalog().id,
        c.catalog().image_dir_paths.len()
    );

    let (progress_tx, mut progress_rx) =
        tokio::sync::mpsc::unbounded_channel::<(usize, usize, String)>();
    let file_check_cache = Arc::clone(&c.files().file_check_cache);

    let progress_task = tokio::spawn(async move {
        while let Some((dirs_processed, files_processed, current_directory)) =
            progress_rx.recv().await
        {
            let mut cache = file_check_cache.write().unwrap();
            cache.refresh_progress.process_directory(&current_directory);
            cache.refresh_progress.directories_processed = dirs_processed;
            cache.refresh_progress.update_files_scanned(files_processed);
        }
    });

    let image_dir_paths = c.catalog().image_dir_paths.clone();
    let directory_tree_cache = Arc::clone(&c.files().directory_tree_cache);
    let directory_tree_additions = Arc::clone(&c.files().directory_tree_additions);
    let tree_build_lock = Arc::clone(&c.files().tree_build_lock);
    let tree_rebuild_inflight = c.files().tree_rebuild_inflight.clone();
    let tree_result = tokio::task::spawn_blocking(move || -> Result<(Arc<DirectoryTree>, bool)> {
        let _build_guard = lock_recover(tree_build_lock.as_ref());
        {
            let cache = directory_tree_cache.read().unwrap();
            if let Some(ref tree) = *cache
                && !tree.is_older_than(Duration::from_secs(300))
            {
                return Ok((Arc::clone(tree), false));
            }
        }
        let _inflight = tree_rebuild_inflight.claim();

        let roots: Vec<&std::path::Path> = image_dir_paths.iter().map(|p| p.as_path()).collect();

        let mut progress_callback =
            |dirs_processed: usize, files_processed: usize, current_directory: &str| {
                let _ = progress_tx.send((
                    dirs_processed,
                    files_processed,
                    current_directory.to_string(),
                ));
            };

        let tree = psf_stacking::directory_tree::DirectoryTree::build_multiple_with_progress(
            &roots,
            &mut progress_callback,
        )?;
        let tree = publish_directory_tree_cache(
            directory_tree_cache.as_ref(),
            directory_tree_additions.as_ref(),
            tree,
        );

        Ok((tree, true))
    })
    .await??;

    let (tree_result, built_tree) = tree_result;

    if built_tree {
        let mut cache = c.files().file_check_cache.write().unwrap();
        cache.refresh_progress.complete_directory();
        drop(cache);
        c.tree_published(&tree_result, TreeBuild::FileRefresh);
    } else {
        tracing::debug!(
            "Directory tree cache became fresh while refresh waited for db={}",
            c.catalog().id
        );
    }

    progress_task.abort();

    let stats = tree_result.stats();
    if built_tree {
        tracing::info!(
            "Directory tree built for db={} with progress tracking: {} files, {} directories across {} roots (age: {})",
            c.catalog().id,
            stats.total_files,
            stats.total_directories,
            stats.roots.len(),
            stats.format_age()
        );
    } else {
        tracing::debug!(
            "Reusing directory tree for db={}: {} files, {} directories across {} roots (age: {})",
            c.catalog().id,
            stats.total_files,
            stats.total_directories,
            stats.roots.len(),
            stats.format_age()
        );
    }

    Ok(tree_result)
}

/// Rebuild the Library navigation after `change`, which the log names, on a
/// read of its own. Call it once the change is committed: inside a write it
/// would wait for that write on a catalog with the rollback journal.
pub fn refresh_navigation_after<C: FileCatalog + ?Sized>(context: &C, change: &str) {
    let refreshed = context
        .catalog()
        .read_blocking(|conn| context.files().refresh_organization_navigation(conn));
    if let Err(error) = refreshed {
        tracing::warn!(db = %context.catalog().id, "{change} succeeded but navigation refresh failed: {error}");
    }
}

impl CatalogFiles {
    /// Rebuild membership-dependent navigation from the catalog and the tree
    /// already in memory. Organizing rows never needs another storage scan.
    pub fn refresh_organization_navigation(&self, conn: &Connection) -> Result<()> {
        let mut additions = self.file_check_additions.write().unwrap();
        let tree = self.directory_tree_cache.read().unwrap().clone();
        if tree.is_none() {
            let mut cache = self.file_check_cache.write().unwrap();
            cache.organization_revision = cache.organization_revision.wrapping_add(1);
            cache.has_initial_data = false;
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        let mut projects = HashMap::new();
        let mut dates = HashMap::<ProjectId, i64>::new();
        let mut targets = HashMap::new();
        let mut stmt = tx.prepare(
            "SELECT ai.projectId, ai.targetId, ai.acquireddate, ai.metadata
             FROM acquiredimage ai JOIN target t ON t.Id = ai.targetId
             JOIN project p ON p.Id = ai.projectId",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let project_id: ProjectId = row.get(0)?;
            let target_id: TargetId = row.get(1)?;
            let acquired_date: Option<i64> = row.get(2)?;
            let metadata: String = row.get(3)?;
            let found = tree.as_ref().is_some_and(|tree| {
                serde_json::from_str::<serde_json::Value>(&metadata)
                    .ok()
                    .and_then(|metadata| metadata["FileName"].as_str().map(str::to_owned))
                    .and_then(|filename| filename.rsplit(['\\', '/']).next().map(str::to_owned))
                    .is_some_and(|filename| tree.find_file_first(&filename).is_some())
            });
            *projects.entry(project_id).or_insert(false) |= found;
            *targets.entry(target_id).or_insert(false) |= found;
            if let Some(date) = acquired_date {
                dates
                    .entry(project_id)
                    .and_modify(|latest| *latest = (*latest).max(date))
                    .or_insert(date);
            }
        }
        drop(rows);
        drop(stmt);
        tx.commit()?;
        let mut cache = self.file_check_cache.write().unwrap();
        cache.projects_with_files = projects;
        cache.project_latest_image_dates = dates;
        cache.targets_with_files = targets;
        cache.organization_revision = cache.organization_revision.wrapping_add(1);
        cache.has_initial_data = true;
        cache.last_updated = std::time::Instant::now();
        additions.clear();
        Ok(())
    }
}
