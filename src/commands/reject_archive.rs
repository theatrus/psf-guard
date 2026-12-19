//! Out-of-tree reject archive support.
//!
//! Owns the `psf_guard_archive` sibling table inside the Target Scheduler
//! database. Each row records that psf-guard moved a rejected FITS file
//! (and its same-stem sidecars) out of the tree PixInsight loads in bulk,
//! keyed on the upstream `acquiredimage.guid` so it stays joinable across
//! TS exports/reimports.
//!
//! The safety model and design rationale live in
//! `docs/design/reject-archive.md`.

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};

use crate::commands::filter_rejected::get_possible_paths;
use crate::db::{Database, SchemaCapabilities};
use crate::db_registry::RejectArchiveOverrides;
use crate::directory_tree::DirectoryTree;
use crate::models::GradingStatus;

/// Compiled-in defaults for the reject-archive feature. Overridden by
/// per-DB registry fields (`DbEntry.reject_archive`), then by per-invocation
/// CLI flags. See `docs/design/reject-archive.md` §4.2 for the precedence
/// rules.
pub const DEFAULT_SEGMENT_NAME: &str = "REJECT";
pub const DEFAULT_DEPTH: u32 = 1;
/// A sidecar is a companion file, never a frame: PSF Guard catalogs `.xisf`
/// as an image in its own right, so archiving one as a sibling's sidecar
/// would move a frame that has its own grade.
pub const DEFAULT_SIDECAR_EXTS: &[&str] = &[".json", ".txt"];

/// Resolved (CLI ∪ per-DB ∪ defaults) configuration used at command time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectArchiveConfig {
    pub segment_name: String,
    pub depth: u32,
    pub sidecar_exts: Vec<String>,
}

impl Default for RejectArchiveConfig {
    fn default() -> Self {
        Self {
            segment_name: DEFAULT_SEGMENT_NAME.to_string(),
            depth: DEFAULT_DEPTH,
            sidecar_exts: DEFAULT_SIDECAR_EXTS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
        }
    }
}

/// Compose the effective archive config. CLI overrides win, then per-DB
/// registry block, then compiled-in defaults. Each field resolves
/// independently — e.g. a CLI segment override doesn't reset the per-DB
/// sidecar list.
///
/// Validates the resolved `segment_name` is non-empty and contains no
/// path separators (we use it as a literal path component). Validates
/// `sidecar_exts` are non-empty and dot-prefixed. Depth has no upper
/// bound — extreme values just degrade to "deeper anchor than the file
/// has segments," which `archive_path_for` handles by falling back to
/// the depth-0 case (A3).
pub fn resolve_config(
    per_db: Option<&RejectArchiveOverrides>,
    cli_segment: Option<&str>,
    cli_depth: Option<u32>,
    cli_sidecar_exts: Option<&[String]>,
) -> Result<RejectArchiveConfig> {
    let defaults = RejectArchiveConfig::default();

    let segment_name = cli_segment
        .map(|s| s.to_string())
        .or_else(|| per_db.and_then(|o| o.segment_name.clone()))
        .unwrap_or(defaults.segment_name);
    validate_segment_name(&segment_name)?;

    let depth = cli_depth
        .or_else(|| per_db.and_then(|o| o.depth))
        .unwrap_or(defaults.depth);

    let sidecar_exts = cli_sidecar_exts
        .map(|s| s.to_vec())
        .or_else(|| per_db.and_then(|o| o.sidecar_exts.clone()))
        .unwrap_or(defaults.sidecar_exts);
    for ext in &sidecar_exts {
        validate_sidecar_ext(ext)?;
    }

    Ok(RejectArchiveConfig {
        segment_name,
        depth,
        sidecar_exts,
    })
}

fn validate_segment_name(s: &str) -> Result<()> {
    if s.is_empty() {
        return Err(anyhow::anyhow!(
            "reject_archive.segment_name cannot be empty"
        ));
    }
    if s.contains('/') || s.contains('\\') {
        return Err(anyhow::anyhow!(
            "reject_archive.segment_name '{}' contains a path separator; \
             it must be a single directory name",
            s
        ));
    }
    if s == "." || s == ".." {
        return Err(anyhow::anyhow!(
            "reject_archive.segment_name '{}' is a special directory name",
            s
        ));
    }
    Ok(())
}

/// Compute the archive destination path for a single rejected file.
///
/// Returns `None` if `source_path` doesn't lie underneath `image_dir`, in
/// which case the caller should fall back to a different `image_dir` or
/// skip the file. Returns `Some(path)` otherwise; the path is purely
/// computed — no I/O, no parent-directory creation — so this function is
/// trivial to unit-test.
///
/// The rule: walk the source path's segments relative to `image_dir` and
/// insert `segment_name` after `depth` segments. With `depth = 1` and
/// `segment_name = "REJECT"` (the defaults):
///
/// ```text
/// image_dir = /Volumes/Astro/Targets
/// source    = /Volumes/Astro/Targets/M31/2026-04-16/B/LIGHT/img.fits
///                                    └── depth-1 anchor
/// archive   = /Volumes/Astro/Targets/M31/REJECT/2026-04-16/B/LIGHT/img.fits
/// ```
///
/// Edge cases:
/// - File is shallower than `depth` (e.g. depth=1 but the file lives
///   directly under `image_dir`): falls back to
///   `<image_dir>/<segment>/<filename>`.
/// - File is `image_dir` itself (no relative path): returns `None`.
/// - `depth = 0`: equivalent to the shallow-fallback case for every file.
///
/// Validation of `segment_name` happens in `resolve_config`; this function
/// assumes the caller already passed a valid name. Path separators in
/// `segment_name` would produce a path that crosses out of `image_dir`,
/// which is exactly what the validator prevents.
pub fn archive_path_for(
    image_dir: &std::path::Path,
    source_path: &std::path::Path,
    depth: u32,
    segment_name: &str,
) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf};

    let relative = source_path.strip_prefix(image_dir).ok()?;

    // Only `Normal` segments count for depth math. A relative path stripped
    // from an absolute prefix typically yields all-Normal components, but
    // be defensive about `..` / `.` that could appear in pathological
    // inputs.
    let segments: Vec<&std::ffi::OsStr> = relative
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            _ => None,
        })
        .collect();

    if segments.is_empty() {
        // source_path == image_dir; not a file we can archive.
        return None;
    }

    let depth = depth as usize;
    let mut archive = PathBuf::from(image_dir);

    if depth == 0 || segments.len() <= depth {
        // Either explicitly "drop into a single REJECT bucket per image_dir"
        // or the file is too shallow to honor the requested depth — both
        // collapse to the same shape: <image_dir>/<segment>/<relative>.
        archive.push(segment_name);
        for seg in &segments {
            archive.push(seg);
        }
    } else {
        for seg in &segments[..depth] {
            archive.push(seg);
        }
        archive.push(segment_name);
        for seg in &segments[depth..] {
            archive.push(seg);
        }
    }

    Some(archive)
}

/// Compute the archive *root* directory for a rejected file: the path up to
/// and including the inserted `segment_name`. This is where the single
/// per-archive `.psf-guard-manifest.json` lives — one manifest per REJECT
/// tree, not one per leaf directory.
///
/// ```text
/// image_dir = /data
/// source    = /data/M31/2026-04-16/LIGHT/img.fits   (depth=1, segment=REJECT)
/// root      = /data/M31/REJECT
/// ```
///
/// Returns `None` under exactly the same conditions as
/// [`archive_path_for`] (source not under `image_dir`, or source == image_dir),
/// so callers can compute both and treat a `Some`/`None` from one as
/// authoritative for the other.
pub fn archive_root_for(
    image_dir: &std::path::Path,
    source_path: &std::path::Path,
    depth: u32,
    segment_name: &str,
) -> Option<std::path::PathBuf> {
    use std::path::{Component, PathBuf};

    let relative = source_path.strip_prefix(image_dir).ok()?;
    let segments: Vec<&std::ffi::OsStr> = relative
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s),
            _ => None,
        })
        .collect();

    if segments.is_empty() {
        return None;
    }

    let depth = depth as usize;
    let mut root = PathBuf::from(image_dir);
    if depth != 0 && segments.len() > depth {
        for seg in &segments[..depth] {
            root.push(seg);
        }
    }
    root.push(segment_name);
    Some(root)
}

/// Find sidecar files in the same directory as `primary` whose stem matches
/// the primary's and whose extension is one of `exts`. Extension comparison
/// is case-insensitive; entries in `exts` must start with a `.` (validated
/// upstream in `resolve_config`).
///
/// Returns absolute paths sorted lexicographically for deterministic
/// dry-run output and stable archive-record contents. Returns an empty
/// vec — never errors — if the directory can't be read; the move
/// orchestrator handles missing primaries earlier.
///
/// Calibration masters (`Bias_master.fits`, `Dark_*.fits`, etc.) have a
/// different stem and are therefore never selected, even if their
/// extension is in the list.
pub fn find_sidecars(primary: &std::path::Path, exts: &[String]) -> Vec<std::path::PathBuf> {
    let Some(parent) = primary.parent() else {
        return Vec::new();
    };
    let Some(stem) = primary.file_stem() else {
        return Vec::new();
    };
    let primary_filename = primary.file_name();

    // Normalize the configured extensions once for the membership check.
    let lc_exts: Vec<String> = exts
        .iter()
        .map(|e| e.trim_start_matches('.').to_ascii_lowercase())
        .collect();

    let entries = match std::fs::read_dir(parent) {
        Ok(e) => e,
        Err(_) => return Vec::new(),
    };

    let mut out: Vec<std::path::PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().map(|t| !t.is_file()).unwrap_or(true) {
            continue;
        }
        // Don't list the primary as its own sidecar.
        if primary_filename.is_some() && path.file_name() == primary_filename {
            continue;
        }
        if path.file_stem() != Some(stem) {
            continue;
        }
        let ext_lc = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        let Some(ext_lc) = ext_lc else { continue };
        if lc_exts.contains(&ext_lc) {
            out.push(path);
        }
    }
    out.sort();
    out
}

fn validate_sidecar_ext(ext: &str) -> Result<()> {
    if !ext.starts_with('.') {
        return Err(anyhow::anyhow!(
            "reject_archive.sidecar_exts entry '{}' must start with a dot \
             (e.g. \".json\")",
            ext
        ));
    }
    if crate::image_io::is_image_extension(ext) {
        return Err(anyhow::anyhow!(
            "reject_archive.sidecar_exts entry '{}' is an image container's extension. \
             PSF Guard catalogs those as frames with their own grade, so \
             archiving one as another frame's sidecar would move a file the \
             catalog still calls accepted",
            ext
        ));
    }
    if ext.len() < 2 {
        return Err(anyhow::anyhow!(
            "reject_archive.sidecar_exts entry '{}' is too short",
            ext
        ));
    }
    if ext.contains('/') || ext.contains('\\') {
        return Err(anyhow::anyhow!(
            "reject_archive.sidecar_exts entry '{}' contains a path separator",
            ext
        ));
    }
    Ok(())
}

/// `psf-guard`'s view of a single archived rejected image. One row per
/// `acquired_image_guid` (upstream's stable cross-tool join key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveRecord {
    pub acquired_image_guid: String,
    pub acquired_image_id: i64,
    /// Unix seconds (UTC) at which the move was committed to the DB.
    pub moved_at: i64,
    pub original_path: String,
    pub archive_path: String,
    /// Folder segment inserted between project and the rest of the path.
    /// Recorded so a future `restore-rejects` can rebuild the move plan
    /// even if the per-DB config changed since the move ran.
    pub segment_name: String,
    /// Depth at which `segment_name` was inserted. Same rationale.
    pub archive_depth: u32,
    /// Sidecar filenames (basename only, relative to the archive directory)
    /// that travelled alongside the primary. Serialized as a JSON array of
    /// strings in storage; deserialized eagerly here for ergonomics.
    pub sidecar_files: Vec<String>,
    /// Which registry slug owns this DB at the time of the move. Optional
    /// for forward-compatibility with non-multi-DB callers; in practice
    /// the v1 CLI always populates it.
    pub source_db_slug: Option<String>,
    /// Calibrated and registered copies of the light that moved with it,
    /// each into the archive mirror of its own folder. Empty for rows an
    /// older build wrote.
    pub copy_files: Vec<ArchivedCopy>,
}

/// One paired copy (see `crate::frame_derivatives`) that travelled with an
/// archived light. Stored as JSON in `psf_guard_archive.copy_files`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArchivedCopy {
    pub derivative_uuid: String,
    pub original_path: String,
    pub archive_path: String,
}

/// Create the archive table + index if they don't already exist.
///
/// Safe to call repeatedly — the statements are `IF NOT EXISTS`. Schema is
/// owned by psf-guard; no migrations from upstream Target Scheduler touch
/// it. See `docs/design/reject-archive.md` §4.4 for the rationale.
pub fn ensure_archive_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS psf_guard_archive (
            acquired_image_guid TEXT PRIMARY KEY,
            acquired_image_id   INTEGER NOT NULL,
            moved_at            INTEGER NOT NULL,
            original_path       TEXT NOT NULL,
            archive_path        TEXT NOT NULL,
            segment_name        TEXT NOT NULL,
            archive_depth       INTEGER NOT NULL,
            sidecar_files       TEXT NOT NULL DEFAULT '[]',
            source_db_slug      TEXT,
            copy_files          TEXT NOT NULL DEFAULT '[]'
        );
        CREATE INDEX IF NOT EXISTS idx_psf_guard_archive_image_id
            ON psf_guard_archive(acquired_image_id);
        "#,
    )
    .context("creating psf_guard_archive table")?;
    if !archive_has_copy_files(conn) {
        conn.execute(
            "ALTER TABLE psf_guard_archive ADD COLUMN copy_files TEXT NOT NULL DEFAULT '[]'",
            [],
        )
        .context("adding psf_guard_archive.copy_files")?;
    }
    Ok(())
}

/// Whether the archive table has the `copy_files` column. A table an older
/// build created lacks it until `ensure_archive_schema` adds it; reads
/// that run before then (a dry run) leave it out.
fn archive_has_copy_files(conn: &Connection) -> bool {
    conn.prepare("SELECT copy_files FROM psf_guard_archive LIMIT 0")
        .is_ok()
}

/// The archive columns a read selects, prefixed with `alias.` when given.
fn archive_columns(conn: &Connection, alias: &str) -> String {
    let mut columns: Vec<&str> = vec![
        "acquired_image_guid",
        "acquired_image_id",
        "moved_at",
        "original_path",
        "archive_path",
        "segment_name",
        "archive_depth",
        "sidecar_files",
        "source_db_slug",
    ];
    if archive_has_copy_files(conn) {
        columns.push("copy_files");
    }
    columns
        .iter()
        .map(|column| format!("{alias}{column}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether the `psf_guard_archive` table exists yet. Used by dry-run paths
/// that must not create it: a missing table simply means "nothing archived
/// yet," so callers treat every image as not-yet-archived.
pub fn archive_table_exists(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'psf_guard_archive'",
        [],
        |_| Ok(()),
    )
    .optional()
    .map(|o| o.is_some())
    .unwrap_or(false)
}

/// Refuse to operate against a Target Scheduler database that pre-dates the
/// `acquiredimage.guid` column (migration 22). Without `guid`, we have no
/// stable cross-export key to anchor archive rows against; falling back to
/// `Id` would silently desync after any TS DB export/reimport.
///
/// The error message is user-facing — keep it actionable.
pub fn require_target_scheduler_guid(conn: &Connection) -> Result<()> {
    let caps = SchemaCapabilities::detect(conn);
    if !caps.has_acquiredimage_guid {
        return Err(anyhow::anyhow!(
            "This Target Scheduler database is too old: it lacks the \
             `acquiredimage.guid` column (added in plugin schema v22) which \
             psf-guard's reject-archive feature uses to track moves across \
             DB exports/reimports.\n\nUpgrade by opening the database in a \
             recent N.I.N.A. + Target Scheduler version, or run earlier \
             psf-guard commands (`filter-rejected`) that don't need it."
        ));
    }
    Ok(())
}

/// Look up the archive record for an image by its TS guid. Returns
/// `Ok(None)` if the image was never archived by psf-guard.
pub fn get_archive_record_by_guid(conn: &Connection, guid: &str) -> Result<Option<ArchiveRecord>> {
    conn.query_row(
        &format!(
            "SELECT {} FROM psf_guard_archive WHERE acquired_image_guid = ?1",
            archive_columns(conn, "")
        ),
        params![guid],
        row_to_record,
    )
    .optional()
    .context("querying psf_guard_archive by guid")
}

/// Look up the archive record by the TS internal `acquiredimage.Id`. Slightly
/// less stable than guid (auto-increment IDs renumber on export/reimport)
/// but useful for in-process callers that already have the row id from a
/// query.
pub fn get_archive_record_by_image_id(
    conn: &Connection,
    image_id: i64,
) -> Result<Option<ArchiveRecord>> {
    conn.query_row(
        &format!(
            "SELECT {} FROM psf_guard_archive WHERE acquired_image_id = ?1",
            archive_columns(conn, "")
        ),
        params![image_id],
        row_to_record,
    )
    .optional()
    .context("querying psf_guard_archive by image_id")
}

/// Delete the archive record for a guid. Called by `restore-rejects` once a
/// file is back at (near) its original location.
pub fn delete_archive_record_by_guid(conn: &Connection, guid: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM psf_guard_archive WHERE acquired_image_guid = ?1",
        params![guid],
    )
    .with_context(|| format!("deleting psf_guard_archive row for guid {}", guid))?;
    Ok(())
}

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ArchiveRecord> {
    let sidecar_raw: String = row.get("sidecar_files")?;
    let sidecar_files = serde_json::from_str::<Vec<String>>(&sidecar_raw).unwrap_or_default();
    // Absent from the selection on a table an older build created.
    let copy_files = row
        .get::<_, String>("copy_files")
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<ArchivedCopy>>(&raw).ok())
        .unwrap_or_default();
    Ok(ArchiveRecord {
        acquired_image_guid: row.get("acquired_image_guid")?,
        acquired_image_id: row.get("acquired_image_id")?,
        moved_at: row.get("moved_at")?,
        original_path: row.get("original_path")?,
        archive_path: row.get("archive_path")?,
        segment_name: row.get("segment_name")?,
        archive_depth: row.get::<_, i64>("archive_depth")? as u32,
        sidecar_files,
        source_db_slug: row.get("source_db_slug")?,
        copy_files,
    })
}

// ── Orchestration ─────────────────────────────────────────────────────────────

/// Options bag for `move_rejects`. Mirrors the CLI flags + per-DB context
/// the handler in `cli_main.rs` collects.
#[derive(Debug, Clone)]
pub struct MoveRejectsOptions {
    pub config: RejectArchiveConfig,
    pub project_filter: Option<String>,
    pub target_filter: Option<String>,
    pub dry_run: bool,
    /// Registry slug for the DB being operated on. Stored in each archive
    /// row so cross-DB tooling can later identify which rig produced a move.
    pub source_db_slug: String,
    /// Verbose: print per-image "tried this path, then that path" trace.
    pub verbose: bool,
}

/// Summary counters returned from a `move_rejects` run. The CLI prints them
/// at the end; tests assert on them directly.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveRejectsSummary {
    pub planned: usize,
    pub archived: usize,
    pub already_archived: usize,
    /// Rows whose `psf_guard_archive` record exists but whose `archive_path`
    /// is no longer on disk. Surfaced for manual intervention rather than
    /// silently counted as `already_archived`.
    pub missing_archive: usize,
    pub not_found_on_disk: usize,
    pub errors: usize,
    /// Calibrated and registered copies moved with their lights (planned,
    /// in a dry run).
    pub copies_moved: usize,
    /// Recorded copies left in place: not found, outside every image
    /// directory, or with something already at their archive path.
    pub copies_left: usize,
}

/// A paired copy to move with its light.
#[derive(Debug, Clone)]
struct PlannedCopy {
    derivative_uuid: String,
    source: PathBuf,
    archive_path: PathBuf,
}

/// The recorded copies of a light, located through the image directory
/// trees, with where each goes: the archive mirror of its own folder, by the
/// same segment and depth rules as the light. A copy that cannot be placed
/// is reported and left where it is; it never stops the light's move. A
/// primary copy is the light's own file and moves as the light.
fn plan_copies(
    conn: &Connection,
    guid: &str,
    light_path: &Path,
    image_dirs: &[String],
    trees: &[Option<DirectoryTree>],
    config: &RejectArchiveConfig,
    summary: &mut MoveRejectsSummary,
) -> Vec<PlannedCopy> {
    let records = match crate::frame_derivatives::derivatives_for_light(conn, guid) {
        Ok(records) => records,
        Err(error) => {
            eprintln!("⚠️  Could not read the paired copies of guid={guid}: {error:#}");
            return Vec::new();
        }
    };
    let mut planned = Vec::new();
    for record in records.into_iter().filter(|record| !record.primary_source) {
        let candidates = trees
            .iter()
            .flatten()
            .filter_map(|tree| tree.find_file(&record.file_name))
            .flatten();
        let Some(source) = crate::frame_derivatives::resolve_record_path(&record, candidates)
        else {
            println!("       ! copy {} not found; left alone", record.file_name);
            summary.copies_left += 1;
            continue;
        };
        if source == light_path {
            continue;
        }
        let archive_path = image_dirs
            .iter()
            .filter(|dir| source.starts_with(dir))
            .find_map(|dir| {
                archive_path_for(Path::new(dir), &source, config.depth, &config.segment_name)
            });
        let Some(archive_path) = archive_path else {
            println!(
                "       ! copy {} is outside every image directory; left alone",
                source.display()
            );
            summary.copies_left += 1;
            continue;
        };
        if archive_path.exists() {
            println!(
                "       ! copy {} would overwrite {}; left alone",
                source.display(),
                archive_path.display()
            );
            summary.copies_left += 1;
            continue;
        }
        println!(
            "       + copy {} → {}",
            source.display(),
            archive_path.display()
        );
        planned.push(PlannedCopy {
            derivative_uuid: record.derivative_uuid,
            source,
            archive_path,
        });
    }
    planned
}

/// Run the move-rejects pipeline. Locates each rejected image on disk under
/// one of `image_dirs`, computes the archive path, moves the primary plus
/// any matching sidecars, then records the move both in the
/// `psf_guard_archive` table and in a per-archive-root JSON manifest.
///
/// Returns a summary of what happened. Does not panic on per-image errors —
/// it counts them in `summary.errors` and moves on, so a batch of 100 with
/// one bad row still archives the other 99.
///
/// The function assumes:
/// - `require_target_scheduler_guid(conn)` has passed (caller does).
/// - `options.config` is valid (resolved through `resolve_config`).
/// - For live runs, `ensure_archive_schema(conn)` has been called. In
///   `--dry-run` mode the table may not exist yet (we deliberately don't
///   create it); the prior-archive lookup is skipped in that case and every
///   image is treated as not-yet-archived for planning purposes.
pub fn move_rejects(
    conn: &Connection,
    image_dirs: &[String],
    options: &MoveRejectsOptions,
) -> Result<MoveRejectsSummary> {
    let db = Database::new(conn);
    let archive_table_known = archive_table_exists(conn);

    let images = db
        .query_images(
            Some(GradingStatus::Rejected),
            options.project_filter.as_deref(),
            options.target_filter.as_deref(),
            None,
        )
        .context("querying rejected images")?;

    let mut summary = MoveRejectsSummary {
        planned: images.len(),
        ..Default::default()
    };

    // Build a directory tree per image_dir. Each tree caches the first-hit
    // basename → absolute-path mapping that powers the fallback lookup when
    // the date-aware path heuristics miss. The vec is kept index-aligned with
    // `image_dirs` (a failed build becomes `None`) so `trees[dir_idx]` always
    // refers to the correct directory.
    let trees: Vec<Option<DirectoryTree>> = image_dirs
        .iter()
        .map(
            |dir| match DirectoryTree::build_multiple(&[std::path::Path::new(dir)]) {
                Ok(t) => Some(t),
                Err(e) => {
                    eprintln!(
                        "⚠️  Could not index image directory {} ({}); continuing without it",
                        dir, e
                    );
                    None
                }
            },
        )
        .collect();

    for (image, _project_name, target_name) in images {
        let Some(guid) = image.guid.as_deref() else {
            eprintln!(
                "⚠️  Skipping image id={} (rejected={}): no guid on row; \
                 cannot archive without a stable key. Upgrade the TS plugin \
                 to populate guid, or set the image to pending and re-grade.",
                image.id,
                image.reject_reason.as_deref().unwrap_or("")
            );
            summary.errors += 1;
            continue;
        };

        // Already archived? Skip (idempotent re-runs). If the recorded
        // archive_path has gone missing, surface it for manual intervention
        // rather than masking a broken archive as a clean skip.
        if archive_table_known && let Some(prior) = get_archive_record_by_guid(conn, guid)? {
            if std::path::Path::new(&prior.archive_path).exists() {
                if options.verbose {
                    println!("⏭️  {} already archived at {}", guid, prior.archive_path);
                }
                summary.already_archived += 1;
            } else {
                eprintln!(
                    "⚠️  Image id={} guid={} has a psf_guard_archive row pointing at \
                         {} but that file is missing. Leaving the DB row in place; \
                         resolve manually (restore from backup, or delete the row to \
                         re-archive).",
                    image.id, guid, prior.archive_path
                );
                summary.missing_archive += 1;
            }
            continue;
        }

        // Extract filename from the metadata JSON.
        let filename = match parse_filename_from_metadata(&image.metadata) {
            Some(name) => name,
            None => {
                eprintln!(
                    "⚠️  Image id={} (guid={}) has no FileName in metadata; skipping",
                    image.id, guid
                );
                summary.errors += 1;
                continue;
            }
        };

        // Locate on disk. Try each image_dir's get_possible_paths first,
        // then fall back to the directory tree.
        let mut located: Option<(String, PathBuf)> = None;
        let date_str = image
            .acquired_date
            .and_then(|d| chrono::DateTime::from_timestamp(d, 0))
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        for (dir_idx, dir) in image_dirs.iter().enumerate() {
            for candidate in get_possible_paths(dir, &date_str, &target_name, &filename) {
                if candidate.exists() {
                    located = Some((dir.clone(), candidate));
                    break;
                }
            }
            if located.is_none()
                && let Some(Some(tree)) = trees.get(dir_idx)
                && let Some(path) = tree.find_file_first(&filename)
                && path.exists()
            {
                located = Some((dir.clone(), path.clone()));
            }
            if located.is_some() {
                break;
            }
        }

        let Some((image_dir, source_path)) = located else {
            if options.verbose {
                eprintln!(
                    "⚠️  Not found on disk: id={} guid={} filename={}",
                    image.id, guid, filename
                );
            }
            summary.not_found_on_disk += 1;
            continue;
        };

        // Compute destination + the archive root that owns the manifest.
        let archive_path = match archive_path_for(
            Path::new(&image_dir),
            &source_path,
            options.config.depth,
            &options.config.segment_name,
        ) {
            Some(p) => p,
            None => {
                eprintln!(
                    "⚠️  Cannot compute archive path for {}: source not under image_dir {}",
                    source_path.display(),
                    image_dir
                );
                summary.errors += 1;
                continue;
            }
        };
        let archive_root = archive_root_for(
            Path::new(&image_dir),
            &source_path,
            options.config.depth,
            &options.config.segment_name,
        )
        .expect("archive_root_for succeeds whenever archive_path_for did");

        let sidecars = find_sidecars(&source_path, &options.config.sidecar_exts);

        // Print plan line whether dry-run or not (always; users want to see
        // what we did, not just what we will do).
        let kind = if options.dry_run { "PLAN" } else { "MOVE" };
        println!(
            "{}  {} → {}",
            kind,
            source_path.display(),
            archive_path.display()
        );
        for sc in &sidecars {
            println!("       + sidecar {}", sc.display());
        }
        let copies = plan_copies(
            conn,
            guid,
            &source_path,
            image_dirs,
            &trees,
            &options.config,
            &mut summary,
        );

        if options.dry_run {
            summary.copies_moved += copies.len();
            continue;
        }

        // Execute. Roll back any partial moves for this image if anything
        // mid-sequence fails.
        let ctx = MoveContext {
            guid,
            image_id: image.id,
            source_path: &source_path,
            archive_path: &archive_path,
            archive_root: &archive_root,
            sidecars: &sidecars,
            copies: &copies,
            config: &options.config,
            source_db_slug: &options.source_db_slug,
        };
        match execute_one_move(conn, &ctx) {
            Ok(moved_copies) => {
                summary.archived += 1;
                summary.copies_moved += moved_copies;
                summary.copies_left += copies.len() - moved_copies;
            }
            Err(e) => {
                eprintln!(
                    "❌ Failed to archive id={} guid={}: {:#}",
                    image.id, guid, e
                );
                summary.errors += 1;
            }
        }
    }

    Ok(summary)
}

pub(crate) fn parse_filename_from_metadata(metadata_json: &str) -> Option<String> {
    let v = serde_json::from_str::<serde_json::Value>(metadata_json).ok()?;
    let raw = v.get("FileName")?.as_str()?;
    // FileName values can be full paths from NINA; we only want the basename
    // (matches what `filter_rejected` does today).
    let basename = raw.split(&['\\', '/'][..]).next_back().unwrap_or(raw);
    Some(basename.to_string())
}

/// Per-image move context — kept as a struct rather than positional args so
/// `execute_one_move` and `append_to_manifest` stay below clippy's
/// too-many-arguments threshold and the call sites can't get fields mixed up.
struct MoveContext<'a> {
    guid: &'a str,
    image_id: i32,
    source_path: &'a Path,
    archive_path: &'a Path,
    /// Directory up to and including the inserted segment (e.g.
    /// `<image_dir>/<P>/REJECT`). The single per-archive manifest lives here,
    /// not in the leaf directory that holds the moved file.
    archive_root: &'a Path,
    sidecars: &'a [PathBuf],
    copies: &'a [PlannedCopy],
    config: &'a RejectArchiveConfig,
    source_db_slug: &'a str,
}

/// Move one light, its sidecars and its paired copies, and record the move.
/// Returns how many copies moved: a copy that fails to move is reported and
/// left in place, while a failure on the light or a sidecar rolls back
/// everything.
fn execute_one_move(conn: &Connection, ctx: &MoveContext<'_>) -> Result<usize> {
    let MoveContext {
        guid,
        image_id,
        source_path,
        archive_path,
        archive_root,
        sidecars,
        copies,
        config,
        source_db_slug,
    } = *ctx;
    let archive_parent = archive_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("archive_path has no parent: {:?}", archive_path))?;
    std::fs::create_dir_all(archive_parent)
        .with_context(|| format!("creating archive parent {}", archive_parent.display()))?;

    // Track what we moved so we can undo on later failure.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();

    // Move the primary first.
    std::fs::rename(source_path, archive_path).with_context(|| {
        format!(
            "renaming primary {} → {}",
            source_path.display(),
            archive_path.display()
        )
    })?;
    moved.push((source_path.to_path_buf(), archive_path.to_path_buf()));

    // Sidecars next. Each lands beside the primary in the archive dir.
    let mut sidecar_names: Vec<String> = Vec::with_capacity(sidecars.len());
    for src in sidecars {
        let Some(name) = src.file_name() else {
            // Shouldn't happen (we got these from a read_dir), but bail out.
            rollback(&moved);
            return Err(anyhow::anyhow!(
                "sidecar path has no filename: {}",
                src.display()
            ));
        };
        let dest = archive_parent.join(name);
        if let Err(e) = std::fs::rename(src, &dest) {
            rollback(&moved);
            return Err(anyhow::Error::new(e).context(format!(
                "renaming sidecar {} → {}",
                src.display(),
                dest.display()
            )));
        }
        sidecar_names.push(name.to_string_lossy().into_owned());
        moved.push((src.clone(), dest));
    }

    // Paired copies last, each into the archive of its own folder. A copy
    // that will not move stays where it is; the light still goes.
    let mut copy_files: Vec<ArchivedCopy> = Vec::with_capacity(copies.len());
    for copy in copies {
        let moved_copy = copy
            .archive_path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("archive path has no parent"))
            .and_then(|parent| Ok(std::fs::create_dir_all(parent)?))
            .and_then(|()| {
                if copy.archive_path.exists() {
                    anyhow::bail!("{} already exists", copy.archive_path.display());
                }
                Ok(std::fs::rename(&copy.source, &copy.archive_path)?)
            });
        match moved_copy {
            Ok(()) => {
                moved.push((copy.source.clone(), copy.archive_path.clone()));
                copy_files.push(ArchivedCopy {
                    derivative_uuid: copy.derivative_uuid.clone(),
                    original_path: copy.source.to_string_lossy().into_owned(),
                    archive_path: copy.archive_path.to_string_lossy().into_owned(),
                });
            }
            Err(error) => eprintln!(
                "⚠️  Left copy {} in place: {:#}",
                copy.source.display(),
                error
            ),
        }
    }

    // Record in the DB. If this insert fails (e.g. constraint violation),
    // also roll the moves back so the on-disk state matches the DB.
    let sidecar_json = serde_json::to_string(&sidecar_names).unwrap_or_else(|_| "[]".to_string());
    let copy_json = serde_json::to_string(&copy_files).unwrap_or_else(|_| "[]".to_string());
    let now = chrono::Utc::now().timestamp();
    if let Err(e) = conn.execute(
        "INSERT INTO psf_guard_archive
         (acquired_image_guid, acquired_image_id, moved_at,
          original_path, archive_path, segment_name, archive_depth,
          sidecar_files, source_db_slug, copy_files)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            guid,
            image_id,
            now,
            source_path.to_string_lossy().as_ref(),
            archive_path.to_string_lossy().as_ref(),
            &config.segment_name,
            config.archive_depth_as_i64(),
            sidecar_json,
            source_db_slug,
            copy_json,
        ],
    ) {
        rollback(&moved);
        return Err(anyhow::Error::new(e).context("inserting psf_guard_archive row"));
    }
    for copy in &copy_files {
        if let Err(error) = crate::frame_derivatives::set_source_tail(
            conn,
            &copy.derivative_uuid,
            Path::new(&copy.archive_path),
        ) {
            eprintln!(
                "⚠️  Moved copy {} but could not note it: {error:#}",
                copy.archive_path
            );
        }
    }

    // Single manifest at the archive root (best-effort; if it fails, we log
    // but don't roll back — the DB row is the authoritative source).
    let manifest_ctx = ManifestEntryInput {
        guid,
        image_id,
        moved_at: now,
        original_path: source_path,
        archive_path,
        sidecar_files: &sidecar_names,
        copy_files: &copy_files,
        config,
    };
    if let Err(e) = append_to_manifest(archive_root, &manifest_ctx) {
        eprintln!(
            "⚠️  Wrote DB row but could not append manifest at {}: {:#}",
            archive_root.display(),
            e
        );
    }

    Ok(copy_files.len())
}

fn rollback(moved: &[(PathBuf, PathBuf)]) {
    for (src, dest) in moved.iter().rev() {
        if let Err(e) = std::fs::rename(dest, src) {
            eprintln!(
                "❌ Rollback also failed: could not restore {} ← {}: {}",
                src.display(),
                dest.display(),
                e
            );
        }
    }
}

impl RejectArchiveConfig {
    fn archive_depth_as_i64(&self) -> i64 {
        self.depth as i64
    }
}

// ── Restore ────────────────────────────────────────────────────────────────

/// Options for `restore-rejects`. Mirrors the CLI flags.
#[derive(Debug, Clone, Default)]
pub struct RestoreRejectsOptions {
    /// Restore every archived row regardless of the image's current grade.
    /// When false (the default), only rows whose current `gradingStatus` is
    /// no longer `Rejected` are restored — i.e. files the user un-rejected in
    /// the UI (to Accepted *or* Pending).
    pub restore_all: bool,
    /// Restore only the row for this `acquiredimage.Id`. Implies "regardless
    /// of grade" for that one row (an explicit, targeted request).
    pub image_id_filter: Option<i64>,
    /// Restore only the row for this guid. Same "regardless of grade" rule.
    pub guid_filter: Option<String>,
    pub dry_run: bool,
    pub verbose: bool,
}

/// Summary counters for a `restore-rejects` run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreRejectsSummary {
    /// Rows considered (after the grade/id/guid filtering).
    pub planned: usize,
    pub restored: usize,
    /// Rows skipped because the image is still graded `Rejected` and no
    /// targeted filter / `--all` overrode that.
    pub skipped_still_rejected: usize,
    /// Rows whose `archive_path` is no longer on disk — can't restore.
    pub missing_archive: usize,
    /// Files restored next to (not over) an occupant via a `.restored`
    /// suffix. Counted in `restored` too; this is just a heads-up tally.
    pub restored_with_suffix: usize,
    pub errors: usize,
    /// Calibrated and registered copies brought back with their lights.
    pub copies_restored: usize,
}

/// One archive row joined with the image's current grade (None if no
/// `acquiredimage` row matches the stored guid — e.g. after a DB reimport).
struct RestoreCandidate {
    record: ArchiveRecord,
    current_grade: Option<i32>,
}

/// Run the restore pipeline. Reads `psf_guard_archive`, optionally filtered to
/// a single id/guid, and for each eligible row moves the archived primary
/// (plus its sidecars) back toward `original_path`, deletes the row, and
/// prunes now-empty archive directories.
///
/// Assumes `require_target_scheduler_guid(conn)` has passed. If the archive
/// table doesn't exist yet, there's nothing to restore — returns an empty
/// summary.
pub fn restore_rejects(
    conn: &Connection,
    options: &RestoreRejectsOptions,
) -> Result<RestoreRejectsSummary> {
    let mut summary = RestoreRejectsSummary::default();
    if !archive_table_exists(conn) {
        return Ok(summary);
    }

    let candidates = load_restore_candidates(conn, options)?;

    // A targeted id/guid request, or --all, restores regardless of grade.
    let targeted = options.image_id_filter.is_some() || options.guid_filter.is_some();
    let ignore_grade = options.restore_all || targeted;

    for cand in candidates {
        let eligible = ignore_grade || cand.current_grade != Some(GradingStatus::Rejected as i32);
        if !eligible {
            summary.skipped_still_rejected += 1;
            if options.verbose {
                println!(
                    "⏭️  {} still Rejected; leaving archived (use --all to override)",
                    cand.record.acquired_image_guid
                );
            }
            continue;
        }
        summary.planned += 1;

        let archive_path = PathBuf::from(&cand.record.archive_path);
        if !archive_path.exists() {
            eprintln!(
                "⚠️  Archived file missing for guid={}: {} — cannot restore. \
                 Leaving the DB row so the loss stays visible.",
                cand.record.acquired_image_guid, cand.record.archive_path
            );
            summary.missing_archive += 1;
            continue;
        }

        match restore_one(conn, &cand.record, options, &mut summary) {
            Ok(()) => summary.restored += 1,
            Err(e) => {
                eprintln!(
                    "❌ Failed to restore guid={}: {:#}",
                    cand.record.acquired_image_guid, e
                );
                summary.errors += 1;
            }
        }
    }

    Ok(summary)
}

fn load_restore_candidates(
    conn: &Connection,
    options: &RestoreRejectsOptions,
) -> Result<Vec<RestoreCandidate>> {
    // LEFT JOIN so rows survive even if no acquiredimage matches the guid
    // (current_grade becomes NULL); the default filter treats unknown grade
    // as "not confirmed un-rejected" and skips it unless --all/targeted.
    let mut sql = format!(
        "SELECT {}, ai.gradingStatus
         FROM psf_guard_archive a
         LEFT JOIN acquiredimage ai ON ai.guid = a.acquired_image_guid
         WHERE 1=1",
        archive_columns(conn, "a.")
    );
    let mut params: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(id) = options.image_id_filter {
        sql.push_str(" AND a.acquired_image_id = ?");
        params.push(Box::new(id));
    }
    if let Some(ref g) = options.guid_filter {
        sql.push_str(" AND a.acquired_image_guid = ?");
        params.push(Box::new(g.clone()));
    }
    sql.push_str(" ORDER BY a.moved_at ASC");

    let mut stmt = conn.prepare(&sql)?;
    let param_refs: Vec<&dyn rusqlite::ToSql> = params.iter().map(|p| p.as_ref()).collect();
    let rows = stmt
        .query_map(param_refs.as_slice(), |row| {
            let record = row_to_record(row)?;
            let current_grade: Option<i32> = row.get("gradingStatus")?;
            Ok(RestoreCandidate {
                record,
                current_grade,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Move one archived file (and sidecars) back toward its original location.
/// Never overwrites: if the original path is occupied by a different file,
/// the restored file lands beside it with a `.restored[.N]` suffix. Deletes
/// the DB row on success and prunes emptied archive directories.
fn restore_one(
    conn: &Connection,
    record: &ArchiveRecord,
    options: &RestoreRejectsOptions,
    summary: &mut RestoreRejectsSummary,
) -> Result<()> {
    let archive_path = PathBuf::from(&record.archive_path);
    let archive_dir = archive_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("archive_path has no parent: {}", record.archive_path))?
        .to_path_buf();
    let original_path = PathBuf::from(&record.original_path);
    let original_dir = original_path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("original_path has no parent: {}", record.original_path))?
        .to_path_buf();

    // Plan the primary destination (collision-safe).
    let primary_dest = unique_restore_dest(&original_path);
    let suffixed = primary_dest != original_path;

    // Plan sidecar destinations: each sidecar moves from the archive dir back
    // to the original dir, also collision-safe and independently uniquified.
    let mut plan: Vec<(PathBuf, PathBuf)> = vec![(archive_path.clone(), primary_dest.clone())];
    for name in &record.sidecar_files {
        let src = archive_dir.join(name);
        if !src.exists() {
            eprintln!(
                "⚠️  Sidecar {} missing in archive for guid={}; skipping it",
                src.display(),
                record.acquired_image_guid
            );
            continue;
        }
        let desired = original_dir.join(name);
        plan.push((src, unique_restore_dest(&desired)));
    }
    // Paired copies return to their own folders; `plan` keeps the light and
    // sidecars first, so these follow it.
    let mut copies: Vec<(&ArchivedCopy, PathBuf)> = Vec::new();
    for copy in &record.copy_files {
        let src = PathBuf::from(&copy.archive_path);
        if !src.exists() {
            eprintln!(
                "⚠️  Copy {} missing in archive for guid={}; skipping it",
                src.display(),
                record.acquired_image_guid
            );
            continue;
        }
        let dest = unique_restore_dest(Path::new(&copy.original_path));
        plan.push((src, dest.clone()));
        copies.push((copy, dest));
    }

    let kind = if options.dry_run { "PLAN" } else { "RESTORE" };
    for (src, dest) in &plan {
        println!("{}  {} → {}", kind, src.display(), dest.display());
    }
    if suffixed {
        summary.restored_with_suffix += 1;
        if options.verbose {
            println!(
                "       (original {} occupied; restored beside it)",
                original_path.display()
            );
        }
    }

    if options.dry_run {
        return Ok(());
    }

    std::fs::create_dir_all(&original_dir)
        .with_context(|| format!("creating original dir {}", original_dir.display()))?;
    for (_, dest) in &copies {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("creating original dir {}", parent.display()))?;
        }
    }

    // Move everything, tracking for rollback.
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (src, dest) in &plan {
        if let Err(e) = std::fs::rename(src, dest) {
            rollback(&moved);
            return Err(anyhow::Error::new(e).context(format!(
                "restoring {} → {}",
                src.display(),
                dest.display()
            )));
        }
        moved.push((src.clone(), dest.clone()));
    }

    // Delete the DB row. If this fails, roll the files back so on-disk state
    // matches the still-present DB row.
    if let Err(e) = delete_archive_record_by_guid(conn, &record.acquired_image_guid) {
        rollback(&moved);
        return Err(e.context("deleting archive row after restore"));
    }

    for (copy, dest) in &copies {
        if let Err(error) =
            crate::frame_derivatives::set_source_tail(conn, &copy.derivative_uuid, dest)
        {
            eprintln!(
                "⚠️  Restored copy {} but could not note it: {error:#}",
                dest.display()
            );
        }
        if let Some(parent) = Path::new(&copy.archive_path).parent() {
            prune_empty_dirs(parent, &record.segment_name);
        }
    }
    summary.copies_restored += copies.len();

    prune_empty_dirs(&archive_dir, &record.segment_name);
    Ok(())
}

/// Return `desired` if nothing is there, otherwise a sibling path with
/// `.restored` (then `.restored.1`, `.restored.2`, …) inserted before the
/// extension. Guarantees the returned path does not currently exist, so a
/// rename into it never overwrites.
pub(crate) fn unique_restore_dest(desired: &Path) -> PathBuf {
    if !desired.exists() {
        return desired.to_path_buf();
    }
    let dir = desired.parent().unwrap_or_else(|| Path::new("."));
    let stem = desired
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = desired
        .extension()
        .map(|e| e.to_string_lossy().into_owned());
    for n in 0u32.. {
        let base = if n == 0 {
            format!("{}.restored", stem)
        } else {
            format!("{}.restored.{}", stem, n)
        };
        let name = match &ext {
            Some(e) => format!("{}.{}", base, e),
            None => base,
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!("u32 range exhausted finding a free restore path")
}

/// Remove `archive_dir` and any parent directories up to (and including) the
/// inserted `segment_name` directory, stopping at the first non-empty one.
/// A directory containing only the manifest is considered non-empty so the
/// recovery breadcrumb survives. Best-effort: errors are ignored.
pub(crate) fn prune_empty_dirs(archive_dir: &Path, segment_name: &str) {
    let mut dir = archive_dir.to_path_buf();
    loop {
        if dir_is_empty(&dir) {
            if std::fs::remove_dir(&dir).is_err() {
                return;
            }
        } else {
            return;
        }
        // Stop after we've removed the segment directory itself.
        let was_segment = dir.file_name().map(|n| n == segment_name).unwrap_or(false);
        match dir.parent() {
            Some(p) if !was_segment => dir = p.to_path_buf(),
            _ => return,
        }
    }
}

fn dir_is_empty(dir: &Path) -> bool {
    match std::fs::read_dir(dir) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => false,
    }
}

// ── Manifest helper ──────────────────────────────────────────────────────────

#[derive(Debug, serde::Serialize, serde::Deserialize, Default)]
struct ManifestFile {
    #[serde(default = "manifest_version_default")]
    version: u32,
    #[serde(default)]
    moves: Vec<ManifestEntry>,
}

fn manifest_version_default() -> u32 {
    1
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct ManifestEntry {
    guid: String,
    image_id: i32,
    moved_at: i64,
    original_path: String,
    archive_path: String,
    sidecar_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    copy_files: Vec<ArchivedCopy>,
    segment_name: String,
    archive_depth: u32,
}

struct ManifestEntryInput<'a> {
    guid: &'a str,
    image_id: i32,
    moved_at: i64,
    original_path: &'a Path,
    archive_path: &'a Path,
    sidecar_files: &'a [String],
    copy_files: &'a [ArchivedCopy],
    config: &'a RejectArchiveConfig,
}

/// Atomically append one entry to the manifest at the archive root. Reads
/// the existing file (if any), appends, writes to `.tmp`, then renames.
fn append_to_manifest(archive_root: &Path, entry: &ManifestEntryInput<'_>) -> Result<()> {
    let ManifestEntryInput {
        guid,
        image_id,
        moved_at,
        original_path,
        archive_path,
        sidecar_files,
        copy_files,
        config,
    } = *entry;

    let manifest_path = archive_root.join(".psf-guard-manifest.json");
    let mut manifest: ManifestFile = if manifest_path.exists() {
        let body = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("reading {}", manifest_path.display()))?;
        serde_json::from_str(&body).unwrap_or_default()
    } else {
        ManifestFile {
            version: 1,
            moves: Vec::new(),
        }
    };
    manifest.moves.push(ManifestEntry {
        guid: guid.to_string(),
        image_id,
        moved_at,
        original_path: original_path.to_string_lossy().into_owned(),
        archive_path: archive_path.to_string_lossy().into_owned(),
        sidecar_files: sidecar_files.to_vec(),
        copy_files: copy_files.to_vec(),
        segment_name: config.segment_name.clone(),
        archive_depth: config.depth,
    });

    let tmp = manifest_path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(&manifest).context("serializing manifest")?;
    std::fs::write(&tmp, body).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &manifest_path).context("renaming manifest tmp into place")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_with_acquiredimage(guid: bool) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        let guid_col = if guid { ", guid TEXT" } else { "" };
        conn.execute_batch(&format!(
            "CREATE TABLE acquiredimage (
                Id INTEGER PRIMARY KEY,
                projectId INTEGER NOT NULL,
                targetId INTEGER NOT NULL,
                gradingStatus INTEGER NOT NULL DEFAULT 0,
                metadata TEXT NOT NULL DEFAULT '{{}}'{guid_col}
            );",
        ))
        .unwrap();
        conn
    }

    #[test]
    fn ensure_archive_schema_is_idempotent_and_creates_index() {
        let conn = open_with_acquiredimage(true);
        // Call twice; second call must not error.
        ensure_archive_schema(&conn).unwrap();
        ensure_archive_schema(&conn).unwrap();

        // Table exists.
        let table_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type='table' AND name='psf_guard_archive'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(table_count, 1);

        // Index exists.
        let idx_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master \
                 WHERE type='index' AND name='idx_psf_guard_archive_image_id'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(idx_count, 1);
    }

    #[test]
    fn an_archive_table_from_an_older_build_reads_and_gains_copy_files() {
        let conn = open_with_acquiredimage(true);
        conn.execute_batch(
            "CREATE TABLE psf_guard_archive (
                acquired_image_guid TEXT PRIMARY KEY,
                acquired_image_id   INTEGER NOT NULL,
                moved_at            INTEGER NOT NULL,
                original_path       TEXT NOT NULL,
                archive_path        TEXT NOT NULL,
                segment_name        TEXT NOT NULL,
                archive_depth       INTEGER NOT NULL,
                sidecar_files       TEXT NOT NULL DEFAULT '[]',
                source_db_slug      TEXT
            );
            INSERT INTO psf_guard_archive VALUES
                ('g', 1, 0, '/a/x.fits', '/a/REJECT/x.fits', 'REJECT', 1, '[]', NULL);",
        )
        .unwrap();
        // A dry run reads before any schema change.
        let old = get_archive_record_by_guid(&conn, "g").unwrap().unwrap();
        assert!(old.copy_files.is_empty());
        ensure_archive_schema(&conn).unwrap();
        ensure_archive_schema(&conn).unwrap();
        assert!(archive_has_copy_files(&conn));
        let upgraded = get_archive_record_by_guid(&conn, "g").unwrap().unwrap();
        assert_eq!(upgraded, old);
    }

    #[test]
    fn require_target_scheduler_guid_errors_without_column() {
        let conn = open_with_acquiredimage(false);
        let err = require_target_scheduler_guid(&conn).unwrap_err();
        let msg = format!("{err}");
        // Both keywords appear in the message so users grepping logs can find it.
        assert!(msg.contains("guid"), "msg should mention guid: {msg}");
        assert!(
            msg.contains("v22") || msg.contains("22"),
            "msg should mention schema version: {msg}"
        );
    }

    #[test]
    fn require_target_scheduler_guid_passes_with_column() {
        let conn = open_with_acquiredimage(true);
        require_target_scheduler_guid(&conn).unwrap();
    }

    #[test]
    fn lookup_returns_none_when_no_row() {
        let conn = open_with_acquiredimage(true);
        ensure_archive_schema(&conn).unwrap();
        assert!(get_archive_record_by_guid(&conn, "nope").unwrap().is_none());
        assert!(get_archive_record_by_image_id(&conn, 999)
            .unwrap()
            .is_none());
    }

    #[test]
    fn lookup_returns_record_after_insert() {
        let conn = open_with_acquiredimage(true);
        ensure_archive_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO psf_guard_archive
             (acquired_image_guid, acquired_image_id, moved_at,
              original_path, archive_path, segment_name, archive_depth,
              sidecar_files, source_db_slug)
             VALUES ('abc', 42, 1700000000,
                     '/src/img.fits', '/src/REJECT/img.fits',
                     'REJECT', 1, '[\"img.json\"]', 'imaging-rig')",
            [],
        )
        .unwrap();

        let by_guid = get_archive_record_by_guid(&conn, "abc").unwrap().unwrap();
        assert_eq!(by_guid.acquired_image_id, 42);
        assert_eq!(by_guid.moved_at, 1700000000);
        assert_eq!(by_guid.original_path, "/src/img.fits");
        assert_eq!(by_guid.archive_path, "/src/REJECT/img.fits");
        assert_eq!(by_guid.segment_name, "REJECT");
        assert_eq!(by_guid.archive_depth, 1);
        assert_eq!(by_guid.sidecar_files, vec!["img.json"]);
        assert_eq!(by_guid.source_db_slug.as_deref(), Some("imaging-rig"));

        let by_id = get_archive_record_by_image_id(&conn, 42).unwrap().unwrap();
        assert_eq!(by_id, by_guid);
    }

    #[test]
    fn resolve_config_uses_defaults_when_nothing_overrides() {
        let cfg = resolve_config(None, None, None, None).unwrap();
        assert_eq!(cfg.segment_name, "REJECT");
        assert_eq!(cfg.depth, 1);
        assert_eq!(cfg.sidecar_exts, vec![".json", ".txt"]);
    }

    #[test]
    fn resolve_config_per_db_overrides_defaults() {
        let per_db = RejectArchiveOverrides {
            segment_name: Some("BAD".into()),
            depth: Some(2),
            sidecar_exts: Some(vec![".wcs".into()]),
        };
        let cfg = resolve_config(Some(&per_db), None, None, None).unwrap();
        assert_eq!(cfg.segment_name, "BAD");
        assert_eq!(cfg.depth, 2);
        assert_eq!(cfg.sidecar_exts, vec![".wcs"]);
    }

    #[test]
    fn resolve_config_cli_wins_over_per_db_per_field() {
        // CLI provides segment only; depth + sidecars fall through to per-DB.
        let per_db = RejectArchiveOverrides {
            segment_name: Some("BAD".into()),
            depth: Some(2),
            sidecar_exts: Some(vec![".wcs".into()]),
        };
        let cli_exts: Option<&[String]> = None;
        let cfg = resolve_config(Some(&per_db), Some("KEPT-AWAY"), None, cli_exts).unwrap();
        assert_eq!(cfg.segment_name, "KEPT-AWAY", "CLI segment wins");
        assert_eq!(
            cfg.depth, 2,
            "per-DB depth wins when CLI doesn't supply one"
        );
        assert_eq!(
            cfg.sidecar_exts,
            vec![".wcs"],
            "per-DB exts win when CLI doesn't supply"
        );
    }

    #[test]
    fn resolve_config_rejects_invalid_segment() {
        for bad in ["", "has/slash", "has\\backslash", ".", ".."] {
            let err = resolve_config(None, Some(bad), None, None).unwrap_err();
            let msg = format!("{err}");
            assert!(
                msg.contains("segment_name"),
                "error for {:?} should name the field: {msg}",
                bad
            );
        }
    }

    #[test]
    fn resolve_config_rejects_invalid_sidecar_exts() {
        let bad_exts: Vec<String> = vec!["json".into()]; // missing dot
        let err = resolve_config(None, None, None, Some(&bad_exts)).unwrap_err();
        assert!(format!("{err}").contains("sidecar_exts"));
    }

    /// A frame has its own grade, so it must never be archived as another
    /// frame's companion.
    #[test]
    fn resolve_config_refuses_a_frame_container_as_a_sidecar() {
        for bad in [".xisf", ".XISF", ".fits", ".fit", ".fts"] {
            let exts: Vec<String> = vec![bad.into()];
            let err = resolve_config(None, None, None, Some(&exts)).unwrap_err();
            let message = format!("{err}");
            assert!(
                message.contains("image container"),
                "error for {bad:?} should explain why: {message}"
            );
        }
    }

    fn p(s: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(s)
    }

    #[test]
    fn archive_path_for_inserts_at_depth_1_by_default() {
        let archive = archive_path_for(
            &p("/Volumes/Astro/Targets"),
            &p("/Volumes/Astro/Targets/M31/2026-04-16/B/LIGHT/img.fits"),
            1,
            "REJECT",
        )
        .unwrap();
        assert_eq!(
            archive,
            p("/Volumes/Astro/Targets/M31/REJECT/2026-04-16/B/LIGHT/img.fits")
        );
    }

    #[test]
    fn archive_path_for_handles_depth_2() {
        let archive = archive_path_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/LIGHT/img.fits"),
            2,
            "REJECT",
        )
        .unwrap();
        assert_eq!(archive, p("/data/M31/2026-04-16/REJECT/LIGHT/img.fits"));
    }

    #[test]
    fn archive_path_for_treats_project_plus_file_as_in_tree() {
        // segments = ["M31", "img.fits"], depth = 1 → head=[M31], tail=[img.fits].
        // REJECT lands inside the project, NOT above it — keeps per-project
        // discoverability ("everything under M31 belongs to M31, including
        // its rejects").
        let archive = archive_path_for(&p("/data"), &p("/data/M31/img.fits"), 1, "REJECT").unwrap();
        assert_eq!(archive, p("/data/M31/REJECT/img.fits"));
    }

    #[test]
    fn archive_path_for_falls_back_when_file_is_at_image_dir_root() {
        // Only one segment under image_dir (just the file); depth=1 needs
        // depth+1=2 segments → fallback to image_dir/segment/file.
        let archive = archive_path_for(&p("/data"), &p("/data/img.fits"), 1, "REJECT").unwrap();
        assert_eq!(archive, p("/data/REJECT/img.fits"));
    }

    #[test]
    fn archive_path_for_falls_back_when_depth_exceeds_available_segments() {
        // Three segments under image_dir; depth=3 needs depth+1=4 → fallback.
        let archive = archive_path_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/img.fits"),
            3,
            "REJECT",
        )
        .unwrap();
        assert_eq!(archive, p("/data/REJECT/M31/2026-04-16/img.fits"));
    }

    #[test]
    fn archive_path_for_depth_zero_drops_into_single_bucket() {
        let archive = archive_path_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/LIGHT/img.fits"),
            0,
            "REJECT",
        )
        .unwrap();
        assert_eq!(archive, p("/data/REJECT/M31/2026-04-16/LIGHT/img.fits"));
    }

    #[test]
    fn archive_path_for_returns_none_when_source_outside_image_dir() {
        let archive = archive_path_for(&p("/data"), &p("/other/M31/img.fits"), 1, "REJECT");
        assert!(archive.is_none());
    }

    #[test]
    fn archive_path_for_returns_none_when_source_is_image_dir_itself() {
        let archive = archive_path_for(&p("/data"), &p("/data"), 1, "REJECT");
        assert!(archive.is_none());
    }

    #[test]
    fn archive_path_for_honors_custom_segment_name() {
        let archive = archive_path_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/LIGHT/img.fits"),
            1,
            "PSF-Guard-Rejects",
        )
        .unwrap();
        assert_eq!(
            archive,
            p("/data/M31/PSF-Guard-Rejects/2026-04-16/LIGHT/img.fits")
        );
    }

    #[test]
    fn archive_root_for_is_path_up_to_segment() {
        let root = archive_root_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/LIGHT/img.fits"),
            1,
            "REJECT",
        )
        .unwrap();
        assert_eq!(root, p("/data/M31/REJECT"));
    }

    #[test]
    fn archive_root_for_depth_zero_and_shallow_collapse_to_top() {
        // depth 0: single bucket directly under image_dir.
        let root = archive_root_for(
            &p("/data"),
            &p("/data/M31/2026-04-16/LIGHT/img.fits"),
            0,
            "REJECT",
        )
        .unwrap();
        assert_eq!(root, p("/data/REJECT"));
        // shallow fallback (file directly under image_dir) also lands at top.
        let root2 = archive_root_for(&p("/data"), &p("/data/img.fits"), 1, "REJECT").unwrap();
        assert_eq!(root2, p("/data/REJECT"));
    }

    #[test]
    fn archive_root_for_matches_archive_path_prefix() {
        // The archive root must be a prefix of the computed archive path so
        // the manifest sits above every leaf move in its tree.
        let img = p("/data/M31/2026-04-16/LIGHT/img.fits");
        let path = archive_path_for(&p("/data"), &img, 1, "REJECT").unwrap();
        let root = archive_root_for(&p("/data"), &img, 1, "REJECT").unwrap();
        assert!(
            path.starts_with(&root),
            "{path:?} should start with {root:?}"
        );
    }

    #[test]
    fn archive_root_for_returns_none_outside_image_dir() {
        assert!(archive_root_for(&p("/data"), &p("/other/img.fits"), 1, "REJECT").is_none());
    }

    #[test]
    fn unique_restore_dest_returns_input_when_free() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("img_0028.fits");
        assert_eq!(unique_restore_dest(&target), target);
    }

    #[test]
    fn unique_restore_dest_inserts_suffix_on_collision() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("img_0028.fits");
        std::fs::write(&target, b"occupied").unwrap();
        let alt = unique_restore_dest(&target);
        assert_eq!(alt, dir.path().join("img_0028.restored.fits"));

        // Occupy the .restored slot too → numeric bump.
        std::fs::write(&alt, b"also occupied").unwrap();
        let alt2 = unique_restore_dest(&target);
        assert_eq!(alt2, dir.path().join("img_0028.restored.1.fits"));
    }

    #[test]
    fn unique_restore_dest_handles_extensionless_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("README");
        std::fs::write(&target, b"x").unwrap();
        assert_eq!(
            unique_restore_dest(&target),
            dir.path().join("README.restored")
        );
    }

    #[test]
    fn archive_path_for_handles_relative_paths_when_consistent() {
        // Both paths relative — practical for tests that work inside a
        // tempdir without needing absolute paths.
        let archive = archive_path_for(
            &p("targets"),
            &p("targets/M31/2026-04-16/LIGHT/img.fits"),
            1,
            "REJECT",
        )
        .unwrap();
        assert_eq!(archive, p("targets/M31/REJECT/2026-04-16/LIGHT/img.fits"));
    }

    #[test]
    fn find_sidecars_picks_same_stem_only() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("img_0028.fits");
        fs::write(&primary, b"").unwrap();

        // Sidecars (should be picked up):
        fs::write(dir.path().join("img_0028.txt"), b"").unwrap();
        fs::write(dir.path().join("img_0028.json"), b"").unwrap();
        fs::write(dir.path().join("img_0028.wcs"), b"").unwrap();

        // Same stem but extension not in the list:
        fs::write(dir.path().join("img_0028.log"), b"").unwrap();

        // Different stem — typical calibration-master shape:
        fs::write(dir.path().join("Bias_master.fits"), b"").unwrap();
        fs::write(dir.path().join("Dark_60s.txt"), b"").unwrap();

        // Subdirectory should not be descended into:
        let sub = dir.path().join("nested");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("img_0028.txt"), b"").unwrap();

        let exts: Vec<String> = [".json", ".txt", ".wcs"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let found = find_sidecars(&primary, &exts);

        let expected = vec![
            dir.path().join("img_0028.json"),
            dir.path().join("img_0028.txt"),
            dir.path().join("img_0028.wcs"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn find_sidecars_extension_match_is_case_insensitive() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("img.fits");
        fs::write(&primary, b"").unwrap();
        fs::write(dir.path().join("img.TXT"), b"").unwrap();
        fs::write(dir.path().join("img.Json"), b"").unwrap();

        let exts: Vec<String> = [".txt", ".json"].iter().map(|s| s.to_string()).collect();
        let mut found = find_sidecars(&primary, &exts);
        found.sort();
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|p| p.file_name().unwrap() == "img.TXT"));
        assert!(found.iter().any(|p| p.file_name().unwrap() == "img.Json"));
    }

    #[test]
    fn find_sidecars_returns_empty_when_parent_missing() {
        let found = find_sidecars(
            std::path::Path::new("/no/such/dir/img.fits"),
            &[".txt".to_string()],
        );
        assert!(found.is_empty());
    }

    #[test]
    fn find_sidecars_excludes_the_primary_itself() {
        // `validate_sidecar_ext` refuses a frame container, so this list
        // cannot come from config. Kept as a second line of defence: even
        // then the primary must not be returned as its own sidecar.
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("img.fits");
        fs::write(&primary, b"").unwrap();

        let exts = vec![".fits".to_string()];
        let found = find_sidecars(&primary, &exts);
        assert!(found.is_empty());
    }

    #[test]
    fn corrupt_sidecar_json_falls_back_to_empty() {
        let conn = open_with_acquiredimage(true);
        ensure_archive_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO psf_guard_archive
             (acquired_image_guid, acquired_image_id, moved_at,
              original_path, archive_path, segment_name, archive_depth,
              sidecar_files)
             VALUES ('x', 1, 0, '/o', '/a', 'REJECT', 1, 'not-json')",
            [],
        )
        .unwrap();
        let r = get_archive_record_by_guid(&conn, "x").unwrap().unwrap();
        assert!(r.sidecar_files.is_empty());
    }
}
