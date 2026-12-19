//! Which files a catalog already holds: lights by their file name, a
//! removed reject's file by its name, and calibration frames by path and
//! fingerprint. Imports, remote uploads and the derivative pairing check
//! these before reading a file's headers.

use anyhow::Result;
use rusqlite::Connection;
use std::collections::HashSet;
use std::path::PathBuf;

/// Files the catalog already holds, so a caller can drop them before the
/// header scan. A light is known by its basename; a calibration frame by its
/// canonical path with an unchanged fingerprint. Both are the same tests
/// `import_frames` applies afterwards, so dropping a file here changes the
/// count of headers read, not what the run imports.
pub fn known_files(conn: &Connection, files: &[PathBuf]) -> Result<HashSet<PathBuf>> {
    let candidate_basenames: HashSet<String> = files
        .iter()
        .filter_map(|path| path.file_name())
        .map(|name| name.to_string_lossy().to_lowercase())
        .collect();
    let mut existing = existing_basenames(conn, &candidate_basenames, true)?;
    existing.extend(crate::frame_derivatives::recorded_file_names(conn)?);
    let calibration = psf_stacking::calibration::known_calibration_fingerprints(conn)?;
    let mut known = HashSet::new();
    for path in files {
        let basename = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if existing.contains(&basename) {
            known.insert(path.clone());
            continue;
        }
        if !calibration.is_empty() {
            let (source_path, fingerprint) = psf_stacking::calibration::source_fingerprint(path);
            if calibration.get(&source_path) == Some(&fingerprint) {
                known.insert(path.clone());
            }
        }
    }
    Ok(known)
}

/// Basenames (lowercased) of every FileName already present in the DB.
pub fn existing_basenames(
    conn: &Connection,
    candidate_basenames: &HashSet<String>,
    with_removed: bool,
) -> Result<HashSet<String>> {
    let mut set = HashSet::new();
    if candidate_basenames.len() <= 16 {
        let mut stmt =
            conn.prepare("SELECT metadata FROM acquiredimage WHERE metadata LIKE ?1 ESCAPE '!'")?;
        for candidate in candidate_basenames {
            let pattern = format!("%{}%", escape_like(candidate));
            let rows = stmt.query_map([pattern], |row| row.get::<_, String>(0))?;
            for metadata in rows.flatten() {
                add_metadata_basename(&mut set, &metadata);
            }
        }
    } else {
        let mut stmt = conn.prepare("SELECT metadata FROM acquiredimage")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        for metadata in rows.flatten() {
            add_metadata_basename(&mut set, &metadata);
        }
    }
    // A removed reject's file is known too, so importing or uploading it
    // again does not bring the frame back as a new one.
    if !with_removed {
        return Ok(set);
    }
    set.extend(
        crate::commands::reject_removal::removed_file_names(conn)?
            .into_iter()
            .filter(|name| candidate_basenames.contains(name)),
    );
    Ok(set)
}

fn add_metadata_basename(set: &mut HashSet<String>, metadata: &str) {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(metadata)
        && let Some(file_name) = value.get("FileName").and_then(|value| value.as_str())
    {
        // TS stores Windows paths; take the basename across either separator.
        let basename = file_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(file_name)
            .to_lowercase();
        if !basename.is_empty() {
            set.insert(basename);
        }
    }
}

fn escape_like(value: &str) -> String {
    value
        .replace('!', "!!")
        .replace('%', "!%")
        .replace('_', "!_")
}
