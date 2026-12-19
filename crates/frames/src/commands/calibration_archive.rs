//! Calibration frames in the reject archive: the files of frames kept out
//! by hand move out of the folders other tools load in bulk, and come back
//! on request.
//!
//! The folder rules are the reject archive's
//! ([`reject_archive::archive_path_for`], its segment, depth and sidecars).
//! Each move is recorded in `psf_guard_calibration_archive`, and the
//! frame's record follows its file: its path and fingerprint change with
//! the move, so its grade, its choice and its measurement stay with it and
//! a rescan finds the frame it already knows. See
//! `docs/design/reject-archive.md`.

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Component, Path, PathBuf};

use super::reject_archive::{self, RejectArchiveConfig};

const TABLE_SQL: &str = "
    CREATE TABLE IF NOT EXISTS psf_guard_calibration_archive (
        frame_uuid     TEXT PRIMARY KEY,
        moved_at       INTEGER NOT NULL,
        original_path  TEXT NOT NULL,
        archive_path   TEXT NOT NULL,
        segment_name   TEXT NOT NULL,
        sidecar_files  TEXT NOT NULL DEFAULT '[]',
        source_db_slug TEXT
    );";

/// Create the table that records moves, when it is missing.
pub fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(TABLE_SQL)
        .context("creating psf_guard_calibration_archive")
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .optional()
    .ok()
    .flatten()
    .is_some()
}

/// What a move run is asked to do.
#[derive(Debug, Clone)]
pub struct MoveOptions {
    pub config: RejectArchiveConfig,
    pub dry_run: bool,
    /// The registry slug of the database, stored with each move.
    pub source_db_slug: String,
    pub verbose: bool,
}

/// What a move run did, or would do in a dry run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveSummary {
    /// Frames whose files move (or would move, in a dry run).
    pub planned: usize,
    pub archived: usize,
    /// Frames whose files are in an archive folder already.
    pub already_archived: usize,
    pub not_found_on_disk: usize,
    /// Files outside every image folder of the database, left alone.
    pub outside_folders: usize,
    /// Files whose archive path, or a sidecar's, is taken: never
    /// overwritten.
    pub occupied: usize,
    pub errors: usize,
}

struct KeptOut {
    frame_uuid: String,
    source_path: String,
}

fn kept_out_by_hand(conn: &Connection) -> Result<Vec<KeptOut>> {
    if !table_exists(conn, "psf_guard_calibration_frame")
        || !table_exists(conn, "psf_guard_calibration_frame_quality")
    {
        return Ok(Vec::new());
    }
    let mut statement = conn.prepare(
        "SELECT f.frame_uuid, f.source_path
         FROM psf_guard_calibration_frame f
         JOIN psf_guard_calibration_frame_quality q ON q.frame_uuid = f.frame_uuid
         WHERE q.override_choice = 'exclude' AND f.is_master = 0
         ORDER BY f.source_path",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(KeptOut {
            frame_uuid: row.get(0)?,
            source_path: row.get(1)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn archived(conn: &Connection, frame_uuid: &str) -> Result<bool> {
    if !table_exists(conn, "psf_guard_calibration_archive") {
        return Ok(false);
    }
    Ok(conn
        .query_row(
            "SELECT 1 FROM psf_guard_calibration_archive WHERE frame_uuid = ?1",
            [frame_uuid],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// The image folder holding `source`, the deepest when folders nest.
fn holding_root<'a>(roots: &'a [PathBuf], source: &Path) -> Option<&'a PathBuf> {
    roots
        .iter()
        .filter(|root| source.starts_with(root))
        .max_by_key(|root| root.components().count())
}

/// Move the files of every raw calibration frame kept out by hand into the
/// reject archive of the image folder that holds it, with their sidecars.
/// Nothing is overwritten, and a file outside every image folder stays
/// where it is. A dry run prints the plan and writes nothing.
pub fn move_kept_out(
    conn: &Connection,
    image_dirs: &[String],
    options: &MoveOptions,
) -> Result<MoveSummary> {
    let mut summary = MoveSummary::default();
    let roots: Vec<PathBuf> = image_dirs
        .iter()
        .filter_map(|dir| std::fs::canonicalize(dir).ok())
        .collect();
    let segment = options.config.segment_name.as_str();
    for frame in kept_out_by_hand(conn)? {
        if archived(conn, &frame.frame_uuid)? {
            summary.already_archived += 1;
            continue;
        }
        let Ok(source) = std::fs::canonicalize(&frame.source_path) else {
            println!("  ! missing   {}", frame.source_path);
            summary.not_found_on_disk += 1;
            continue;
        };
        let Some(root) = holding_root(&roots, &source) else {
            println!(
                "  ! outside the image folders, left alone: {}",
                source.display()
            );
            summary.outside_folders += 1;
            continue;
        };
        // A file already in an archive folder, moved by hand or by an
        // older run, stays where it is.
        let in_archive = source.strip_prefix(root).ok().is_some_and(|relative| {
            relative
                .components()
                .any(|part| part == Component::Normal(segment.as_ref()))
        });
        if in_archive {
            summary.already_archived += 1;
            continue;
        }
        let Some(destination) =
            reject_archive::archive_path_for(root, &source, options.config.depth, segment)
        else {
            summary.outside_folders += 1;
            continue;
        };
        let sidecars = reject_archive::find_sidecars(&source, &options.config.sidecar_exts);
        let Some(folder) = destination.parent().map(Path::to_path_buf) else {
            summary.errors += 1;
            continue;
        };
        let moves: Vec<(PathBuf, PathBuf)> =
            std::iter::once((source.clone(), destination.clone()))
                .chain(sidecars.iter().filter_map(|sidecar| {
                    Some((sidecar.clone(), folder.join(sidecar.file_name()?)))
                }))
                .collect();
        if moves.iter().any(|(_, to)| to.exists()) {
            println!("  ! taken, left alone: {}", destination.display());
            summary.occupied += 1;
            continue;
        }
        summary.planned += 1;
        println!("  {} → {}", source.display(), destination.display());
        if options.verbose {
            for (from, to) in moves.iter().skip(1) {
                println!("    + {} → {}", from.display(), to.display());
            }
        }
        if options.dry_run {
            continue;
        }
        match move_one(conn, &frame, &moves, segment, &options.source_db_slug) {
            Ok(()) => summary.archived += 1,
            Err(error) => {
                eprintln!("  ! {}: {error:#}", source.display());
                summary.errors += 1;
            }
        }
    }
    Ok(summary)
}

/// Rename each file, then record the move and give the frame's record its
/// new path. When the record cannot be written, the files go back.
fn move_one(
    conn: &Connection,
    frame: &KeptOut,
    moves: &[(PathBuf, PathBuf)],
    segment: &str,
    slug: &str,
) -> Result<()> {
    let (source, destination) = &moves[0];
    if let Some(folder) = destination.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (from, to) in moves {
        if let Err(error) = std::fs::rename(from, to) {
            put_back(&done);
            return Err(error).with_context(|| format!("moving {}", from.display()));
        }
        done.push((from.clone(), to.clone()));
    }
    let sidecars: Vec<String> = moves[1..]
        .iter()
        .filter_map(|(_, to)| Some(to.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let recorded = (|| -> Result<()> {
        let tx = conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO psf_guard_calibration_archive
                (frame_uuid, moved_at, original_path, archive_path, segment_name,
                 sidecar_files, source_db_slug)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                frame.frame_uuid,
                chrono::Utc::now().timestamp(),
                source.to_string_lossy(),
                destination.to_string_lossy(),
                segment,
                serde_json::to_string(&sidecars)?,
                slug,
            ],
        )?;
        follow_file(&tx, &frame.frame_uuid, destination)?;
        tx.commit()?;
        Ok(())
    })();
    if recorded.is_err() {
        put_back(&done);
        if let Some(folder) = destination.parent() {
            reject_archive::prune_empty_dirs(folder, segment);
        }
    }
    recorded
}

fn put_back(done: &[(PathBuf, PathBuf)]) {
    for (from, to) in done.iter().rev() {
        if let Err(error) = std::fs::rename(to, from) {
            eprintln!(
                "  ! could not move {} back to {}: {error}",
                to.display(),
                from.display()
            );
        }
    }
}

/// Give a frame's record the path and fingerprint of its file at `path`,
/// and carry its measurement over to the new fingerprint, so a rescan or
/// the quality job meets the frame it already knows.
fn follow_file(conn: &Connection, frame_uuid: &str, path: &Path) -> Result<()> {
    let (source_path, fingerprint) = psf_stacking::calibration::source_fingerprint(path);
    let previous: Option<String> = conn
        .query_row(
            "SELECT source_fingerprint FROM psf_guard_calibration_frame WHERE frame_uuid = ?1",
            [frame_uuid],
            |row| row.get(0),
        )
        .optional()?;
    let Some(previous) = previous else {
        // A frame forgotten after its file moved has no record to follow.
        return Ok(());
    };
    conn.execute(
        "UPDATE psf_guard_calibration_frame
         SET source_path = ?1, source_fingerprint = ?2
         WHERE frame_uuid = ?3",
        params![source_path, fingerprint, frame_uuid],
    )?;
    if table_exists(conn, "psf_guard_calibration_frame_quality") {
        conn.execute(
            "UPDATE psf_guard_calibration_frame_quality SET source_fingerprint = ?1
             WHERE frame_uuid = ?2 AND source_fingerprint = ?3",
            params![fingerprint, frame_uuid, previous],
        )?;
    }
    Ok(())
}

/// What a restore run is asked to do.
#[derive(Debug, Clone, Default)]
pub struct RestoreOptions {
    /// Restore every archived frame, including those still kept out.
    /// Otherwise only frames no longer kept out by hand come back.
    pub restore_all: bool,
    pub dry_run: bool,
}

/// What a restore run did, or would do in a dry run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub planned: usize,
    pub restored: usize,
    /// Files put back beside a file now at their old path, with
    /// `.restored` before the extension. Counted in `restored` too.
    pub restored_with_suffix: usize,
    pub skipped_still_kept_out: usize,
    /// Moves whose archived file is gone: left recorded, so the loss shows.
    pub missing_archive: usize,
    pub errors: usize,
}

struct ArchivedFrame {
    frame_uuid: String,
    original_path: PathBuf,
    archive_path: PathBuf,
    segment_name: String,
    sidecar_files: Vec<String>,
    kept_out: bool,
}

/// Bring archived calibration files back to their folders. Nothing is
/// overwritten: a file now at the old path keeps it, and the archived file
/// comes back beside it with `.restored` in its name. Emptied archive
/// folders are removed.
pub fn restore(conn: &Connection, options: &RestoreOptions) -> Result<RestoreSummary> {
    let mut summary = RestoreSummary::default();
    if !table_exists(conn, "psf_guard_calibration_archive") {
        return Ok(summary);
    }
    let choice = if table_exists(conn, "psf_guard_calibration_frame_quality") {
        "(SELECT override_choice FROM psf_guard_calibration_frame_quality q
          WHERE q.frame_uuid = a.frame_uuid)"
    } else {
        "NULL"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT a.frame_uuid, a.original_path, a.archive_path, a.segment_name,
                a.sidecar_files, {choice}
         FROM psf_guard_calibration_archive a ORDER BY a.original_path"
    ))?;
    let rows: Vec<ArchivedFrame> = statement
        .query_map([], |row| {
            Ok(ArchivedFrame {
                frame_uuid: row.get(0)?,
                original_path: PathBuf::from(row.get::<_, String>(1)?),
                archive_path: PathBuf::from(row.get::<_, String>(2)?),
                segment_name: row.get(3)?,
                sidecar_files: serde_json::from_str(&row.get::<_, String>(4)?).unwrap_or_default(),
                kept_out: row.get::<_, Option<String>>(5)?.as_deref() == Some("exclude"),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);
    for frame in rows {
        if frame.kept_out && !options.restore_all {
            summary.skipped_still_kept_out += 1;
            continue;
        }
        if !frame.archive_path.exists() {
            println!(
                "  ! archived file missing: {}",
                frame.archive_path.display()
            );
            summary.missing_archive += 1;
            continue;
        }
        let destination = reject_archive::unique_restore_dest(&frame.original_path);
        summary.planned += 1;
        println!(
            "  {} → {}",
            frame.archive_path.display(),
            destination.display()
        );
        if options.dry_run {
            continue;
        }
        match restore_one(conn, &frame, &destination) {
            Ok(()) => {
                summary.restored += 1;
                if destination != frame.original_path {
                    summary.restored_with_suffix += 1;
                }
            }
            Err(error) => {
                eprintln!("  ! {}: {error:#}", frame.archive_path.display());
                summary.errors += 1;
            }
        }
    }
    Ok(summary)
}

fn restore_one(conn: &Connection, frame: &ArchivedFrame, destination: &Path) -> Result<()> {
    if let Some(folder) = destination.parent() {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating {}", folder.display()))?;
    }
    std::fs::rename(&frame.archive_path, destination)
        .with_context(|| format!("moving {}", frame.archive_path.display()))?;
    let archive_folder = frame.archive_path.parent().map(Path::to_path_buf);
    let original_folder = frame.original_path.parent().map(Path::to_path_buf);
    if let (Some(archive_folder), Some(original_folder)) = (&archive_folder, &original_folder) {
        for name in &frame.sidecar_files {
            let from = archive_folder.join(name);
            if !from.exists() {
                continue;
            }
            let to = reject_archive::unique_restore_dest(&original_folder.join(name));
            if let Err(error) = std::fs::rename(&from, &to) {
                eprintln!(
                    "  ! sidecar {} stays in the archive: {error}",
                    from.display()
                );
            }
        }
    }
    let recorded = (|| -> Result<()> {
        let tx = conn.unchecked_transaction()?;
        follow_file(&tx, &frame.frame_uuid, destination)?;
        tx.execute(
            "DELETE FROM psf_guard_calibration_archive WHERE frame_uuid = ?1",
            [&frame.frame_uuid],
        )?;
        tx.commit()?;
        Ok(())
    })();
    if let Err(error) = recorded {
        // The file is back; a later import finds it by its name and capture
        // time and updates the record ("Files that move").
        return Err(error.context("the file is back, but its record still names the archive"));
    }
    if let Some(folder) = archive_folder {
        reject_archive::prune_empty_dirs(&folder, &frame.segment_name);
    }
    Ok(())
}
