//! Entity pull (telescope → our DB).
//!
//! Mirrors the telescope's scheduler structure and captured images into our
//! local DB: projects, targets (coordinates), exposure templates/plans, rule
//! weights, acquired images, and optionally the imagedata thumbnail BLOBs.
//! Entities are matched by their stable `guid` (TS schema v22+); foreign keys
//! are remapped onto the destination's local autoincrement Ids. The telescope
//! wins for structure fields (upsert), but **local grading is preserved**: an
//! existing image keeps its `gradingStatus`/`rejectreason` unless ours is still
//! Pending, in which case it adopts the telescope's grade.
//!
//! Pure DB logic; the whole pull runs in one destination transaction (rolled
//! back on `--dry-run`). CLI glue lives in `cli_main.rs`.

use super::require_pull_capable;
use anyhow::{anyhow, Context, Result};
use psf_stacking::ids::ProjectId;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, ToSql, Transaction, TransactionBehavior};
use std::collections::{HashMap, HashSet};

/// Knobs for a pull.
pub struct PullOptions {
    /// Compute & report the plan but roll back all writes.
    pub dry_run: bool,
    /// Also copy the (large) `imagedata` thumbnail BLOBs.
    pub with_image_data: bool,
    /// Restrict the pull to projects whose name matches (substring); cascades to
    /// their targets, plans, and images.
    pub project_filter: Option<String>,
    /// What may stop the pull from deleting a project its source deleted.
    pub deletions: SourceDeletionRules,
}

/// Insert/update/unchanged counters for one table.
#[derive(Debug, Default, Clone)]
pub struct TableCounts {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Rows skipped as ambiguous: a duplicate guid in either DB, or a non-null
    /// parent FK that didn't map to a destination row.
    pub skipped: usize,
    /// Destination rows deleted because the source catalog deleted their
    /// project and nothing was captured for it in the destination. For
    /// exposure templates: the destination's repeated templates merged
    /// into another ([`psf_guard_frames::template_repeats`]).
    pub deleted: usize,
}

/// The kind of database a sync writes, which decides what it may record
/// there about a project it deletes because the source deleted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncDestination {
    /// A PSF Guard catalog that a pull fills. A deletion is also recorded
    /// as a tombstone, so a later sync from a rig does not bring the
    /// project back.
    Catalog,
    /// A rig's Target Scheduler database that a planning push writes. The
    /// rows are deleted and no PSF Guard table is written.
    Scheduler,
}

/// What may stop a sync from deleting a destination project that its
/// source catalog deleted, beyond the frames captured for it there.
#[derive(Debug, Clone, Default)]
pub struct SourceDeletionRules {
    /// GUIDs (lower case) of destination projects whose plan came from a
    /// collaboration. They stay.
    pub protected_projects: HashSet<String>,
    /// GUIDs of frames reported to a collaboration. A project with one,
    /// among its frames or its removed rejects, stays.
    pub protected_frames: std::collections::BTreeSet<String>,
    /// When set, the only project and exposure template GUIDs (lower case)
    /// this run may delete: the ones its preview listed. Set by an apply
    /// that reads its source again rather than the previewed copy.
    pub previewed: Option<HashSet<String>>,
    /// When set, no project is deleted this run, and each that would be
    /// stays with this reason: say, Planning could not be read to check
    /// for collaborations. A later sync tries again.
    pub held: Option<String>,
}

/// Where a sync writes and what may stop it from deleting a project.
#[derive(Debug, Clone, Copy)]
pub(super) struct SourceDeletionContext<'a> {
    pub destination: SyncDestination,
    pub rules: &'a SourceDeletionRules,
}

/// Outcome of a pull.
#[derive(Debug, Default)]
pub struct PullSummary {
    pub exposuretemplate: TableCounts,
    pub project: TableCounts,
    pub ruleweight: TableCounts,
    pub target: TableCounts,
    pub exposureplan: TableCounts,
    pub acquiredimage: TableCounts,
    /// Existing images whose Pending grade adopted the telescope's grade.
    pub grade_filled: usize,
    /// Existing images whose local (non-Pending) grade was preserved.
    pub grade_preserved: usize,
    /// Destination rows PSF Guard had minted itself — an import or a remote
    /// upload that ran before the telescope's own row arrived — that this
    /// pull recognized as the same frame and updated in place, taking the
    /// telescope's guid, instead of inserting a second row beside them.
    pub adopted: usize,
    pub imagedata: TableCounts,
    /// Bytes of imagedata BLOBs copied (or, in dry-run, that would be copied).
    pub imagedata_bytes: u64,
    /// True when imagedata was synced (else it was left untouched).
    pub imagedata_synced: bool,
    /// PSF Guard-owned calibration metadata. Cached masters stay local.
    pub calibration_rigs: TableCounts,
    pub calibration_rig_bindings: TableCounts,
    pub calibration_frames: TableCounts,
    /// Calibration frame grade rows: measurements, grades and choices.
    pub calibration_grades: TableCounts,
    /// Frames whose keep-out or use-anyway choice this pull sets or clears.
    /// Each changes what the destination's masters are built from.
    pub calibration_choices: psf_stacking::calibration::CalibrationChoiceCounts,
    /// Calibrated and registered copies paired with their lights.
    pub frame_derivatives: TableCounts,
    /// Destination acquiredimage IDs inserted or updated by this pull. Server
    /// callers use these to watch briefly for files copied after the database
    /// transaction; CLI reporting intentionally ignores them.
    pub changed_acquiredimages: Vec<ChangedAcquiredImage>,
    /// Per-entity trace lines (for `--verbose`).
    pub changes: Vec<String>,
    /// GUIDs of the destination projects this pull deleted because the
    /// source catalog deleted them. The server tells Planning to forget
    /// them once the transaction commits.
    pub deleted_project_guids: Vec<String>,
    /// GUIDs of the destination exposure templates this pull deleted
    /// because the source catalog deleted them.
    pub deleted_template_guids: Vec<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct ChangedAcquiredImage {
    pub id: i64,
    pub project_id: i64,
    pub target_id: i64,
    pub acquired_date: Option<i64>,
}

impl PullSummary {
    /// Total rows inserted across every table.
    pub fn total_inserted(&self) -> usize {
        self.exposuretemplate.inserted
            + self.project.inserted
            + self.ruleweight.inserted
            + self.target.inserted
            + self.exposureplan.inserted
            + self.acquiredimage.inserted
            + self.imagedata.inserted
            + self.calibration_rigs.inserted
            + self.calibration_rig_bindings.inserted
            + self.calibration_frames.inserted
            + self.calibration_grades.inserted
            + self.frame_derivatives.inserted
    }

    /// Total rows updated across every table.
    pub fn total_updated(&self) -> usize {
        self.exposuretemplate.updated
            + self.project.updated
            + self.ruleweight.updated
            + self.target.updated
            + self.exposureplan.updated
            + self.acquiredimage.updated
            + self.imagedata.updated
            + self.calibration_rigs.updated
            + self.calibration_rig_bindings.updated
            + self.calibration_frames.updated
            + self.calibration_grades.updated
            + self.frame_derivatives.updated
    }
}

/// What a pull does with calibration rows a duplicate repair merged, on
/// either side, for the preview and the summary.
pub fn calibration_merge_line(
    calibration: &psf_stacking::calibration::CalibrationSyncOutcome,
) -> Option<String> {
    let mut parts = Vec::new();
    if calibration.frames.skipped > 0 {
        parts.push(format!(
            "{} calibration row(s) a repair here merged stay merged; the source keeps its own duplicates until it is repaired",
            calibration.frames.skipped
        ));
    }
    if calibration.merged_rows > 0 {
        parts.push(format!(
            "{} calibration row(s) the source's repair merged are merged here too ({} master(s) to rebuild)",
            calibration.merged_rows, calibration.merged_masters
        ));
    }
    (!parts.is_empty()).then(|| parts.join("; "))
}

fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Integer(n) => Some(*n),
        Value::Real(r) => Some(*r as i64),
        _ => None,
    }
}

/// SQLite-aware value equality (treats Integer/Real numerically) so idempotent
/// re-pulls report `unchanged` rather than spurious updates.
fn value_eq(a: &Value, b: &Value) -> bool {
    use Value::*;
    match (a, b) {
        (Null, Null) => true,
        (Integer(x), Integer(y)) => x == y,
        (Real(x), Real(y)) => x == y,
        (Integer(x), Real(y)) | (Real(y), Integer(x)) => (*x as f64) == *y,
        (Text(x), Text(y)) => x == y,
        (Blob(x), Blob(y)) => x == y,
        _ => false,
    }
}

fn values_equal(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| value_eq(x, y))
}

fn metadata_file_identity(value: &Value) -> Option<(String, Option<String>, Option<String>)> {
    let Value::Text(metadata) = value else {
        return None;
    };
    let metadata: serde_json::Value = serde_json::from_str(metadata).ok()?;
    Some((
        metadata.get("FileName")?.as_str()?.to_string(),
        metadata
            .get("ExposureStartTime")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        metadata
            .get("FilterName")
            .and_then(|value| value.as_str())
            .map(str::to_string),
    ))
}

fn file_discovery_identity_changed(
    columns: &[&str],
    incoming: &[Value],
    current: &[Value],
) -> bool {
    columns.iter().enumerate().any(|(index, column)| {
        if column.eq_ignore_ascii_case("metadata") {
            metadata_file_identity(&incoming[index]) != metadata_file_identity(&current[index])
        } else if ["projectId", "targetId", "acquireddate", "filtername"]
            .iter()
            .any(|identity| column.eq_ignore_ascii_case(identity))
        {
            !value_eq(&incoming[index], &current[index])
        } else {
            false
        }
    })
}

/// Column names of `table` in declared order.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info('{}')", table))?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(cols)
}

fn quoted(cols: &[&str]) -> String {
    cols.iter()
        .map(|c| format!("\"{}\"", c))
        .collect::<Vec<_>>()
        .join(",")
}

/// Columns present in BOTH source and destination (intersection, in source
/// order). Lets a source at a newer TS migration level than the destination
/// (or vice-versa) sync the columns they share instead of failing the whole
/// pull on an unknown column.
fn shared_columns(src: &Connection, tx: &Transaction, table: &str) -> Result<Vec<String>> {
    let src_cols = table_columns(src, table)?;
    let dest_cols = table_columns(tx, table)?;
    let dest_set: HashSet<String> = dest_cols.iter().map(|c| c.to_lowercase()).collect();
    Ok(src_cols
        .into_iter()
        .filter(|c| dest_set.contains(&c.to_lowercase()))
        .collect())
}

/// Distinct guids that appear more than once anywhere in the source `table`.
///
/// Counting is **global** (independent of any `--project` filter): a guid shared
/// by two entities is ambiguous regardless of which one a given filtered pull
/// selects, so it must be skipped consistently across runs — otherwise two
/// filtered pulls selecting one each would each see a unique guid and merge both
/// onto the same destination entity.
fn source_dup_guids(src: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut counts: HashMap<String, u32> = HashMap::new();
    let mut stmt = src.prepare(&format!("SELECT guid FROM {}", table))?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(g) = r.get::<_, Option<String>>(0)?
            && !g.is_empty()
        {
            *counts.entry(g).or_insert(0) += 1;
        }
    }
    Ok(counts
        .into_iter()
        .filter(|(_, c)| *c > 1)
        .map(|(g, _)| g)
        .collect())
}

/// A destination `guid -> (dest Id, write-column values)` map paired with the
/// set of guids that were ambiguous (appeared more than once) in the destination.
type DestGuidMap = (HashMap<String, (i64, Vec<Value>)>, HashSet<String>);

/// Build a destination `guid -> (Id, write-col values)` map. Guids that occur
/// more than once in the destination are removed and returned in the dups set;
/// matching against an ambiguous destination guid is unsafe, so callers skip it.
fn dest_guid_map(
    tx: &Transaction,
    table: &str,
    write_cols: &[&str],
    guid_w: usize,
) -> Result<DestGuidMap> {
    let sql = format!("SELECT Id,{} FROM {}", quoted(write_cols), table);
    let mut stmt = tx.prepare(&sql)?;
    let n = write_cols.len();
    let mut map: HashMap<String, (i64, Vec<Value>)> = HashMap::new();
    let mut dups: HashSet<String> = HashSet::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let dest_id: i64 = row.get(0)?;
        let vals: Vec<Value> = (0..n)
            .map(|i| row.get::<_, Value>(i + 1))
            .collect::<rusqlite::Result<_>>()?;
        if let Value::Text(g) = &vals[guid_w]
            && !g.is_empty()
        {
            if dups.contains(g) {
                continue;
            }
            if map.remove(g).is_some() {
                dups.insert(g.clone());
            } else {
                map.insert(g.clone(), (dest_id, vals));
            }
        }
    }
    Ok((map, dups))
}

/// One destination template a source template may take.
struct TemplateTwin {
    id: i64,
    values: Vec<Value>,
    /// A source row sent in this sync has this template's GUID, or took
    /// it already: that row writes it, so another row only maps to it.
    claimed: bool,
}

/// Destination templates by
/// [`psf_guard_frames::template_repeats::identical_template_key`], lowest Id first.
type TemplateTwins = HashMap<String, Vec<TemplateTwin>>;

/// The destination's exposure templates by
/// [`psf_guard_frames::template_repeats::identical_template_key`], lowest Id first.
/// One whose GUID a source row sent in this sync has is claimed by that
/// row. Rows with an ambiguous GUID are left out.
fn dest_template_twins(
    tx: &Transaction,
    write_cols: &[&str],
    guid_w: usize,
    source_guids: &HashSet<String>,
    dest_dups: &HashSet<String>,
) -> Result<TemplateTwins> {
    let sql = format!(
        "SELECT Id,{} FROM exposuretemplate ORDER BY Id",
        quoted(write_cols)
    );
    let mut stmt = tx.prepare(&sql)?;
    let n = write_cols.len();
    let mut twins = TemplateTwins::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let dest_id: i64 = row.get(0)?;
        let vals: Vec<Value> = (0..n)
            .map(|i| row.get::<_, Value>(i + 1))
            .collect::<rusqlite::Result<_>>()?;
        let guid = match &vals[guid_w] {
            Value::Text(guid) => Some(guid.as_str()),
            _ => None,
        };
        if guid.is_some_and(|guid| dest_dups.contains(guid)) {
            continue;
        }
        let claimed = guid.is_some_and(|guid| source_guids.contains(guid));
        twins
            .entry(psf_guard_frames::template_repeats::identical_template_key(
                write_cols, &vals,
            ))
            .or_default()
            .push(TemplateTwin {
                id: dest_id,
                values: vals,
                claimed,
            });
    }
    Ok(twins)
}

/// Every non-empty GUID of the source `table`'s rows this sync sends: all
/// of them, or those `allowed` lists.
fn source_guids(
    src: &Connection,
    table: &str,
    allowed: Option<&HashSet<i64>>,
) -> Result<HashSet<String>> {
    let mut stmt = src.prepare(&format!("SELECT Id, guid FROM {table}"))?;
    let mut guids = HashSet::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id = as_i64(&row.get::<_, Value>(0)?);
        if allowed.is_some_and(|allowed| !id.is_some_and(|id| allowed.contains(&id))) {
            continue;
        }
        if let Some(guid) = row.get::<_, Option<String>>(1)?
            && !guid.is_empty()
        {
            guids.insert(guid);
        }
    }
    Ok(guids)
}

/// Remap an FK column in place. Returns `false` if the column held a non-null id
/// absent from `map` — the caller must skip the row rather than retain the
/// source id (which could attach the child to an unrelated destination row).
fn remap_fk_checked(values: &mut [Value], pos: Option<usize>, map: &HashMap<i64, i64>) -> bool {
    match pos {
        Some(p) => match values[p] {
            Value::Integer(src_fk) => match map.get(&src_fk) {
                Some(dest_fk) => {
                    values[p] = Value::Integer(*dest_fk);
                    true
                }
                None => false,
            },
            _ => true, // NULL (or non-integer) FK: nothing to remap
        },
        None => true, // column not in the shared set
    }
}

struct GuidUpsert {
    /// Source local Id → destination local Id (for FK remapping of children).
    id_map: HashMap<i64, i64>,
    counts: TableCounts,
}

/// One guid-keyed table to copy: the table, the FK columns to remap through
/// source-Id→dest-Id maps, the source rows to copy (all when `None`), and
/// the columns an update keeps and an insert sets to zero.
struct GuidTable<'a> {
    table: &'a str,
    fk_remaps: &'a [(&'a str, &'a HashMap<i64, i64>)],
    allowed_src_ids: Option<&'a HashSet<i64>>,
    preserve_on_update_zero_on_insert: &'a [&'a str],
}

/// Upsert every (optionally filtered) source row of a guid-keyed table into
/// the destination, matching by `guid` and remapping the named FK columns
/// through the provided source-Id→dest-Id maps. Telescope wins on conflict.
fn upsert_guid_table(
    src: &Connection,
    tx: &Transaction,
    copy: GuidTable<'_>,
    preserve_existing: bool,
    changes: &mut Vec<String>,
) -> Result<GuidUpsert> {
    let GuidTable {
        table,
        fk_remaps,
        allowed_src_ids,
        preserve_on_update_zero_on_insert,
    } = copy;
    let cols = shared_columns(src, tx, table)?;
    let id_pos = cols
        .iter()
        .position(|c| c.eq_ignore_ascii_case("Id"))
        .ok_or_else(|| anyhow!("table {} has no Id column", table))?;
    let guid_pos = cols
        .iter()
        .position(|c| c.eq_ignore_ascii_case("guid"))
        .ok_or_else(|| anyhow!("table {} has no guid column", table))?;

    let write_idx: Vec<usize> = (0..cols.len()).filter(|&i| i != id_pos).collect();
    let write_cols: Vec<&str> = write_idx.iter().map(|&i| cols[i].as_str()).collect();
    let guid_w = write_cols
        .iter()
        .position(|c| c.eq_ignore_ascii_case("guid"))
        .unwrap();
    let fk_positions: Vec<(usize, &HashMap<i64, i64>)> = fk_remaps
        .iter()
        .filter_map(|(name, map)| {
            write_cols
                .iter()
                .position(|c| c.eq_ignore_ascii_case(name))
                .map(|p| (p, *map))
        })
        .collect();

    // Pre-pull destination state (guids ambiguous in dest are dropped), and the
    // set of guids that are duplicated within the (filtered) source.
    let (dest_map, dest_dups) = dest_guid_map(tx, table, &write_cols, guid_w)?;
    let src_dups = source_dup_guids(src, table)?;
    // An exposure template whose GUID the destination lacks may still be
    // there under another GUID: two copies of one Target Scheduler database
    // each fill in their own GUIDs on upgrade. A template carries no
    // captures, so the source's row takes the destination's identical
    // template instead of adding a second one.
    let mut template_twins = if table.eq_ignore_ascii_case("exposuretemplate") {
        Some(dest_template_twins(
            tx,
            &write_cols,
            guid_w,
            &source_guids(src, table, allowed_src_ids)?,
            &dest_dups,
        )?)
    } else {
        None
    };

    let insert_sql = format!(
        "INSERT INTO {} ({}) VALUES ({})",
        table,
        quoted(&write_cols),
        write_cols.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let update_sql = format!(
        "UPDATE {} SET {} WHERE Id=?",
        table,
        write_cols
            .iter()
            .map(|c| format!("\"{}\"=?", c))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut ins_stmt = tx.prepare(&insert_sql)?;
    let mut upd_stmt = tx.prepare(&update_sql)?;

    let mut counts = TableCounts::default();
    let mut id_map: HashMap<i64, i64> = HashMap::new();

    let src_sql = format!("SELECT {} FROM {}", quoted(&cols_str(&cols)), table);
    let mut src_stmt = src.prepare(&src_sql)?;
    let ncols = cols.len();
    let mut rows = src_stmt.query([])?;
    while let Some(row) = rows.next()? {
        let all_vals: Vec<Value> = (0..ncols)
            .map(|i| row.get::<_, Value>(i))
            .collect::<rusqlite::Result<_>>()?;
        let src_id = match as_i64(&all_vals[id_pos]) {
            Some(n) => n,
            None => continue,
        };
        if let Some(allowed) = allowed_src_ids
            && !allowed.contains(&src_id)
        {
            continue;
        }
        let guid = match &all_vals[guid_pos] {
            Value::Text(g) if !g.is_empty() => g.clone(),
            _ => continue,
        };
        if src_dups.contains(&guid) || dest_dups.contains(&guid) {
            counts.skipped += 1;
            changes.push(format!("skip {} {} (ambiguous guid)", table, guid));
            continue;
        }

        let mut write_values: Vec<Value> = write_idx.iter().map(|&i| all_vals[i].clone()).collect();
        let mut unmapped = false;
        for (pos, map) in &fk_positions {
            if !remap_fk_checked(&mut write_values, Some(*pos), map) {
                unmapped = true;
                break;
            }
        }
        if unmapped {
            counts.skipped += 1;
            changes.push(format!("skip {} {} (unmapped parent)", table, guid));
            continue;
        }

        // A template identical to this one in every setting, under
        // another GUID. A claimed one belongs to another source row, so
        // this one only maps to it; otherwise it takes this row's GUID, so
        // later syncs match it by GUID. A template that differs in any
        // setting is never rewritten: this row is inserted instead.
        let twin = match template_twins.as_mut() {
            Some(twins) if !dest_map.contains_key(&guid) => twins
                .get_mut(&psf_guard_frames::template_repeats::identical_template_key(
                    &write_cols,
                    &write_values,
                ))
                .and_then(|rows| rows.first_mut()),
            _ => None,
        };
        if let Some(twin) = twin {
            changes.push(format!(
                "match {} {} to the destination's identical template",
                table,
                row_label(&write_cols, &write_values, &guid),
            ));
            id_map.insert(src_id, twin.id);
            if preserve_existing || twin.claimed {
                counts.unchanged += 1;
                continue;
            }
            twin.claimed = true;
            let diffs = column_diffs(&write_cols, &write_values, &twin.values);
            let mut p: Vec<&dyn ToSql> = write_values.iter().map(|v| v as &dyn ToSql).collect();
            p.push(&twin.id);
            upd_stmt.execute(p.as_slice())?;
            counts.updated += 1;
            changes.push(format!(
                "update {} {}: {}",
                table,
                row_label(&write_cols, &write_values, &guid),
                diffs.join(", "),
            ));
            twin.values = write_values;
            continue;
        }
        match dest_map.get(&guid) {
            Some((dest_id, cur_vals)) => {
                id_map.insert(src_id, *dest_id);
                if preserve_existing {
                    counts.unchanged += 1;
                    continue;
                }
                for column in preserve_on_update_zero_on_insert {
                    if let Some(pos) = write_cols
                        .iter()
                        .position(|name| name.eq_ignore_ascii_case(column))
                    {
                        write_values[pos] = cur_vals[pos].clone();
                    }
                }
                if values_equal(&write_values, cur_vals) {
                    counts.unchanged += 1;
                } else {
                    let diffs = column_diffs(&write_cols, &write_values, cur_vals);
                    let mut p: Vec<&dyn ToSql> =
                        write_values.iter().map(|v| v as &dyn ToSql).collect();
                    let did = *dest_id;
                    p.push(&did);
                    upd_stmt.execute(p.as_slice())?;
                    counts.updated += 1;
                    changes.push(format!(
                        "update {} {}: {}",
                        table,
                        row_label(&write_cols, &write_values, &guid),
                        diffs.join(", "),
                    ));
                }
            }
            None => {
                for column in preserve_on_update_zero_on_insert {
                    if let Some(pos) = write_cols
                        .iter()
                        .position(|name| name.eq_ignore_ascii_case(column))
                    {
                        write_values[pos] = Value::Integer(0);
                    }
                }
                ins_stmt.execute(params_from_iter(write_values.iter()))?;
                let dest_id = tx.last_insert_rowid();
                id_map.insert(src_id, dest_id);
                // A second source template identical to this one takes it.
                if let Some(twins) = template_twins.as_mut() {
                    twins
                        .entry(psf_guard_frames::template_repeats::identical_template_key(
                            &write_cols,
                            &write_values,
                        ))
                        .or_default()
                        .push(TemplateTwin {
                            id: dest_id,
                            values: write_values.clone(),
                            claimed: true,
                        });
                }
                counts.inserted += 1;
                changes.push(format!(
                    "insert {} {}",
                    table,
                    row_label(&write_cols, &write_values, &guid),
                ));
            }
        }
    }

    Ok(GuidUpsert { id_map, counts })
}

/// Compact, human-readable form of one SQLite value for a change line.
/// Long text (metadata JSON above all) truncates so one row cannot flood
/// the preview; blobs show their size only.
fn display_value(value: &Value) -> String {
    const MAX_TEXT: usize = 48;
    match value {
        Value::Null => "null".to_string(),
        Value::Integer(n) => n.to_string(),
        Value::Real(r) => format!("{r}"),
        Value::Text(t) => {
            if t.chars().count() > MAX_TEXT {
                let head: String = t.chars().take(MAX_TEXT).collect();
                format!("\"{head}…\"")
            } else {
                format!("\"{t}\"")
            }
        }
        Value::Blob(b) => format!("<blob {} bytes>", b.len()),
    }
}

/// The row's own name for a change line — its `name` column when the table
/// has one, else the guid. "update project <guid>" tells an operator
/// nothing; "update project \"Caldwell 49\"" does.
fn row_label(write_cols: &[&str], values: &[Value], guid: &str) -> String {
    let name = write_cols
        .iter()
        .position(|column| column.eq_ignore_ascii_case("name"))
        .and_then(|position| match &values[position] {
            Value::Text(name) if !name.is_empty() => Some(name.clone()),
            _ => None,
        });
    match name {
        Some(name) => format!("\"{name}\""),
        None => guid.to_string(),
    }
}

/// Exact per-column differences between the incoming row and the current
/// destination row, as "column: old → new" fragments.
fn column_diffs(write_cols: &[&str], new_values: &[Value], old_values: &[Value]) -> Vec<String> {
    write_cols
        .iter()
        .zip(new_values.iter().zip(old_values.iter()))
        .filter(|(_, (new, old))| !value_eq(new, old))
        .map(|(column, (new, old))| {
            format!("{column}: {} → {}", display_value(old), display_value(new))
        })
        .collect()
}

fn cols_str(cols: &[String]) -> Vec<&str> {
    cols.iter().map(|s| s.as_str()).collect()
}

/// Preserve locally measured fields while accepting capture metadata from TS.
/// Source-owned metrics win; a metric absent in TS or recorded there by an
/// older PSF Guard scan keeps the working catalog's measured value.
fn merge_owned_metadata(incoming: &Value, current: &Value) -> Value {
    let (Value::Text(incoming), Value::Text(current)) = (incoming, current) else {
        return incoming.clone();
    };
    let (Ok(mut source), Ok(local)) = (
        serde_json::from_str::<serde_json::Value>(incoming),
        serde_json::from_str::<serde_json::Value>(current),
    ) else {
        return Value::Text(incoming.clone());
    };
    let (Some(source), Some(local)) = (source.as_object_mut(), local.as_object()) else {
        return Value::Text(incoming.clone());
    };
    let owned = |map: &serde_json::Map<String, serde_json::Value>| -> Vec<String> {
        map.get("PsfGuardQualityFields")
            .and_then(|v| v.as_array())
            .map(|fields| {
                fields
                    .iter()
                    .filter_map(|f| f.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_else(|| {
                if map.contains_key("PsfGuardQualitySource") {
                    vec!["DetectedStars".into(), "HFR".into()]
                } else {
                    Vec::new()
                }
            })
    };
    let source_fields = owned(source);
    let local_fields = owned(local);
    let mut retained = Vec::new();
    for field in local_fields {
        if (source.get(&field).is_none_or(|v| v.is_null()) || source_fields.contains(&field))
            && let Some(value) = local.get(&field)
        {
            source.insert(field.clone(), value.clone());
            retained.push(field);
        }
    }
    for (key, value) in local {
        if key.to_ascii_lowercase().starts_with("psfguard") {
            source.insert(key.clone(), value.clone());
        }
    }
    if local.contains_key("PsfGuardQualitySource") {
        source.insert("PsfGuardQualityFields".into(), serde_json::json!(retained));
    }
    // Keep the exact original string when no merge changed its meaning.
    let value = serde_json::Value::Object(source.clone());
    if serde_json::from_str::<serde_json::Value>(incoming)
        .ok()
        .as_ref()
        == Some(&value)
    {
        Value::Text(incoming.clone())
    } else {
        Value::Text(value.to_string())
    }
}

/// Upsert acquired-image rows with the grade rule: new rows take the telescope
/// grade; existing rows keep their local grade unless it's Pending (0), in
/// which case they adopt the telescope's grade. FK columns
/// (`projectId`/`targetId`/`exposureId`) are remapped.
/// How far apart two capture times may sit and still be one frame. A row
/// minted from the file's header and the telescope's own record of the same
/// exposure can disagree by the rounding of a timestamp, not by more.
const ADOPTION_TIME_TOLERANCE_SECS: i64 = 2;

/// The file name a captured image's metadata points at, as a lower-case
/// basename, whichever machine and separator wrote the path.
fn metadata_basename(value: &Value) -> Option<String> {
    let (file_name, _, _) = metadata_file_identity(value)?;
    let basename = file_name.rsplit(['/', '\\']).next()?.trim();
    (!basename.is_empty()).then(|| basename.to_lowercase())
}

/// Destination rows the source does not know at all, by target and file name.
///
/// Sync identity is the guid, and stays so. But a row the destination minted
/// itself — an import of the night's files, or a remote upload — carries a
/// guid the telescope has never seen, and when the telescope's own row for
/// that frame arrives, matching by guid alone inserts it a second time. Such
/// a row is recognized by what a frame cannot fake: the same target, the same
/// file name, and a capture time within a couple of seconds. It is then
/// updated in place and takes the telescope's guid, so the catalog ends up
/// exactly as if the telescope's row had come first.
///
/// A row PSF Guard minted can sit in another target: an import of the
/// capture folder makes its own project and target, and a merge of two
/// catalogs brings the telescope's under other GUIDs. Such a row is adopted
/// too, and moves to the telescope's target, when it is the only one with
/// that file name and the frame's capture time, exposure and filter.
/// A destination row that may be adopted: its Id, capture time, and write
/// column values.
type AdoptableRow = (i64, Option<i64>, Vec<Value>);

/// A row PSF Guard minted, which may be adopted from any target: its Id,
/// capture time, capture fields, and guid in the destination map.
type MintedRow = (
    i64,
    Option<i64>,
    psf_guard_frames::frame_derivatives::FrameIdentity,
    String,
);

struct AdoptableRows {
    by_target_and_name: HashMap<(i64, String), Vec<AdoptableRow>>,
    /// Rows N.I.N.A. never recorded, by file name, whatever their target.
    minted_by_name: HashMap<String, Vec<MintedRow>>,
    /// Rows already adopted, by Id.
    taken: HashSet<i64>,
    /// Rows PSF Guard catalogued from a calibrated copy because it had no
    /// raw frame, by target. Their file name is the copy's, so the raw's
    /// name never finds them; the capture fields do.
    calibrated_by_target: HashMap<
        i64,
        Vec<(
            i64,
            psf_guard_frames::frame_derivatives::FrameIdentity,
            Vec<Value>,
        )>,
    >,
}

impl AdoptableRows {
    fn build(
        dest_map: &HashMap<String, (i64, Vec<Value>)>,
        source_guids: &HashSet<String>,
        primary_guids: &HashSet<String>,
        target_w: usize,
        acquired_date_w: Option<usize>,
        metadata_w: Option<usize>,
        filter_w: Option<usize>,
    ) -> Self {
        let mut by_target_and_name: HashMap<(i64, String), Vec<AdoptableRow>> = HashMap::new();
        let mut minted_by_name: HashMap<String, Vec<MintedRow>> = HashMap::new();
        let mut calibrated_by_target: HashMap<i64, Vec<_>> = HashMap::new();
        let Some(metadata_w) = metadata_w else {
            return Self {
                by_target_and_name,
                minted_by_name,
                taken: HashSet::new(),
                calibrated_by_target,
            };
        };
        for (guid, (dest_id, values)) in dest_map {
            if source_guids.contains(guid) {
                continue;
            }
            if primary_guids.contains(guid)
                && let Some(target) = as_i64(&values[target_w])
                && let Value::Text(metadata) = &values[metadata_w]
            {
                let acquired = acquired_date_w.and_then(|position| as_i64(&values[position]));
                let identity = psf_guard_frames::frame_derivatives::light_identity(
                    metadata, acquired, None, None,
                );
                calibrated_by_target.entry(target).or_default().push((
                    *dest_id,
                    identity,
                    values.clone(),
                ));
            }
            let (Some(target), Some(basename)) = (
                as_i64(&values[target_w]),
                metadata_basename(&values[metadata_w]),
            ) else {
                continue;
            };
            let acquired = acquired_date_w.and_then(|position| as_i64(&values[position]));
            if let Value::Text(metadata) = &values[metadata_w]
                && !psf_guard_frames::renamed_lights::metadata_recorded_by_nina(metadata)
            {
                let identity = psf_guard_frames::frame_derivatives::light_identity(
                    metadata,
                    acquired,
                    filter_w.and_then(|position| text_of(&values[position])),
                    None,
                );
                minted_by_name.entry(basename.clone()).or_default().push((
                    *dest_id,
                    acquired,
                    identity,
                    guid.clone(),
                ));
            }
            by_target_and_name
                .entry((target, basename))
                .or_default()
                .push((*dest_id, acquired, values.clone()));
        }
        Self {
            by_target_and_name,
            minted_by_name,
            taken: HashSet::new(),
            calibrated_by_target,
        }
    }

    /// Take the row catalogued from this frame's calibrated copy, if exactly
    /// one matches its capture fields.
    fn take_calibrated(
        &mut self,
        target: i64,
        incoming: &psf_guard_frames::frame_derivatives::FrameIdentity,
    ) -> Option<(i64, Vec<Value>)> {
        let candidates = self.calibrated_by_target.get_mut(&target)?;
        let matches: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, (dest_id, identity, _))| {
                !self.taken.contains(dest_id)
                    && psf_guard_frames::frame_derivatives::identities_match(identity, incoming)
            })
            .map(|(index, _)| index)
            .collect();
        let [index] = matches.as_slice() else {
            return None;
        };
        let (dest_id, _, values) = candidates.swap_remove(*index);
        self.taken.insert(dest_id);
        Some((dest_id, values))
    }

    /// Take the destination row this incoming frame is, if there is one.
    fn take(
        &mut self,
        target: i64,
        basename: &str,
        acquired: Option<i64>,
    ) -> Option<(i64, Vec<Value>)> {
        let candidates = self
            .by_target_and_name
            .get_mut(&(target, basename.to_string()))?;
        let index = candidates.iter().position(|(dest_id, dest_acquired, _)| {
            !self.taken.contains(dest_id) && close_in_time(acquired, *dest_acquired)
        })?;
        let (dest_id, _, values) = candidates.swap_remove(index);
        self.taken.insert(dest_id);
        Some((dest_id, values))
    }

    /// Take the one row PSF Guard minted for this frame in another target:
    /// the same file name, a capture time within the tolerance, and the
    /// same exposure and filter, compared as calibrated-copy pairing does.
    /// Two such rows are a guess, and neither is taken.
    fn take_elsewhere(
        &mut self,
        dest_map: &HashMap<String, (i64, Vec<Value>)>,
        basename: &str,
        acquired: Option<i64>,
        incoming: &psf_guard_frames::frame_derivatives::FrameIdentity,
    ) -> Option<(i64, Vec<Value>)> {
        let candidates = self.minted_by_name.get(basename)?;
        let matches: Vec<&MintedRow> = candidates
            .iter()
            .filter(|(dest_id, dest_acquired, identity, _)| {
                !self.taken.contains(dest_id)
                    && close_in_time(acquired, *dest_acquired)
                    && psf_guard_frames::frame_derivatives::same_capture_fields(identity, incoming)
            })
            .collect();
        let [(dest_id, _, _, guid)] = matches.as_slice() else {
            return None;
        };
        let (_, values) = dest_map.get(guid)?;
        self.taken.insert(*dest_id);
        Some((*dest_id, values.clone()))
    }
}

fn close_in_time(left: Option<i64>, right: Option<i64>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => (a - b).abs() <= ADOPTION_TIME_TOLERANCE_SECS,
        _ => false,
    }
}

fn text_of(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// Copy the frames of the projects, targets and plans `structure` copied,
/// remapping their Ids through its maps.
fn upsert_acquired_images(
    src: &Connection,
    tx: &Transaction,
    structure: &StructureSync,
    preserve_metadata: bool,
    preserve_grades: Option<&HashSet<String>>,
    summary: &mut PullSummary,
) -> Result<HashMap<i64, i64>> {
    let proj_map = &structure.project_map;
    let tgt_map = &structure.target_map;
    let plan_map = &structure.plan_map;
    let allowed_project_ids = structure.selected_project_ids.as_ref();
    let moved_targets = &structure.moved_targets;
    let left_out_projects = &structure.left_out_projects;
    let table = "acquiredimage";
    let cols = shared_columns(src, tx, table)?;
    let ci = |n: &str| cols.iter().position(|c| c.eq_ignore_ascii_case(n));
    let id_pos = ci("Id").ok_or_else(|| anyhow!("acquiredimage.Id missing"))?;
    let guid_pos = ci("guid").ok_or_else(|| anyhow!("acquiredimage.guid missing"))?;
    let proj_pos = ci("projectId").ok_or_else(|| anyhow!("acquiredimage.projectId missing"))?;
    let tgt_pos = ci("targetId");
    // Destination target Id to its project, read once each.
    let mut target_projects: HashMap<i64, Option<i64>> = HashMap::new();

    let write_idx: Vec<usize> = (0..cols.len()).filter(|&i| i != id_pos).collect();
    let write_cols: Vec<&str> = write_idx.iter().map(|&i| cols[i].as_str()).collect();
    let wpos = |n: &str| write_cols.iter().position(|c| c.eq_ignore_ascii_case(n));
    let guid_w = wpos("guid").unwrap();
    let grade_w = wpos("gradingStatus").ok_or_else(|| anyhow!("gradingStatus missing"))?;
    let reason_w = wpos("rejectreason");
    let tracks_ts_grades =
        psf_stacking::ts_schema::has_column(tx, "psf_guard_ts_sync_grade", "guid");
    let proj_w = wpos("projectId").ok_or_else(|| anyhow!("projectId missing"))?;
    let tgt_w = wpos("targetId").ok_or_else(|| anyhow!("targetId missing"))?;
    let expo_w = wpos("exposureId");
    let acquired_date_w = wpos("acquireddate");

    // Pre-pull destination state + duplicate-guid sets (ambiguous rows skipped).
    let (dest_map, dest_dups) = dest_guid_map(tx, table, &write_cols, guid_w)?;
    let src_dups = source_dup_guids(src, table)?;
    // Rejects removed here stay removed: a pull does not bring them back.
    let removed = psf_guard_frames::commands::reject_removal::removed_guids(tx)?;
    // Lights moved to a renamed file here, whose source sends the old name.
    let renamed = psf_guard_frames::renamed_lights::renamed(tx)?;
    let source_guids: HashSet<String> = {
        let mut statement =
            src.prepare(&format!("SELECT guid FROM {table} WHERE guid IS NOT NULL"))?;
        let guids = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        guids.into_iter().collect()
    };
    let metadata_w = wpos("metadata");
    let primary_guids = psf_guard_frames::frame_derivatives::primary_light_guids(tx)?;
    // Plans the source sent: their counts came with them.
    let source_plans: HashSet<i64> = plan_map.values().copied().collect();
    // A catalog PSF Guard keeps records in, rather than a rig's plain
    // Target Scheduler copy, records the rows adoption moves.
    let keeps_records: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table'
             AND name LIKE 'psf!_guard!_%' ESCAPE '!')",
        [],
        |row| row.get(0),
    )?;
    let mut adoptable = AdoptableRows::build(
        &dest_map,
        &source_guids,
        &primary_guids,
        tgt_w,
        acquired_date_w,
        metadata_w,
        wpos("filtername"),
    );

    let insert_sql = format!(
        "INSERT INTO {} ({}) VALUES ({})",
        table,
        quoted(&write_cols),
        write_cols.iter().map(|_| "?").collect::<Vec<_>>().join(",")
    );
    let update_sql = format!(
        "UPDATE {} SET {} WHERE Id=?",
        table,
        write_cols
            .iter()
            .map(|c| format!("\"{}\"=?", c))
            .collect::<Vec<_>>()
            .join(",")
    );
    let mut ins_stmt = tx.prepare(&insert_sql)?;
    let mut upd_stmt = tx.prepare(&update_sql)?;

    let mut id_map: HashMap<i64, i64> = HashMap::new();
    let src_sql = format!("SELECT {} FROM {}", quoted(&cols_str(&cols)), table);
    let mut src_stmt = src.prepare(&src_sql)?;
    let ncols = cols.len();
    let mut rows = src_stmt.query([])?;
    while let Some(row) = rows.next()? {
        let all_vals: Vec<Value> = (0..ncols)
            .map(|i| row.get::<_, Value>(i))
            .collect::<rusqlite::Result<_>>()?;
        let src_id = match as_i64(&all_vals[id_pos]) {
            Some(n) => n,
            None => continue,
        };
        let src_proj = as_i64(&all_vals[proj_pos]);
        // A frame whose own project is left out, but whose target arrives
        // (its project arrives, or it was moved here), arrives with the
        // target, under the target's project here.
        let src_target = tgt_pos.and_then(|position| as_i64(&all_vals[position]));
        let project_allowed = allowed_project_ids
            .is_none_or(|allowed| src_proj.is_some_and(|project| allowed.contains(&project)));
        let deleted_here = src_proj.is_some_and(|project| left_out_projects.contains(&project));
        let follows_target = match (project_allowed || !deleted_here, src_target) {
            (false, Some(source_target)) => match moved_targets.get(&source_target) {
                Some(project) => Some(*project),
                None => match tgt_map.get(&source_target) {
                    Some(target) => destination_project(tx, *target, &mut target_projects)?,
                    None => None,
                },
            },
            _ => None,
        };
        if !project_allowed && follows_target.is_none() {
            continue;
        }
        let guid = match &all_vals[guid_pos] {
            Value::Text(g) if !g.is_empty() => g.clone(),
            _ => continue,
        };
        if src_dups.contains(&guid) || dest_dups.contains(&guid) {
            summary.acquiredimage.skipped += 1;
            summary
                .changes
                .push(format!("skip acquiredimage {} (ambiguous guid)", guid));
            continue;
        }
        if removed.contains(&guid) {
            summary.acquiredimage.skipped += 1;
            summary
                .changes
                .push(format!("skip acquiredimage {guid} (removed here)"));
            continue;
        }

        let mut write_values: Vec<Value> = write_idx.iter().map(|&i| all_vals[i].clone()).collect();
        // A light renamed here keeps its name while the source sends the
        // one it had before (#1020).
        if let (Some(index), Some(renamed)) = (metadata_w, renamed.get(&guid))
            && let Value::Text(incoming) = &write_values[index]
            && let Some(metadata) =
                psf_guard_frames::renamed_lights::synced_metadata(tx, &guid, renamed, incoming)?
        {
            write_values[index] = Value::Text(metadata);
        }
        // projectId/targetId are required FKs: skip the row if either parent
        // wasn't pulled, rather than retaining a source id that points at an
        // unrelated destination row.
        let project_mapped = match follows_target {
            Some(project) => {
                write_values[proj_w] = Value::Integer(project);
                true
            }
            None => remap_fk_checked(&mut write_values, Some(proj_w), proj_map),
        };
        if !project_mapped || !remap_fk_checked(&mut write_values, Some(tgt_w), tgt_map) {
            summary.acquiredimage.skipped += 1;
            summary
                .changes
                .push(format!("skip acquiredimage {} (unmapped parent)", guid));
            continue;
        }
        // exposureId is a soft reference to exposureplan.Id; if unmatched, write
        // 0 (the "no plan" sentinel) — never retain the source id.
        if let Some(p) = expo_w
            && let Value::Integer(src_plan) = write_values[p]
        {
            write_values[p] = Value::Integer(plan_map.get(&src_plan).copied().unwrap_or(0));
        }
        let project_id = as_i64(&write_values[proj_w])
            .ok_or_else(|| anyhow!("acquiredimage.projectId is not an integer"))?;
        let target_id = as_i64(&write_values[tgt_w])
            .ok_or_else(|| anyhow!("acquiredimage.targetId is not an integer"))?;
        let acquired_date = acquired_date_w.and_then(|position| as_i64(&write_values[position]));

        match dest_map.get(&guid) {
            Some((dest_id, cur_vals)) => {
                id_map.insert(src_id, *dest_id);
                if preserve_metadata
                    && !file_discovery_identity_changed(&write_cols, &write_values, cur_vals)
                    && let Some(index) = metadata_w
                {
                    write_values[index] =
                        merge_owned_metadata(&write_values[index], &cur_vals[index]);
                }
                let dest_grade = as_i64(&cur_vals[grade_w]).unwrap_or(0);
                if dest_grade != 0 || preserve_grades.is_some_and(|guids| guids.contains(&guid)) {
                    // Preserve local decisions, including an edited reset to Pending.
                    write_values[grade_w] = cur_vals[grade_w].clone();
                    if let Some(rp) = reason_w {
                        write_values[rp] = cur_vals[rp].clone();
                    }
                    summary.grade_preserved += 1;
                } else if as_i64(&write_values[grade_w]).unwrap_or(0) != 0 {
                    // Local Pending adopts the telescope's (non-Pending) grade.
                    summary.grade_filled += 1;
                }

                if values_equal(&write_values, cur_vals) {
                    summary.acquiredimage.unchanged += 1;
                } else {
                    let discovery_identity_changed =
                        file_discovery_identity_changed(&write_cols, &write_values, cur_vals);
                    let mut p: Vec<&dyn ToSql> =
                        write_values.iter().map(|v| v as &dyn ToSql).collect();
                    let did = *dest_id;
                    p.push(&did);
                    upd_stmt.execute(p.as_slice())?;
                    summary.acquiredimage.updated += 1;
                    if discovery_identity_changed {
                        summary.changed_acquiredimages.push(ChangedAcquiredImage {
                            id: did,
                            project_id,
                            target_id,
                            acquired_date,
                        });
                    }
                    summary
                        .changes
                        .push(format!("update acquiredimage {}", guid));
                }
            }
            None => {
                let basename =
                    metadata_w.and_then(|position| metadata_basename(&write_values[position]));
                let by_name = basename
                    .as_deref()
                    .and_then(|basename| adoptable.take(target_id, basename, acquired_date));
                // The raw frame behind a light first catalogued from its
                // calibrated copy: that light takes the raw over.
                let mut took_raw = false;
                let adopted = by_name.or_else(|| {
                    let Value::Text(metadata) = &write_values[metadata_w?] else {
                        return None;
                    };
                    let identity = psf_guard_frames::frame_derivatives::light_identity(
                        metadata,
                        acquired_date,
                        None,
                        None,
                    );
                    let row = adoptable.take_calibrated(target_id, &identity)?;
                    took_raw = true;
                    Some(row)
                });
                // A row PSF Guard minted for this frame in another target.
                let adopted = adopted.or_else(|| {
                    let Value::Text(metadata) = &write_values[metadata_w?] else {
                        return None;
                    };
                    let identity = psf_guard_frames::frame_derivatives::light_identity(
                        metadata,
                        acquired_date,
                        wpos("filtername").and_then(|position| text_of(&write_values[position])),
                        None,
                    );
                    adoptable.take_elsewhere(
                        &dest_map,
                        basename.as_deref()?,
                        acquired_date,
                        &identity,
                    )
                });
                if let Some((dest_id, cur_vals)) = adopted {
                    // The destination already holds this frame under a guid
                    // of its own making. Update that row rather than insert a
                    // twin: it takes the telescope's guid and capture fields,
                    // and keeps a grade someone already gave it here.
                    let old_guid = match &cur_vals[guid_w] {
                        Value::Text(g) => g.clone(),
                        _ => String::new(),
                    };
                    id_map.insert(src_id, dest_id);
                    if tracks_ts_grades {
                        crate::ts_sync::seed_imported_grade(
                            tx,
                            &guid,
                            as_i64(&write_values[grade_w]).unwrap_or(0),
                            reason_w.and_then(|index| match &write_values[index] {
                                Value::Text(reason) => Some(reason.as_str()),
                                _ => None,
                            }),
                        )?;
                    }
                    if preserve_metadata
                        && !took_raw
                        && let Some(index) = metadata_w
                    {
                        write_values[index] =
                            merge_owned_metadata(&write_values[index], &cur_vals[index]);
                    }
                    let dest_grade = as_i64(&cur_vals[grade_w]).unwrap_or(0);
                    if dest_grade != 0 {
                        write_values[grade_w] = cur_vals[grade_w].clone();
                        if let Some(rp) = reason_w {
                            write_values[rp] = cur_vals[rp].clone();
                        }
                        summary.grade_preserved += 1;
                    } else if as_i64(&write_values[grade_w]).unwrap_or(0) != 0 {
                        summary.grade_filled += 1;
                    }
                    let mut p: Vec<&dyn ToSql> =
                        write_values.iter().map(|v| v as &dyn ToSql).collect();
                    p.push(&dest_id);
                    upd_stmt.execute(p.as_slice())?;
                    // The row left the exposure plan it was counted in. A
                    // plan the source sent has the source's count already.
                    if let Some(position) = expo_w
                        && let (Some(old_plan), Some(new_plan)) =
                            (as_i64(&cur_vals[position]), as_i64(&write_values[position]))
                        && old_plan > 0
                        && old_plan != new_plan
                        && !source_plans.contains(&old_plan)
                    {
                        tx.execute(
                            "UPDATE exposureplan SET acquired = acquired - 1
                             WHERE Id = ?1 AND acquired > 0",
                            [old_plan],
                        )?;
                    }
                    // A row taken from another target is recorded as
                    // merged, so Merge imported copies can delete the target
                    // it leaves empty, and a peer's copy of the old row does
                    // not come back.
                    let old_target = as_i64(&cur_vals[tgt_w]);
                    if keeps_records && old_target != Some(target_id) && !old_guid.is_empty() {
                        let file_name = metadata_w
                            .and_then(|position| metadata_file_identity(&cur_vals[position]))
                            .map(|(file_name, _, _)| file_name)
                            .unwrap_or_default();
                        psf_guard_frames::renamed_lights::record_merged(
                            tx,
                            &old_guid,
                            dest_id,
                            &guid,
                            &file_name,
                            old_target,
                            psf_guard_frames::renamed_lights::now(),
                        )?;
                    }
                    psf_guard_frames::frame_derivatives::rename_light_guid(tx, &old_guid, &guid)?;
                    if took_raw {
                        psf_guard_frames::frame_derivatives::release_primary(tx, &guid)?;
                    }
                    summary.acquiredimage.updated += 1;
                    summary.adopted += 1;
                    summary.changed_acquiredimages.push(ChangedAcquiredImage {
                        id: dest_id,
                        project_id,
                        target_id,
                        acquired_date,
                    });
                    summary.changes.push(format!(
                        "adopt acquiredimage {guid} (was local row {old_guid})"
                    ));
                    continue;
                }
                ins_stmt.execute(params_from_iter(write_values.iter()))?;
                let dest_id = tx.last_insert_rowid();
                if tracks_ts_grades {
                    crate::ts_sync::seed_imported_grade(
                        tx,
                        &guid,
                        as_i64(&write_values[grade_w]).unwrap_or(0),
                        reason_w.and_then(|index| match &write_values[index] {
                            Value::Text(reason) => Some(reason.as_str()),
                            _ => None,
                        }),
                    )?;
                }
                id_map.insert(src_id, dest_id);
                summary.acquiredimage.inserted += 1;
                summary.changed_acquiredimages.push(ChangedAcquiredImage {
                    id: dest_id,
                    project_id,
                    target_id,
                    acquired_date,
                });
                summary
                    .changes
                    .push(format!("insert acquiredimage {}", guid));
            }
        }
    }

    Ok(id_map)
}

/// Upsert per-project rule weights (no guid; matched by `(projectId, name)`).
fn upsert_ruleweights(
    src: &Connection,
    tx: &Transaction,
    proj_map: &HashMap<i64, i64>,
    counts: &mut TableCounts,
    changes: &mut Vec<String>,
) -> Result<()> {
    let mut src_stmt = src.prepare("SELECT name, weight FROM ruleweight WHERE projectid = ?1")?;
    for (src_proj, dest_proj) in proj_map {
        let mut dest_existing: HashMap<String, (i64, f64)> = HashMap::new();
        {
            let mut ds =
                tx.prepare("SELECT Id, name, weight FROM ruleweight WHERE projectid = ?1")?;
            let mut rows = ds.query(params![dest_proj])?;
            while let Some(r) = rows.next()? {
                dest_existing.insert(r.get::<_, String>(1)?, (r.get(0)?, r.get(2)?));
            }
        }
        let mut rows = src_stmt.query(params![src_proj])?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(0)?;
            let weight: f64 = r.get(1)?;
            match dest_existing.get(&name) {
                Some((id, w)) => {
                    if (*w - weight).abs() < f64::EPSILON {
                        counts.unchanged += 1;
                    } else {
                        tx.execute(
                            "UPDATE ruleweight SET weight=?1 WHERE Id=?2",
                            params![weight, id],
                        )?;
                        counts.updated += 1;
                        changes.push(format!("update ruleweight {}", name));
                    }
                }
                None => {
                    tx.execute(
                        "INSERT INTO ruleweight (name, weight, projectid) VALUES (?1,?2,?3)",
                        params![name, weight, dest_proj],
                    )?;
                    counts.inserted += 1;
                    changes.push(format!("insert ruleweight {}", name));
                }
            }
        }
    }
    Ok(())
}

/// Copy imagedata BLOBs for pulled images (insert-only; blobs are immutable).
///
/// An acquired image can hold several ImageData records (one per `tag`), so the
/// match is per `(acquiredimageid, tag)` — a destination already holding one tag
/// still receives any other tags it's missing. In dry-run mode rows are counted
/// (with sizes) but nothing is written.
fn copy_imagedata(
    src: &Connection,
    tx: &Transaction,
    img_map: &HashMap<i64, i64>,
    counts: &mut TableCounts,
    bytes: &mut u64,
    dry_run: bool,
) -> Result<()> {
    // One pass over each side instead of two point queries per image. The
    // Target Scheduler schema has no index on imagedata.acquiredimageid, so
    // the per-image lookups were each a full scan of the destination's blob
    // table — quadratic, measured at 162 s of "comparing" for a 6.5k-row
    // merge preview whose bundle carried no thumbnails at all.
    let source_rows: i64 = src.query_row("SELECT COUNT(*) FROM imagedata", [], |r| r.get(0))?;
    if source_rows == 0 {
        return Ok(());
    }

    // Tags already present at the destination, keyed by image, one scan.
    let mut existing: HashMap<i64, HashSet<Option<String>>> = HashMap::new();
    {
        let mut stmt = tx.prepare("SELECT acquiredimageid, tag FROM imagedata")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(image_id) = r.get::<_, Option<i64>>(0)? {
                existing.entry(image_id).or_default().insert(r.get(1)?);
            }
        }
    }
    let tag_exists = |dest_img: i64, tag: &Option<String>| {
        existing
            .get(&dest_img)
            .is_some_and(|tags| tags.contains(tag))
    };

    if dry_run {
        let mut stmt =
            src.prepare("SELECT acquiredimageid, tag, LENGTH(imagedata) FROM imagedata")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let source_image: Option<i64> = r.get(0)?;
            let Some(&dest_img) = source_image.and_then(|id| img_map.get(&id)) else {
                continue;
            };
            let tag: Option<String> = r.get(1)?;
            if tag_exists(dest_img, &tag) {
                counts.unchanged += 1;
            } else {
                counts.inserted += 1;
                *bytes += r.get::<_, i64>(2).unwrap_or(0).max(0) as u64;
            }
        }
        return Ok(());
    }

    let mut ins_stmt = tx.prepare(
        "INSERT INTO imagedata (tag, imagedata, acquiredimageid, width, height) VALUES (?1,?2,?3,?4,?5)",
    )?;
    let mut stmt =
        src.prepare("SELECT acquiredimageid, tag, imagedata, width, height FROM imagedata")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let source_image: Option<i64> = r.get(0)?;
        let Some(&dest_img) = source_image.and_then(|id| img_map.get(&id)) else {
            continue;
        };
        let tag: Option<String> = r.get(1)?;
        if tag_exists(dest_img, &tag) {
            counts.unchanged += 1;
            continue;
        }
        let blob: Option<Vec<u8>> = r.get(2)?;
        let width = r.get::<_, i64>(3).unwrap_or(0);
        let height = r.get::<_, i64>(4).unwrap_or(0);
        *bytes += blob.as_ref().map(|b| b.len() as u64).unwrap_or(0);
        ins_stmt.execute(params![tag, blob, dest_img, width, height])?;
        counts.inserted += 1;
    }
    Ok(())
}

/// Compute the set of source row Ids in `table` whose `fk_col` is in `parents`.
pub(super) fn child_ids(
    src: &Connection,
    table: &str,
    fk_col: &str,
    parents: &HashSet<i64>,
) -> Result<HashSet<i64>> {
    let mut set = HashSet::new();
    let mut stmt = src.prepare(&format!("SELECT Id, \"{}\" FROM {}", fk_col, table))?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let fk: Option<i64> = r.get(1)?;
        if let Some(fk) = fk
            && parents.contains(&fk)
        {
            set.insert(id);
        }
    }
    Ok(set)
}

/// The source templates that `plans` use, or that any plan uses when
/// `plans` is `None`.
fn used_template_ids(src: &Connection, plans: Option<&HashSet<i64>>) -> Result<HashSet<i64>> {
    let mut stmt = src.prepare(
        "SELECT Id, exposureTemplateId FROM exposureplan WHERE exposureTemplateId IS NOT NULL",
    )?;
    let mut used = HashSet::new();
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let plan: i64 = row.get(0)?;
        if plans.is_none_or(|plans| plans.contains(&plan))
            && let Some(template) = as_i64(&row.get::<_, Value>(1)?)
        {
            used.insert(template);
        }
    }
    Ok(used)
}

/// Templates deleted here stay deleted: the source's copy is left out,
/// like a project deleted here. A copy under another GUID is found by its
/// settings, as the template upsert finds it, and the deletion record
/// takes that GUID so it reaches the copy too. When a plan this sync sends
/// uses one, the template comes back instead and its deletion record goes,
/// since the plan cannot arrive without it. `needed` lists the source
/// templates those plans use. `quiet` leaves out the change line for each
/// template left out, for the automatic capture import.
fn leave_out_removed_templates(
    src: &Connection,
    tx: &Transaction,
    scope: Option<HashSet<i64>>,
    needed: &HashSet<i64>,
    quiet: bool,
    changes: &mut Vec<String>,
) -> Result<Option<HashSet<i64>>> {
    use psf_guard_frames::commands::template_removal::{
        adopt, forget, removed_templates, select_list, settings_key, sync_guid, template_columns,
    };
    let removed = removed_templates(tx)?;
    if removed.guids.is_empty() {
        return Ok(scope);
    }
    // Settings compare only when the source has every column the keys
    // were made from.
    let columns = template_columns(tx)?;
    let by_settings = !removed.keys.is_empty()
        && columns
            .iter()
            .all(|column| psf_stacking::ts_schema::has_column(src, "exposuretemplate", column));
    let mut here = HashSet::new();
    if by_settings {
        let mut statement = tx.prepare("SELECT guid FROM exposuretemplate")?;
        for guid in statement.query_map([], |row| row.get::<_, Option<String>>(0))? {
            here.extend(sync_guid(guid?.as_deref()));
        }
    }
    let settings = if by_settings {
        format!(", {}", select_list(&columns))
    } else {
        String::new()
    };
    let mut statement = src.prepare(&format!(
        "SELECT Id, guid, name{settings} FROM exposuretemplate"
    ))?;
    let mut rows = statement.query([])?;
    let mut kept = HashSet::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        if !scope.as_ref().is_none_or(|scope| scope.contains(&id)) {
            continue;
        }
        let guid = sync_guid(row.get::<_, Option<String>>(1)?.as_deref());
        let name = row.get::<_, Option<String>>(2)?.unwrap_or_default();
        let record = match &guid {
            Some(guid) if removed.guids.contains(guid) => Some(guid.clone()),
            _ if by_settings && guid.as_ref().is_none_or(|guid| !here.contains(guid)) => {
                let values = (0..columns.len())
                    .map(|index| row.get::<_, Value>(index + 3))
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                removed.keys.get(&settings_key(&columns, &values)).cloned()
            }
            _ => None,
        };
        let Some(record) = record else {
            kept.insert(id);
            continue;
        };
        if needed.contains(&id) {
            forget(tx, &record)?;
            changes.push(format!(
                "bring back exposuretemplate \"{name}\": deleted in this catalog, but a plan from the source uses it"
            ));
            kept.insert(id);
            continue;
        }
        if let Some(guid) = guid.filter(|guid| guid != &record) {
            adopt(tx, &record, &guid)?;
        }
        if !quiet {
            changes.push(format!(
                "leave out exposuretemplate \"{name}\": deleted in this catalog"
            ));
        }
    }
    Ok(Some(kept))
}

/// Which exposure templates a structure sync sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemplateScope {
    /// Every template: a merge mirrors its source, so Planning can offer
    /// each one.
    All,
    /// Only the templates the sent plans use: a planning push. N.I.N.A.
    /// lists every template a rig's database has, and a template a catalog
    /// made for imported frames would only add clutter there.
    UsedByPlans,
}

/// Structure sync result plus the FK maps needed by acquired-image syncing.
pub(super) struct StructureSync {
    pub exposuretemplate: TableCounts,
    pub project: TableCounts,
    pub ruleweight: TableCounts,
    pub target: TableCounts,
    pub exposureplan: TableCounts,
    pub project_map: HashMap<i64, i64>,
    pub target_map: HashMap<i64, i64>,
    pub plan_map: HashMap<i64, i64>,
    /// Source project ids selected by a project filter, less projects
    /// deleted here. `None` means all.
    pub selected_project_ids: Option<HashSet<i64>>,
    /// GUIDs of the destination projects deleted because the source
    /// catalog deleted them.
    pub deleted_project_guids: Vec<String>,
    /// GUIDs of the destination templates deleted because the source
    /// catalog deleted them.
    pub deleted_template_guids: Vec<String>,
    /// Source targets of a project deleted here that a person moved here
    /// to a project that stays: source target Id to destination project Id.
    /// They and their frames arrive under that project.
    pub moved_targets: HashMap<i64, i64>,
    /// Source projects left out because they were deleted here. A frame of
    /// one whose target arrives follows its target; a frame of a project a
    /// name filter left out does not.
    pub left_out_projects: HashSet<i64>,
}

/// What [`sync_structure`] copies: the projects a name filter selects (all
/// when `None`), the plan progress columns the source must not overwrite,
/// whether existing destination rows keep their values, and which
/// templates.
pub(super) struct StructureScope<'a> {
    pub project_filter: Option<&'a str>,
    pub excluded_plan_counts: &'a [&'a str],
    pub preserve_existing: bool,
    pub templates: TemplateScope,
}

/// is true, existing destination `acquired`/`accepted` counts stay unchanged
/// Sync scheduler planning structure in FK order.
///
/// `excluded_plan_counts` names exposureplan progress columns the source must
/// not overwrite. A planning push excludes both `acquired` and `accepted`
/// (the telescope owns its progress; new plans start at zero). A telescope
/// pull keeps `acquired` (capture counts are the telescope's) but excludes
/// `accepted`: local grading decisions win in the merge, so the counter is
/// recomputed from the merged grades afterwards — copying the telescope's
/// value would fight that reconciliation on every re-pull.
///
/// Projects the source catalog deleted are deleted in the destination when
/// nothing was captured for them there. `destination` says whether the
/// sync may also record that deletion as a tombstone (a PSF Guard catalog)
/// or must write no PSF Guard table (a rig's Target Scheduler database).
pub(super) fn sync_structure(
    src: &Connection,
    tx: &Transaction,
    scope: StructureScope<'_>,
    deletions: SourceDeletionContext<'_>,
    changes: &mut Vec<String>,
) -> Result<StructureSync> {
    let StructureScope {
        project_filter,
        excluded_plan_counts,
        preserve_existing,
        templates,
    } = scope;
    let destination = deletions.destination;
    let now = psf_guard_frames::commands::project_removal::unix_now();
    // Deletions the source allowed back, allowed back here too. First, so a
    // project allowed back here comes back in this same sync.
    apply_source_deletions(
        src,
        tx,
        project_filter,
        deletions,
        DeletionPhase::AllowBack,
        now,
        changes,
    )?;
    let included_projects: Option<HashSet<i64>> = match project_filter {
        Some(sub) => {
            let mut stmt = src.prepare("SELECT Id FROM project WHERE name LIKE ?1")?;
            let ids: HashSet<i64> = stmt
                .query_map(params![format!("%{}%", sub)], |r| r.get::<_, i64>(0))?
                .collect::<rusqlite::Result<_>>()?;
            Some(ids)
        }
        None => None,
    };
    // Projects deleted here stay deleted. They are left out as a project
    // filter leaves projects out, with their targets, plans and frames,
    // without a skip line for each row. A pull a person runs says once
    // which projects it left out; the automatic one does not.
    let removed = psf_guard_frames::commands::project_removal::removed_project_guids(tx)?;
    let mut left_out: Vec<(String, i64)> = Vec::new();
    let included_projects = if removed.is_empty() {
        included_projects
    } else {
        let mut statement = src.prepare("SELECT Id, guid, name FROM project")?;
        let mut kept = HashSet::new();
        for row in statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })? {
            let (id, guid, name) = row?;
            if !included_projects
                .as_ref()
                .is_none_or(|included| included.contains(&id))
            {
                continue;
            }
            let deleted = guid
                .as_deref()
                .map(|guid| guid.trim().to_ascii_lowercase())
                .filter(|guid| removed.contains(guid));
            match deleted {
                None => {
                    kept.insert(id);
                }
                Some(guid) => {
                    left_out.push((guid, id));
                    if !preserve_existing {
                        changes.push(format!(
                            "leave out project \"{}\": deleted in this catalog (Allow again in the Library lets it back)",
                            name.unwrap_or_default()
                        ));
                    }
                }
            }
        }
        Some(kept)
    };
    // Targets a person moved here from a project deleted here to one that
    // stays: the source still lists them under the deleted project. They
    // arrive under their project here, with their plans and frames.
    let moved = moved_targets(src, tx, &left_out, &removed)?;
    let moved_ids: HashSet<i64> = moved.keys().copied().collect();
    let included_targets: Option<HashSet<i64>> = match &included_projects {
        Some(projs) => Some(child_ids(src, "target", "projectid", projs)?),
        None => None,
    };
    // A frame of a left-out project whose target is under a project that
    // arrives, or was moved here, arrives with its target: it is never
    // recorded as removed.
    let mut live_targets = moved_ids.clone();
    live_targets.extend(included_targets.iter().flatten().copied());
    for (guid, source_project) in &left_out {
        // Deleted projects lists a deletion once a sync has left it out.
        psf_guard_frames::commands::project_removal::mark_left_out(tx, guid, now)?;
        // The frames of a deleted project that still arrive from a rig:
        // an upload or import of their files is skipped as removed. They
        // are read again only when the source's frames for it changed.
        if destination == SyncDestination::Catalog {
            let signature = left_out_signature(src, *source_project, &live_targets)?;
            psf_guard_frames::commands::project_removal::add_left_out_frames(
                tx,
                guid,
                &signature,
                || left_out_frames(src, tx, *source_project, &live_targets),
                now,
            )?;
        }
    }
    let included_plans: Option<HashSet<i64>> = match &included_targets {
        Some(tgts) => {
            let mut targets = tgts.clone();
            targets.extend(moved_ids.iter().copied());
            Some(child_ids(src, "exposureplan", "targetid", &targets)?)
        }
        None => None,
    };

    // Templates are profile-scoped; see [`TemplateScope`].
    let needed_templates = used_template_ids(src, included_plans.as_ref())?;
    let used_templates = match templates {
        TemplateScope::All => None,
        TemplateScope::UsedByPlans => Some(needed_templates.clone()),
    };
    let used_templates = leave_out_removed_templates(
        src,
        tx,
        used_templates,
        &needed_templates,
        preserve_existing,
        changes,
    )?;
    // Templates the destination repeats are merged first, so a source
    // template finds the one kept.
    // The copy kept is the one with a GUID this sync sends, so it keeps
    // matching by GUID.
    let merged_templates = psf_guard_frames::template_repeats::merge_repeated(
        tx,
        &source_guids(src, "exposuretemplate", used_templates.as_ref())?,
    )?;
    if !merged_templates.is_empty() {
        tracing::info!(
            templates = merged_templates.len(),
            "merged repeated exposure templates in the sync destination"
        );
    }
    for merged in &merged_templates {
        changes.push(format!(
            "merge exposuretemplate \"{}\" #{} into #{} ({} plans moved)",
            merged.name, merged.removed_id, merged.kept_id, merged.plans
        ));
    }
    let tmpl = upsert_guid_table(
        src,
        tx,
        GuidTable {
            table: "exposuretemplate",
            fk_remaps: &[],
            allowed_src_ids: used_templates.as_ref(),
            preserve_on_update_zero_on_insert: &[],
        },
        preserve_existing,
        changes,
    )?;
    let mut template_counts = tmpl.counts;
    template_counts.deleted = merged_templates.len();
    let tmpl_map = tmpl.id_map;

    let proj = upsert_guid_table(
        src,
        tx,
        GuidTable {
            table: "project",
            fk_remaps: &[],
            allowed_src_ids: included_projects.as_ref(),
            preserve_on_update_zero_on_insert: &[],
        },
        preserve_existing,
        changes,
    )?;
    let proj_map = proj.id_map;

    let mut ruleweight = TableCounts::default();
    if !preserve_existing {
        upsert_ruleweights(src, tx, &proj_map, &mut ruleweight, changes)?;
    }

    let tgt = upsert_guid_table(
        src,
        tx,
        GuidTable {
            table: "target",
            fk_remaps: &[("projectid", &proj_map)],
            allowed_src_ids: included_targets.as_ref(),
            preserve_on_update_zero_on_insert: &[],
        },
        preserve_existing,
        changes,
    )?;
    let mut tgt_map = tgt.id_map;
    let mut target_counts = tgt.counts;
    // Moved targets keep their project here: one pass for each destination
    // project, mapping their source project to it.
    let mut by_project: HashMap<i64, (HashSet<i64>, HashMap<i64, i64>)> = HashMap::new();
    for (target, (source_project, project)) in &moved {
        let group = by_project.entry(*project).or_default();
        group.0.insert(*target);
        group.1.insert(*source_project, *project);
    }
    for (targets, project_map) in by_project.values() {
        let moved_upsert = upsert_guid_table(
            src,
            tx,
            GuidTable {
                table: "target",
                fk_remaps: &[("projectid", project_map)],
                allowed_src_ids: Some(targets),
                preserve_on_update_zero_on_insert: &[],
            },
            preserve_existing,
            changes,
        )?;
        tgt_map.extend(moved_upsert.id_map);
        target_counts.inserted += moved_upsert.counts.inserted;
        target_counts.updated += moved_upsert.counts.updated;
        target_counts.unchanged += moved_upsert.counts.unchanged;
        target_counts.skipped += moved_upsert.counts.skipped;
    }

    let plan = upsert_guid_table(
        src,
        tx,
        GuidTable {
            table: "exposureplan",
            fk_remaps: &[("targetid", &tgt_map), ("exposureTemplateId", &tmpl_map)],
            allowed_src_ids: included_plans.as_ref(),
            preserve_on_update_zero_on_insert: excluded_plan_counts,
        },
        preserve_existing,
        changes,
    )?;

    // Projects the source deleted, deleted here too when nothing was
    // captured for them here. Last: a target the source moved out of such
    // a project is already under its new project, with its Id.
    let deleted = apply_source_deletions(
        src,
        tx,
        project_filter,
        deletions,
        DeletionPhase::Delete {
            arriving: &tgt_map.values().copied().collect(),
        },
        now,
        changes,
    )?;
    // Templates the source deleted, deleted here too when no plan here
    // uses them. After the plans, so a plan the source moved to another
    // template no longer counts against this one. Templates belong to no
    // project, so a sync limited to some projects deletes none.
    let deleted_templates = if project_filter.is_none() {
        psf_guard_frames::commands::template_removal::apply_source_deletions(
            src,
            tx,
            destination == SyncDestination::Catalog,
            deletions.rules.previewed.as_ref(),
            changes,
        )?
    } else {
        Vec::new()
    };
    template_counts.deleted += deleted_templates.len();
    let mut project = proj.counts;
    project.deleted = deleted.projects;
    let mut target = target_counts;
    target.deleted = deleted.targets;
    let mut exposureplan = plan.counts;
    exposureplan.deleted = deleted.exposure_plans;
    Ok(StructureSync {
        exposuretemplate: template_counts,
        project,
        ruleweight,
        target,
        exposureplan,
        project_map: proj_map,
        target_map: tgt_map,
        plan_map: plan.id_map,
        selected_project_ids: included_projects,
        deleted_project_guids: deleted.guids,
        deleted_template_guids: deleted_templates,
        moved_targets: moved
            .into_iter()
            .map(|(target, (_, project))| (target, project))
            .collect(),
        left_out_projects: left_out.iter().map(|(_, project)| *project).collect(),
    })
}

/// What a sync deleted because the source catalog deleted the projects.
#[derive(Debug, Default)]
struct SourceDeletions {
    projects: usize,
    targets: usize,
    exposure_plans: usize,
    /// The deleted projects' GUIDs.
    guids: Vec<String>,
}

fn exposures(count: usize) -> String {
    if count == 1 {
        "1 exposure".into()
    } else {
        format!("{count} exposures")
    }
}

/// Apply the source catalog's tombstones to the destination.
///
/// - A project the source deleted, and has not allowed back, is deleted
///   here when nothing was captured for it here: no frames on the project
///   or its targets, and no removed rejects that Restore can bring back.
///   It stays, with a change line that says why, when it has frames here,
///   belongs to a collaboration, was allowed back here after the source
///   deleted it, or was not in the preview of a run limited to it.
/// - A deletion the source allowed back is allowed back here too, when it
///   was made here before that.
///
/// In a PSF Guard catalog a deletion is recorded as a tombstone; in a
/// Target Scheduler database only the rows go.
fn apply_source_deletions(
    src: &Connection,
    tx: &Transaction,
    project_filter: Option<&str>,
    context: SourceDeletionContext<'_>,
    phase: DeletionPhase<'_>,
    now: i64,
    changes: &mut Vec<String>,
) -> Result<SourceDeletions> {
    use psf_guard_frames::commands::project_removal::{self, SourceDeletionState};

    let mut deleted = SourceDeletions::default();
    let deletions = project_removal::source_deletions(src)?;
    if deletions.is_empty() || !psf_stacking::ts_schema::has_column(tx, "project", "guid") {
        return Ok(deleted);
    }
    let rules = context.rules;
    // A source that has the project again does not mean to delete it.
    let mut live_statement = src.prepare(
        "SELECT lower(trim(guid)) FROM project WHERE guid IS NOT NULL AND trim(guid) <> ''",
    )?;
    let live: HashSet<String> = live_statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let filter = project_filter.map(str::to_lowercase);
    let mut find = tx.prepare("SELECT Id FROM project WHERE lower(trim(guid)) = ?1")?;
    for deletion in deletions {
        let removed_at = match deletion.state {
            SourceDeletionState::AllowedBack { .. } if phase != DeletionPhase::AllowBack => {
                continue;
            }
            SourceDeletionState::Standing { .. } if phase == DeletionPhase::AllowBack => continue,
            SourceDeletionState::AllowedBack { allowed_back_at } => {
                if project_removal::follow_allow_back(tx, &deletion.guid, allowed_back_at)? > 0 {
                    changes.push(format!(
                        "allow project \"{}\" back: allowed back in the source catalog",
                        deletion.name
                    ));
                }
                continue;
            }
            SourceDeletionState::Standing { removed_at } => removed_at,
        };
        if live.contains(&deletion.guid) {
            continue;
        }
        // An id beyond i32 names no Target Scheduler project.
        let ids = find
            .query_map([&deletion.guid], |row| row.get::<_, i64>(0))?
            .filter_map(|id| id.map(|id| ProjectId::try_from(id).ok()).transpose())
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let id = match ids.as_slice() {
            [] => continue,
            [id] => *id,
            _ => {
                changes.push(format!(
                    "skip project \"{}\": deleted in the source catalog, but {} projects here have its GUID",
                    deletion.name,
                    ids.len()
                ));
                continue;
            }
        };
        let Some(plan) = project_removal::plan(tx, id, &rules.protected_frames)? else {
            continue;
        };
        if filter
            .as_deref()
            .is_some_and(|filter| !plan.name.to_lowercase().contains(filter))
        {
            continue;
        }
        let keep = |reason: String| {
            format!(
                "keep project \"{}\": deleted in the source catalog, but {reason}",
                plan.name
            )
        };
        if project_removal::allowed_back_after(tx, &deletion.guid, removed_at)? {
            changes.push(keep("it was allowed back here after that".into()));
            continue;
        }
        if plan.frames.total > 0 {
            changes.push(keep(format!(
                "it has {} here",
                exposures(plan.frames.total)
            )));
            continue;
        }
        // A target the source has under another project was moved there;
        // the upsert re-parented it here. One still here could not move.
        if let Some((target, target_id)) = unmoved_target(src, tx, id)? {
            let arrives = match phase {
                DeletionPhase::Delete { arriving } => arriving.contains(&target_id),
                DeletionPhase::AllowBack => false,
            };
            changes.push(keep(if arrives {
                format!("its target \"{target}\" still arrives from the source")
            } else {
                format!("its target \"{target}\" could not move to its project in the source")
            }));
            continue;
        }
        let rejects = project_removal::restorable_rejects(tx, id)?;
        if rejects > 0 {
            changes.push(keep(format!(
                "it has {} here that Restore can bring back",
                exposures(rejects).replacen("exposure", "removed exposure", 1)
            )));
            continue;
        }
        if rules.protected_projects.contains(&deletion.guid)
            || plan.protected_frames > 0
            || project_removal::reported_rejects(tx, id, &rules.protected_frames)? > 0
        {
            changes.push(keep("it belongs to a collaboration here".into()));
            continue;
        }
        if rules
            .previewed
            .as_ref()
            .is_some_and(|previewed| !previewed.contains(&deletion.guid))
        {
            changes.push(keep("it was not in the preview; preview again".into()));
            continue;
        }
        if let Some(reason) = &rules.held {
            changes.push(keep(reason.clone()));
            continue;
        }
        if context.destination == SyncDestination::Catalog {
            // Dated when the person deleted it, on that catalog's clock.
            project_removal::record_sync_deletion(tx, &plan, removed_at.unwrap_or(now))?;
        }
        project_removal::delete_project_rows(tx, &plan)?;
        deleted.guids.push(deletion.guid.clone());
        deleted.projects += 1;
        deleted.targets += plan.targets;
        deleted.exposure_plans += plan.exposure_plans;
        changes.push(format!(
            "delete project \"{}\": deleted in the source catalog",
            plan.name
        ));
    }
    Ok(deleted)
}

/// The project a destination target is under, cached in `known`.
fn destination_project(
    tx: &Transaction,
    target: i64,
    known: &mut HashMap<i64, Option<i64>>,
) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    if let Some(project) = known.get(&target) {
        return Ok(*project);
    }
    let project = tx
        .query_row(
            "SELECT projectid FROM target WHERE Id = ?1",
            [target],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();
    known.insert(target, project);
    Ok(project)
}

/// Which tombstone rules a call of [`apply_source_deletions`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeletionPhase<'a> {
    /// Follow the source's Allow again. First, so a project allowed back
    /// here comes back in the same sync.
    AllowBack,
    /// Delete what the source deleted. Last, after the targets are synced,
    /// so a target the source moved out of a deleted project is re-parented
    /// with its Id and the rows that refer to it, not deleted with it.
    /// `arriving` lists the destination targets this sync wrote: a project
    /// holding one stays, so no frame is written to a deleted target.
    Delete { arriving: &'a HashSet<i64> },
}

/// The name of a target of destination project `project_id` that the
/// source has under another project: the sync could not move it there.
fn unmoved_target(
    src: &Connection,
    tx: &Transaction,
    project_id: ProjectId,
) -> Result<Option<(String, i64)>> {
    if !psf_stacking::ts_schema::has_column(src, "target", "guid")
        || !psf_stacking::ts_schema::has_column(tx, "target", "guid")
    {
        return Ok(None);
    }
    let mut here = tx.prepare(
        "SELECT name, lower(trim(guid)), Id FROM target
         WHERE projectid = ?1 AND guid IS NOT NULL AND trim(guid) <> ''",
    )?;
    let targets = here
        .query_map([project_id], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut there =
        src.prepare("SELECT EXISTS(SELECT 1 FROM target WHERE lower(trim(guid)) = ?1)")?;
    for (name, guid, id) in targets {
        if there.query_row([&guid], |row| row.get::<_, bool>(0))? {
            return Ok(Some((name.unwrap_or(guid), id)));
        }
    }
    Ok(None)
}

/// The count and highest Id of a source project's frames, so a sync reads
/// the frames of a deleted project again only when they changed.
fn left_out_signature(
    src: &Connection,
    source_project: i64,
    live_targets: &HashSet<i64>,
) -> Result<String> {
    use sha2::{Digest, Sha256};
    let guid = if psf_stacking::ts_schema::has_column(src, "acquiredimage", "guid") {
        "guid"
    } else {
        "NULL"
    };
    let mut statement = src.prepare(&format!(
        "SELECT Id, {guid}, targetId FROM acquiredimage WHERE projectId = ?1 ORDER BY Id"
    ))?;
    let mut hasher = Sha256::new();
    let mut count = 0usize;
    let mut rows = statement.query([source_project])?;
    while let Some(row) = rows.next()? {
        if row
            .get::<_, Option<i64>>(2)?
            .is_some_and(|target| live_targets.contains(&target))
        {
            continue;
        }
        hasher.update(row.get::<_, i64>(0)?.to_le_bytes());
        hasher.update(
            row.get::<_, Option<String>>(1)?
                .unwrap_or_default()
                .as_bytes(),
        );
        hasher.update([0]);
        count += 1;
    }
    let digest: String = hasher
        .finalize()
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    Ok(format!("{count}:{digest}"))
}

/// Source targets of the projects left out as deleted here whose GUID this
/// catalog has under a project that stays: a person moved them there.
/// Source target Id to its source project Id and the destination project
/// Id.
fn moved_targets(
    src: &Connection,
    tx: &Transaction,
    left_out: &[(String, i64)],
    removed: &std::collections::BTreeSet<String>,
) -> Result<HashMap<i64, (i64, i64)>> {
    let mut moved = HashMap::new();
    if left_out.is_empty()
        || !psf_stacking::ts_schema::has_column(src, "target", "guid")
        || !psf_stacking::ts_schema::has_column(tx, "target", "guid")
    {
        return Ok(moved);
    }
    let mut targets = src.prepare("SELECT Id, guid FROM target WHERE projectid = ?1")?;
    let mut here = tx.prepare(
        "SELECT t.projectid, lower(trim(p.guid)) FROM target t JOIN project p ON p.Id = t.projectid
         WHERE lower(trim(t.guid)) = lower(trim(?1))",
    )?;
    for (_, source_project) in left_out {
        let rows = targets
            .query_map([source_project], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (target, guid) in rows {
            let Some(guid) = guid.filter(|guid| !guid.trim().is_empty()) else {
                continue;
            };
            let found = here
                .query_map([&guid], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if let [(project, project_guid)] = found.as_slice()
                && !project_guid
                    .as_ref()
                    .is_some_and(|project_guid| removed.contains(project_guid))
            {
                moved.insert(target, (*source_project, *project));
            }
        }
    }
    Ok(moved)
}

/// The frames a source has for one of its projects, as frame tombstones
/// record them: GUID and lower-case file name without its folder. Frames
/// with no file name are left out; an upload or import matches by name.
fn left_out_frames(
    src: &Connection,
    tx: &Transaction,
    source_project: i64,
    live_targets: &HashSet<i64>,
) -> Result<Vec<psf_guard_frames::commands::project_removal::LeftOutFrame>> {
    if !psf_stacking::ts_schema::has_column(src, "acquiredimage", "metadata") {
        return Ok(Vec::new());
    }
    let guid = if psf_stacking::ts_schema::has_column(src, "acquiredimage", "guid") {
        "guid"
    } else {
        "NULL"
    };
    let acquired_date = if psf_stacking::ts_schema::has_column(src, "acquiredimage", "acquireddate")
    {
        "acquireddate"
    } else {
        "NULL"
    };
    let mut statement = src.prepare(&format!(
        "SELECT {guid}, metadata, {acquired_date}, targetId FROM acquiredimage
         WHERE projectId = ?1 ORDER BY Id"
    ))?;
    let frames = statement
        .query_map([source_project], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<i64>>(2).ok().flatten(),
                row.get::<_, Option<i64>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        // A frame on a target that arrives arrives with it.
        .filter(|(_, _, _, target)| !target.is_some_and(|target| live_targets.contains(&target)))
        .map(|(guid, metadata, acquired_at, _)| (guid, metadata, acquired_at))
        .collect::<Vec<_>>();
    // Nor is a frame this catalog has, under any project, ever removed.
    let mut live = tx.prepare("SELECT EXISTS(SELECT 1 FROM acquiredimage WHERE guid = ?1)")?;
    let mut kept = Vec::with_capacity(frames.len());
    for frame in frames {
        if let Some(guid) = frame.0.as_deref().filter(|guid| !guid.is_empty())
            && live.query_row([guid], |row| row.get::<_, bool>(0))?
        {
            continue;
        }
        kept.push(frame);
    }
    let frames = kept;
    Ok(frames
        .into_iter()
        .filter_map(|(guid, metadata, acquired_at)| {
            let file_name = metadata
                .as_deref()
                .and_then(psf_guard_frames::commands::reject_archive::parse_filename_from_metadata)
                .filter(|name| !name.is_empty())?
                .to_lowercase();
            Some(psf_guard_frames::commands::project_removal::LeftOutFrame {
                guid: guid.filter(|guid| !guid.is_empty()),
                file_name,
                acquired_at,
            })
        })
        .collect())
}

/// Pull telescope structure + captures into the destination DB.
pub fn sync_pull(src: &Connection, dest: &Connection, opts: &PullOptions) -> Result<PullSummary> {
    require_pull_capable(src).context("source database")?;
    require_pull_capable(dest).context("destination database")?;

    // A dry run writes too, then rolls back.
    let tx = Transaction::new_unchecked(dest, TransactionBehavior::Immediate)?;
    let summary = sync_pull_in_transaction(src, &tx, opts)?;
    if opts.dry_run {
        tx.rollback()?;
    } else {
        tx.commit()?;
    }
    Ok(summary)
}

/// Import capture arrivals automatically. Existing planning and PSF Guard
/// analysis stay owned by the working catalog; explicit planning transfers
/// continue to use a reviewed preview. New structure is inserted so every
/// incoming capture can map its parent GUIDs.
pub fn sync_arrivals(
    src: &Connection,
    tx: &Transaction<'_>,
    dirty_grades: &HashSet<String>,
    deletions: &SourceDeletionRules,
) -> Result<PullSummary> {
    require_pull_capable(src)?;
    require_pull_capable(tx)?;
    let mut summary = PullSummary::default();
    let structure = sync_structure(
        src,
        tx,
        StructureScope {
            project_filter: None,
            excluded_plan_counts: &["accepted"],
            preserve_existing: true,
            templates: TemplateScope::All,
        },
        SourceDeletionContext {
            destination: SyncDestination::Catalog,
            rules: deletions,
        },
        &mut summary.changes,
    )?;
    summary.deleted_project_guids = structure.deleted_project_guids.clone();
    summary.deleted_template_guids = structure.deleted_template_guids.clone();
    upsert_acquired_images(src, tx, &structure, true, Some(dirty_grades), &mut summary)?;
    // Acquisition progress belongs to TS; accepted counts follow local grades.
    for (source_id, local_id) in structure.plan_map {
        let acquired: Option<i64> = src.query_row(
            "SELECT acquired FROM exposureplan WHERE Id=?1",
            [source_id],
            |r| r.get(0),
        )?;
        tx.execute(
            "UPDATE exposureplan SET acquired=?1 WHERE Id=?2 AND acquired IS NOT ?1",
            params![acquired, local_id],
        )?;
    }
    psf_stacking::db::reconcile_accepted_counts(tx)?;
    psf_stacking::db::record_rejection_times_where_kept(tx)?;
    Ok(summary)
}

/// Stage one full pull inside a transaction owned by the caller.
pub fn sync_pull_in_transaction(
    src: &Connection,
    tx: &Transaction<'_>,
    opts: &PullOptions,
) -> Result<PullSummary> {
    require_pull_capable(src).context("source database")?;
    require_pull_capable(tx).context("destination database")?;

    let mut summary = PullSummary::default();

    let structure = sync_structure(
        src,
        tx,
        StructureScope {
            project_filter: opts.project_filter.as_deref(),
            excluded_plan_counts: &["accepted"],
            preserve_existing: false,
            templates: TemplateScope::All,
        },
        SourceDeletionContext {
            destination: SyncDestination::Catalog,
            rules: &opts.deletions,
        },
        &mut summary.changes,
    )?;
    // 6. acquiredimage (grade fill-if-pending; remap proj/tgt/exposureId)
    let img_map = upsert_acquired_images(src, tx, &structure, false, None, &mut summary)?;
    summary.exposuretemplate = structure.exposuretemplate;
    summary.project = structure.project;
    summary.ruleweight = structure.ruleweight;
    summary.target = structure.target;
    summary.exposureplan = structure.exposureplan;
    summary.deleted_project_guids = structure.deleted_project_guids.clone();
    summary.deleted_template_guids = structure.deleted_template_guids.clone();

    // 7. imagedata (optional, heavy)
    if opts.with_image_data {
        copy_imagedata(
            src,
            tx,
            &img_map,
            &mut summary.imagedata,
            &mut summary.imagedata_bytes,
            opts.dry_run,
        )?;
        summary.imagedata_synced = true;
    }

    let calibration = psf_stacking::calibration::sync_library(src, tx)?;
    summary.calibration_rigs = TableCounts {
        inserted: calibration.rigs.inserted,
        updated: calibration.rigs.updated,
        unchanged: calibration.rigs.unchanged,
        skipped: 0,
        deleted: 0,
    };
    summary.calibration_rig_bindings = TableCounts {
        inserted: calibration.rig_bindings.inserted,
        updated: calibration.rig_bindings.updated,
        unchanged: calibration.rig_bindings.unchanged,
        skipped: 0,
        deleted: 0,
    };
    summary.calibration_frames = TableCounts {
        inserted: calibration.frames.inserted,
        updated: calibration.frames.updated,
        unchanged: calibration.frames.unchanged,
        skipped: calibration.frames.skipped,
        deleted: 0,
    };
    summary.calibration_grades = TableCounts {
        inserted: calibration.quality.inserted,
        updated: calibration.quality.updated,
        unchanged: calibration.quality.unchanged,
        skipped: 0,
        deleted: 0,
    };
    summary.calibration_choices = calibration.choices;
    if let Some(line) = calibration_choice_line(&calibration.choices) {
        // First, so a long list of entity lines cannot push it out.
        summary.changes.insert(0, line);
    }
    if let Some(line) = calibration_merge_line(&calibration) {
        summary.changes.insert(0, line);
    }

    // Pairings follow their lights, which match across catalogs by guid.
    let derivatives = psf_guard_frames::frame_derivatives::sync_records(src, tx)?;
    summary.frame_derivatives = TableCounts {
        inserted: derivatives.inserted,
        updated: derivatives.updated,
        unchanged: derivatives.unchanged,
        skipped: derivatives.skipped,
        deleted: 0,
    };

    // Pulled rows carry grades; the destination's plans must count them.
    // Runs inside the transaction so the server's remote-sync apply path
    // (which manages its own transaction) reconciles too.
    psf_stacking::db::reconcile_accepted_counts(tx)
        .context("reconciling exposure plan accepted counts")?;
    psf_stacking::db::record_rejection_times_where_kept(tx).context("dating rejected frames")?;

    Ok(summary)
}

/// The preview line for calibration choices a pull carries, when it carries
/// any: a Keep out or Use anyway made on the source changes which frames the
/// destination's masters take.
pub fn calibration_choice_line(
    choices: &psf_stacking::calibration::CalibrationChoiceCounts,
) -> Option<String> {
    if choices.total() == 0 {
        return None;
    }
    let mut parts = Vec::new();
    if choices.kept_out > 0 {
        parts.push(format!("{} kept out", choices.kept_out));
    }
    if choices.used_anyway > 0 {
        parts.push(format!("{} used anyway", choices.used_anyway));
    }
    if choices.cleared > 0 {
        parts.push(format!("{} back to their grade", choices.cleared));
    }
    let frames = !parts.is_empty();
    if choices.flat_groups > 0 {
        parts.push(format!(
            "{} flat group split(s) or join(s)",
            choices.flat_groups
        ));
    }
    if choices.flat_lights > 0 {
        parts.push(format!("{} light flat choice(s)", choices.flat_lights));
    }
    Some(format!(
        "calibration choices: {}; {}",
        parts.join(", "),
        if frames {
            "masters built from these frames change"
        } else {
            "the flats these lights take may change"
        }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a representative v22 scheduler schema (optionally without guids).
    fn schema(conn: &Connection, with_guid: bool) {
        let g = if with_guid { ", guid TEXT" } else { "" };
        conn.execute_batch(&format!(
            "CREATE TABLE project (Id INTEGER PRIMARY KEY, profileId TEXT, name TEXT, description TEXT, state INTEGER, priority INTEGER{g});
             CREATE TABLE target (Id INTEGER PRIMARY KEY, name TEXT, active INTEGER, ra REAL, dec REAL, epochcode INTEGER, projectid INTEGER{g});
             CREATE TABLE exposuretemplate (Id INTEGER PRIMARY KEY, profileId TEXT, name TEXT, filtername TEXT, gain INTEGER{g});
             CREATE TABLE exposureplan (Id INTEGER PRIMARY KEY, profileId TEXT, exposure REAL, desired INTEGER, acquired INTEGER, accepted INTEGER, targetid INTEGER, exposureTemplateId INTEGER{g});
             CREATE TABLE acquiredimage (Id INTEGER PRIMARY KEY, projectId INTEGER, targetId INTEGER, acquireddate INTEGER, filtername TEXT, gradingStatus INTEGER NOT NULL, metadata TEXT NOT NULL, rejectreason TEXT, profileId TEXT, exposureId INTEGER{g});
             CREATE TABLE ruleweight (Id INTEGER PRIMARY KEY, name TEXT, weight REAL, projectid INTEGER);
             CREATE TABLE imagedata (Id INTEGER PRIMARY KEY, tag TEXT, imagedata BLOB, acquiredimageid INTEGER, width INTEGER DEFAULT 0, height INTEGER DEFAULT 0);"
        ))
        .unwrap();
    }

    fn opts() -> PullOptions {
        PullOptions {
            dry_run: false,
            with_image_data: false,
            project_filter: None,
            deletions: Default::default(),
        }
    }

    /// Seed one project (guid pg) with one target (tg), one template (eg), one
    /// plan (lg, exposureplan.Id=1), and images. Returns the connection.
    fn telescope() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema(&c, true);
        c.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (1,'p','Caldwell','',1,5,'pg');
             INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (1,'C33',1,10.6,41.2,0,1,'tg');
             INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,guid) VALUES (1,'p','Ha','Ha',100,'eg');
             INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,guid) VALUES (1,'p',300,50,10,8,1,1,'lg');
             INSERT INTO ruleweight (Id,name,weight,projectid) VALUES (1,'Priority',1.0,1);
             INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
               VALUES (1,1,1,1000,'Ha',1,'{\"FileName\":\"a.fits\"}',NULL,'p',1,'img1');
             INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
               VALUES (2,1,1,2000,'Ha',2,'{\"FileName\":\"b.fits\"}','clouds','p',1,'img2');
             INSERT INTO imagedata (Id,tag,imagedata,acquiredimageid,width,height) VALUES (1,'',X'01020304',1,100,100);
             INSERT INTO imagedata (Id,tag,imagedata,acquiredimageid,width,height) VALUES (2,'',X'05060708',2,100,100);",
        )
        .unwrap();
        c
    }

    fn empty_local() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        schema(&c, true);
        c
    }

    fn one<T: rusqlite::types::FromSql>(c: &Connection, sql: &str) -> T {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// A local catalog whose structure came from the telescope but whose
    /// images arrived through an import of the night's files: same target,
    /// a path under the archive, a guid PSF Guard minted, no grade yet.
    fn local_with_imported_frame(acquired: i64, grade: i64, reason: Option<&str>) -> Connection {
        let structure = telescope();
        structure
            .execute_batch("DELETE FROM imagedata; DELETE FROM acquiredimage;")
            .unwrap();
        let dest = empty_local();
        sync_pull(&structure, &dest, &opts()).unwrap();
        dest.execute(
            "INSERT INTO acquiredimage (projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
             VALUES (1,1,?1,'Ha',?2,'{\"FileName\":\"/mnt/archive/_Source/2026/C33/2026-01-01/LIGHT/a.fits\",\"HFR\":5.4}',?3,'p',1,'local-a')",
            rusqlite::params![acquired, grade, reason],
        )
        .unwrap();
        dest
    }

    #[test]
    fn adopts_a_locally_imported_row_when_the_telescope_row_for_it_arrives() {
        // An import ran after the night's files were filed but before this
        // pull brought the telescope's own rows. Matching by guid alone would
        // insert a twin for a.fits; the imported row is the same frame.
        let src = telescope();
        let dest = local_with_imported_frame(1000, 0, None);
        let s = sync_pull(&src, &dest, &opts()).unwrap();

        assert_eq!(s.adopted, 1);
        assert_eq!(s.acquiredimage.inserted, 1, "b.fits is new");
        assert_eq!(s.acquiredimage.updated, 1, "a.fits was adopted");
        assert_eq!(one::<i64>(&dest, "SELECT count(*) FROM acquiredimage"), 2);
        let (guid, grade, file): (String, i64, String) = dest
            .query_row(
                "SELECT guid, gradingStatus, json_extract(metadata,'$.FileName') FROM acquiredimage WHERE acquireddate=1000",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(guid, "img1", "the row now carries the telescope's guid");
        assert_eq!(grade, 1, "a Pending local row takes the telescope's grade");
        assert_eq!(file, "a.fits", "capture fields come from the telescope");
        assert!(
            s.changes
                .iter()
                .any(|c| c.starts_with("adopt acquiredimage img1")),
            "{:?}",
            s.changes
        );

        // A second pull finds everything by guid.
        let again = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(again.adopted, 0);
        assert_eq!(again.acquiredimage.inserted, 0);
    }

    /// The telescope's catalog, its lights recording their exposure and
    /// filter as N.I.N.A. does.
    fn telescope_with_exposures() -> Connection {
        let src = telescope();
        src.execute_batch(
            "UPDATE acquiredimage SET metadata = json_set(metadata,
                 '$.ExposureDuration', 300.0, '$.FilterName', 'Ha', '$.GuidingRMS', 0.5)",
        )
        .unwrap();
        src
    }

    /// A catalog that imported the capture folder before it had the
    /// telescope's structure: the frame sits in a project and target the
    /// import made, under a guid PSF Guard minted. Each row is a guid and
    /// its metadata; the exposure plan counts them.
    fn local_with_import_project(rows: &[(&str, &str)]) -> Connection {
        let dest = empty_local();
        dest.execute_batch(&format!(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (7,'import','C 33','Imported by PSF Guard (1 frames)',0,1,'import-pg');
             INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (7,'C 33',1,10.6,41.2,2,7,'import-tg');
             INSERT INTO exposuretemplate (Id,profileId,name,filtername,gain,guid) VALUES (7,'import','Ha','Ha',100,'import-eg');
             INSERT INTO exposureplan (Id,profileId,exposure,desired,acquired,accepted,targetid,exposureTemplateId,guid) VALUES (7,'import',300,{0},{0},0,7,7,'import-lg');
             CREATE TABLE IF NOT EXISTS psf_guard_rejected_at (acquired_image_guid TEXT PRIMARY KEY NOT NULL, rejected_at INTEGER NOT NULL);",
            rows.len()
        ))
        .unwrap();
        for (guid, metadata) in rows {
            dest.execute(
                "INSERT INTO acquiredimage (projectId,targetId,acquireddate,filtername,gradingStatus,metadata,profileId,exposureId,guid)
                 VALUES (7,7,1001,'Ha',0,?1,'import',7,?2)",
                rusqlite::params![metadata, guid],
            )
            .unwrap();
        }
        dest
    }

    const IMPORTED_A: &str = "{\"FileName\":\"/capture/C33/LIGHT/a.fits\",\"FilterName\":\"Ha\",\"ExposureDuration\":300.0}";

    #[test]
    fn adopts_a_row_an_import_made_in_its_own_target() {
        // The import made its own project and target for the frame, so the
        // telescope's target is another one. The row is still the frame.
        let src = telescope_with_exposures();
        let dest = local_with_import_project(&[("local-a", IMPORTED_A)]);
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.adopted, 1);
        assert_eq!(s.acquiredimage.inserted, 1, "b.fits is new");
        assert_eq!(one::<i64>(&dest, "SELECT count(*) FROM acquiredimage"), 2);
        let (id, target): (i64, String) = dest
            .query_row(
                "SELECT a.Id, t.guid FROM acquiredimage a JOIN target t ON t.Id = a.targetId
                 WHERE a.guid = 'img1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (id, target.as_str()),
            (1, "tg"),
            "the imported row takes the telescope's guid and target"
        );
        // The import's plan no longer counts the frame.
        assert_eq!(
            one::<i64>(&dest, "SELECT acquired FROM exposureplan WHERE Id = 7"),
            0
        );
        // The old row is recorded as merged, with the target it left, so
        // Merge imported copies can delete the project now empty.
        let (kept, left): (String, String) = dest
            .query_row(
                "SELECT kept_guid, target_guid FROM psf_guard_merged_light
                 WHERE removed_guid = 'local-a'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((kept.as_str(), left.as_str()), ("img1", "import-tg"));
        let plan = psf_guard_frames::imported_copies::plan(
            &dest,
            &psf_guard_frames::imported_copies::Keepers::default(),
        )
        .unwrap();
        assert_eq!(
            plan.projects
                .iter()
                .map(|project| project.id)
                .collect::<Vec<_>>(),
            [ProjectId(7)]
        );

        let again = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!((again.adopted, again.acquiredimage.inserted), (0, 0));
    }

    #[test]
    fn leaves_rows_in_other_targets_it_cannot_tell_apart() {
        let src = telescope_with_exposures();
        // A row N.I.N.A. recorded is another source's record, not one
        // PSF Guard minted.
        let recorded = local_with_import_project(&[(
            "other-ts",
            "{\"FileName\":\"C:\\\\NINA\\\\a.fits\",\"FilterName\":\"Ha\",\"ExposureDuration\":300.0,\"GuidingRMS\":0.5}",
        )]);
        let s = sync_pull(&src, &recorded, &opts()).unwrap();
        assert_eq!((s.adopted, s.acquiredimage.inserted), (0, 2));

        // Two minted rows of the name: which one is the frame is a guess.
        let two = local_with_import_project(&[
            ("local-a", IMPORTED_A),
            (
                "local-a2",
                "{\"FileName\":\"/archive/a.fits\",\"FilterName\":\"Ha\",\"ExposureDuration\":300.0}",
            ),
        ]);
        let s = sync_pull(&src, &two, &opts()).unwrap();
        assert_eq!((s.adopted, s.acquiredimage.inserted), (0, 2));

        // Another filter, or another exposure length, is another frame: a
        // second rig's LIGHT_0001 at the same second, say.
        for metadata in [
            "{\"FileName\":\"/capture/a.fits\",\"FilterName\":\"OIII\",\"ExposureDuration\":300.0}",
            "{\"FileName\":\"/capture/a.fits\",\"FilterName\":\"Ha\",\"ExposureDuration\":120.0}",
            "{\"FileName\":\"/capture/a.fits\",\"FilterName\":\"Ha\"}",
        ] {
            let other = local_with_import_project(&[("local-a", metadata)]);
            let s = sync_pull(&src, &other, &opts()).unwrap();
            assert_eq!((s.adopted, s.acquiredimage.inserted), (0, 2), "{metadata}");
            assert_eq!(
                one::<i64>(&other, "SELECT acquired FROM exposureplan WHERE Id = 7"),
                1
            );
        }
    }

    fn derivative(
        guid: &str,
        kind: psf_studio_core::image_io::FrameKind,
        file: &str,
        primary: bool,
    ) -> psf_guard_frames::frame_derivatives::DerivativeRecord {
        psf_guard_frames::frame_derivatives::DerivativeRecord {
            derivative_uuid: format!("{guid}-{}", kind.as_str()),
            acquired_image_guid: guid.into(),
            kind,
            steps: if kind == psf_studio_core::image_io::FrameKind::Registered {
                psf_studio_core::image_io::ProcessingSteps::REGISTERED
            } else {
                psf_studio_core::image_io::ProcessingSteps::CALIBRATED
            },
            primary_source: primary,
            file_name: file.into(),
            source_tail: None,
            size: None,
            mtime: None,
            width: None,
            height: None,
            producer: psf_studio_core::image_io::Producer::Pixinsight,
            evidence: psf_studio_core::image_io::KindEvidence::Header,
            created_at: 1,
            updated_at: 1,
        }
    }

    #[test]
    fn pairing_records_follow_their_lights() {
        use psf_guard_frames::frame_derivatives::{
            derivatives_for_light, ensure_schema, record_pairing,
        };
        use psf_studio_core::image_io::FrameKind;
        let src = telescope();
        ensure_schema(&src).unwrap();
        record_pairing(
            &src,
            &derivative("img1", FrameKind::Calibrated, "a_c.xisf", false),
        )
        .unwrap();
        // A record whose light the source does not carry is left behind.
        record_pairing(
            &src,
            &derivative("gone", FrameKind::Calibrated, "x_c.xisf", false),
        )
        .unwrap();
        let dest = empty_local();

        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.frame_derivatives.inserted, 1);
        assert_eq!(s.frame_derivatives.skipped, 1);
        let records = derivatives_for_light(&dest, "img1").unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].file_name, "a_c.xisf");

        let again = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(again.frame_derivatives.unchanged, 1);
    }

    #[test]
    fn a_pulled_raw_takes_over_the_light_its_calibrated_copy_made() {
        // The destination had only a WBPP-calibrated copy of a frame, so it
        // catalogued the copy as the light. The telescope's row for the raw
        // frame then arrives under its own guid and file name.
        use psf_guard_frames::frame_derivatives::{
            derivatives_for_light, ensure_schema, record_pairing,
        };
        use psf_studio_core::image_io::FrameKind;
        let src = telescope();
        src.execute(
            "UPDATE acquiredimage SET metadata = '{\"FileName\":\"a.fits\",\"ExposureStartTime\":\"1970-01-01T00:16:40.1234567Z\",\"ExposureDuration\":300.0,\"FilterName\":\"Ha\"}' WHERE guid = 'img1'",
            [],
        )
        .unwrap();
        let structure = telescope();
        structure
            .execute_batch("DELETE FROM imagedata; DELETE FROM acquiredimage;")
            .unwrap();
        let dest = empty_local();
        sync_pull(&structure, &dest, &opts()).unwrap();
        dest.execute(
            "INSERT INTO acquiredimage (projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
             VALUES (1,1,1000,'Ha',1,'{\"FileName\":\"/process/calibrated/a_c.xisf\",\"ExposureStartTime\":\"1970-01-01T00:16:40Z\",\"ExposureDuration\":300.0,\"FilterName\":\"Ha\"}',NULL,'p',1,'mine')",
            [],
        )
        .unwrap();
        ensure_schema(&dest).unwrap();
        record_pairing(
            &dest,
            &derivative("mine", FrameKind::Calibrated, "a_c.xisf", true),
        )
        .unwrap();

        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.adopted, 1);
        assert_eq!(
            one::<i64>(&dest, "SELECT count(*) FROM acquiredimage"),
            2,
            "b.fits is new"
        );
        let (file, grade): (String, i64) = dest
            .query_row(
                "SELECT json_extract(metadata,'$.FileName'), gradingStatus FROM acquiredimage WHERE guid = 'img1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(file, "a.fits");
        assert_eq!(grade, 1, "the local grade stays");
        let records = derivatives_for_light(&dest, "img1").unwrap();
        assert_eq!(records.len(), 1, "the record follows the telescope's guid");
        assert!(!records[0].primary_source);
    }

    #[test]
    fn adoption_keeps_a_grade_already_given_locally() {
        let src = telescope();
        let dest = local_with_imported_frame(1001, 2, Some("satellite"));
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.adopted, 1);
        assert_eq!(s.grade_preserved, 1);
        let (grade, reason): (i64, String) = dest
            .query_row(
                "SELECT gradingStatus, rejectreason FROM acquiredimage WHERE guid='img1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((grade, reason.as_str()), (2, "satellite"));
    }

    #[test]
    fn adoption_needs_the_same_name_and_time() {
        // Ten seconds apart is another exposure with a reused name, not the
        // same frame: it is inserted beside the local row, as before.
        let src = telescope();
        let dest = local_with_imported_frame(1010, 0, None);
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.adopted, 0);
        assert_eq!(s.acquiredimage.inserted, 2);
        assert_eq!(one::<i64>(&dest, "SELECT count(*) FROM acquiredimage"), 3);
    }

    #[test]
    fn inserts_full_tree_into_empty_local() {
        let src = telescope();
        let dest = empty_local();
        let s = sync_pull(&src, &dest, &opts()).unwrap();

        assert_eq!(s.project.inserted, 1);
        assert_eq!(s.target.inserted, 1);
        assert_eq!(s.exposuretemplate.inserted, 1);
        assert_eq!(s.exposureplan.inserted, 1);
        assert_eq!(s.acquiredimage.inserted, 2);
        assert_eq!(s.ruleweight.inserted, 1);
        assert_eq!(s.changed_acquiredimages.len(), 2);
        assert!(s.changed_acquiredimages.iter().all(|image| {
            image.project_id == 1
                && image.target_id == 1
                && matches!(image.acquired_date, Some(1000 | 2000))
        }));

        // Referential integrity: target.projectid points at the new project Id,
        // and acquiredimage FKs resolve.
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM acquiredimage ai JOIN project p ON ai.projectId=p.Id JOIN target t ON ai.targetId=t.Id"), 2);
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM exposureplan ep JOIN target t ON ep.targetid=t.Id JOIN exposuretemplate et ON ep.exposureTemplateId=et.Id"), 1);
        // New image takes the telescope grade.
        assert_eq!(
            one::<i64>(
                &dest,
                "SELECT gradingStatus FROM acquiredimage WHERE guid='img1'"
            ),
            1
        );
    }

    #[test]
    fn remaps_fks_when_local_ids_differ() {
        let src = telescope();
        let dest = empty_local();
        // Pre-seed dest with unrelated rows so autoincrement assigns DIFFERENT
        // Ids to the pulled project/target than their source Ids.
        dest.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (50,'p','Other','',1,1,'other-pg');
             INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (70,'OtherT',1,0,0,0,50,'other-tg');",
        ).unwrap();

        let summary = sync_pull(&src, &dest, &opts()).unwrap();
        // Pulled project got a fresh Id (not 1); its target points at it.
        let proj_id: i64 = one(&dest, "SELECT Id FROM project WHERE guid='pg'");
        assert_ne!(proj_id, 1);
        let tgt_proj: i64 = one(&dest, "SELECT projectid FROM target WHERE guid='tg'");
        assert_eq!(tgt_proj, proj_id);
        let target_id: i64 = one(&dest, "SELECT Id FROM target WHERE guid='tg'");
        assert!(summary
            .changed_acquiredimages
            .iter()
            .all(|image| { image.project_id == proj_id && image.target_id == target_id }));
        // acquiredimage.exposureId remapped to the dest plan Id.
        let plan_id: i64 = one(&dest, "SELECT Id FROM exposureplan WHERE guid='lg'");
        assert_eq!(
            one::<i64>(
                &dest,
                "SELECT exposureId FROM acquiredimage WHERE guid='img1'"
            ),
            plan_id
        );
    }

    #[test]
    fn preserves_local_grade_but_fills_pending() {
        let src = telescope();
        let dest = empty_local();
        // dest already has img1 (locally Accepted=1 -> but set to Rejected=2 to
        // prove preservation) and img2 still Pending(0).
        dest.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (1,'p','Caldwell','',1,5,'pg');
             INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (1,'C33',1,10.6,41.2,0,1,'tg');
             INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
               VALUES (1,1,1,1000,'Ha',2,'{}','local-reject','p',0,'img1');
             INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
               VALUES (2,1,1,2000,'Ha',0,'{}',NULL,'p',0,'img2');",
        ).unwrap();

        let s = sync_pull(&src, &dest, &opts()).unwrap();
        // img1 local Rejected preserved despite telescope Accepted(1).
        assert_eq!(
            one::<i64>(
                &dest,
                "SELECT gradingStatus FROM acquiredimage WHERE guid='img1'"
            ),
            2
        );
        assert_eq!(
            one::<String>(
                &dest,
                "SELECT rejectreason FROM acquiredimage WHERE guid='img1'"
            ),
            "local-reject"
        );
        // img2 was Pending -> adopts telescope Rejected(2) + reason.
        assert_eq!(
            one::<i64>(
                &dest,
                "SELECT gradingStatus FROM acquiredimage WHERE guid='img2'"
            ),
            2
        );
        assert_eq!(
            one::<String>(
                &dest,
                "SELECT rejectreason FROM acquiredimage WHERE guid='img2'"
            ),
            "clouds"
        );
        assert_eq!(s.grade_preserved, 1);
        assert_eq!(s.grade_filled, 1);
    }

    #[test]
    fn grade_only_update_does_not_register_a_file_arrival() {
        let src = telescope();
        let dest = empty_local();
        sync_pull(&src, &dest, &opts()).unwrap();
        dest.execute(
            "UPDATE acquiredimage SET gradingStatus=0 WHERE guid='img1'",
            [],
        )
        .unwrap();

        let summary = sync_pull(&src, &dest, &opts()).unwrap();

        assert_eq!(summary.grade_filled, 1);
        assert_eq!(summary.acquiredimage.updated, 1);
        assert!(summary.changed_acquiredimages.is_empty());
    }

    #[test]
    fn pull_derives_accepted_counts_from_merged_grades() {
        // The telescope's counter says 8, but only one of its images is
        // actually Accepted. The pull must not copy the stale counter — the
        // destination's plans count the grades the merge actually produced.
        let src = telescope();
        let dest = empty_local();
        sync_pull(&src, &dest, &opts()).unwrap();

        let (acquired, accepted): (i64, i64) = dest
            .query_row(
                "SELECT acquired, accepted FROM exposureplan WHERE guid='lg'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(acquired, 10, "capture counts stay the telescope's");
        assert_eq!(accepted, 1, "accepted derives from the merged grades");
    }

    #[test]
    fn is_idempotent() {
        let src = telescope();
        let dest = empty_local();
        sync_pull(&src, &dest, &opts()).unwrap();
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        // Second run changes nothing.
        assert_eq!(s.project.inserted + s.project.updated, 0);
        assert_eq!(s.target.inserted + s.target.updated, 0);
        assert_eq!(s.exposureplan.inserted + s.exposureplan.updated, 0);
        assert_eq!(s.acquiredimage.inserted + s.acquiredimage.updated, 0);
        assert_eq!(s.acquiredimage.unchanged, 2);
        assert!(s.changed_acquiredimages.is_empty());
    }

    #[test]
    fn updates_changed_structure_fields() {
        let src = telescope();
        let dest = empty_local();
        sync_pull(&src, &dest, &opts()).unwrap();
        // Telescope changes project state and plan acquired count.
        src.execute("UPDATE project SET state=3, priority=9 WHERE guid='pg'", [])
            .unwrap();
        src.execute("UPDATE exposureplan SET acquired=42 WHERE guid='lg'", [])
            .unwrap();
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.project.updated, 1);
        assert_eq!(s.exposureplan.updated, 1);
        // The change line names the project and states the exact field
        // moves — an operator cannot review "update project <guid>".
        let line = s
            .changes
            .iter()
            .find(|line| line.starts_with("update project"))
            .expect("project change line");
        assert!(line.contains("\"Caldwell\""), "{line}");
        assert!(line.contains("state: 1 → 3"), "{line}");
        assert!(line.contains("priority: 5 → 9"), "{line}");
        assert!(!line.contains("project-guid"), "{line}");
        assert_eq!(
            one::<i64>(&dest, "SELECT state FROM project WHERE guid='pg'"),
            3
        );
        assert_eq!(
            one::<i64>(&dest, "SELECT acquired FROM exposureplan WHERE guid='lg'"),
            42
        );
    }

    #[test]
    fn dry_run_writes_nothing() {
        let src = telescope();
        let dest = empty_local();
        let mut o = opts();
        o.dry_run = true;
        let s = sync_pull(&src, &dest, &o).unwrap();
        assert_eq!(s.acquiredimage.inserted, 2); // planned
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM acquiredimage"), 0); // but nothing written
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM project"), 0);
    }

    #[test]
    fn imagedata_gated_on_flag() {
        let src = telescope();
        let dest = empty_local();
        // Default: no blobs.
        sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM imagedata"), 0);

        // With flag: blobs copied for the pulled images.
        let mut o = opts();
        o.with_image_data = true;
        let s = sync_pull(&src, &dest, &o).unwrap();
        assert!(s.imagedata_synced);
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM imagedata"), 2);
        assert_eq!(s.imagedata.inserted, 2);
        assert_eq!(s.imagedata_bytes, 8); // two 4-byte blobs
                                          // Blob bound to the dest image Id.
        let img1: i64 = one(&dest, "SELECT Id FROM acquiredimage WHERE guid='img1'");
        assert_eq!(
            one::<i64>(
                &dest,
                &format!(
                    "SELECT COUNT(*) FROM imagedata WHERE acquiredimageid={}",
                    img1
                )
            ),
            1
        );
    }

    #[test]
    fn project_filter_scopes_pull() {
        let src = telescope();
        // Add a second project + target + image that must NOT be pulled.
        src.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (2,'p','Messier','',1,5,'pg2');
             INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (2,'M31',1,0,0,0,2,'tg2');
             INSERT INTO acquiredimage (Id,projectId,targetId,acquireddate,filtername,gradingStatus,metadata,rejectreason,profileId,exposureId,guid)
               VALUES (3,2,2,3000,'L',1,'{}',NULL,'p',0,'img3');",
        ).unwrap();
        let dest = empty_local();
        let mut o = opts();
        o.project_filter = Some("Caldwell".to_string());
        sync_pull(&src, &dest, &o).unwrap();
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM project"), 1);
        assert_eq!(
            one::<i64>(
                &dest,
                "SELECT COUNT(*) FROM acquiredimage WHERE guid='img3'"
            ),
            0
        );
        assert_eq!(
            one::<i64>(&dest, "SELECT COUNT(*) FROM target WHERE guid='tg2'"),
            0
        );
    }

    #[test]
    fn refuses_pre_v22_database() {
        let src = telescope();
        let dest = Connection::open_in_memory().unwrap();
        schema(&dest, false); // no guid columns
        let err = sync_pull(&src, &dest, &opts()).unwrap_err();
        assert!(format!("{:#}", err).contains("destination"));
    }

    #[test]
    fn duplicate_source_guid_is_skipped() {
        let src = Connection::open_in_memory().unwrap();
        schema(&src, true);
        // Two distinct projects sharing one guid — ambiguous, must not merge.
        src.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (1,'p','A','',1,1,'dup');
             INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (2,'p','B','',1,1,'dup');",
        ).unwrap();
        let dest = empty_local();
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.project.inserted, 0);
        assert_eq!(s.project.skipped, 2);
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM project"), 0);
    }

    #[test]
    fn duplicate_source_guid_skipped_even_under_project_filter() {
        // Two projects share a guid but have different names, so a --project
        // filter can select just one. Detection is global, so it is still
        // recognized as ambiguous and skipped — never merged across runs.
        let src = Connection::open_in_memory().unwrap();
        schema(&src, true);
        src.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (1,'p','Alpha','',1,1,'dup');
             INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (2,'p','Beta','',1,1,'dup');",
        ).unwrap();
        let dest = empty_local();
        let mut o = opts();
        o.project_filter = Some("Alpha".to_string());
        let s = sync_pull(&src, &dest, &o).unwrap();
        assert_eq!(s.project.inserted, 0);
        assert_eq!(s.project.skipped, 1); // Alpha was selected, but skipped as ambiguous
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM project"), 0);
    }

    #[test]
    fn duplicate_dest_guid_skips_and_cascades() {
        let src = telescope(); // project guid 'pg' with a target + images
        let dest = empty_local();
        // Destination already has the project guid twice -> ambiguous match.
        dest.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (1,'p','X','',1,1,'pg');
             INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (2,'p','Y','',1,1,'pg');",
        ).unwrap();
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        // Source project can't be safely matched -> skipped, and its children
        // can't remap their parent -> they skip too (no silent mis-attach).
        assert_eq!(s.project.skipped, 1);
        assert_eq!(s.target.skipped, 1);
        assert_eq!(s.acquiredimage.skipped, 2);
        assert_eq!(s.acquiredimage.inserted, 0);
    }

    #[test]
    fn unmapped_parent_skips_child() {
        // A target whose project is NOT in the source at all: its projectid
        // can't remap, so the target must be skipped rather than attach to an
        // unrelated destination project.
        let src = Connection::open_in_memory().unwrap();
        schema(&src, true);
        src.execute_batch(
            "INSERT INTO target (Id,name,active,ra,dec,epochcode,projectid,guid) VALUES (1,'Orphan',1,0,0,0,999,'tg-orphan');",
        ).unwrap();
        let dest = empty_local();
        // Give dest a project at Id 999 to prove we do NOT attach to it.
        dest.execute_batch(
            "INSERT INTO project (Id,profileId,name,description,state,priority,guid) VALUES (999,'p','Unrelated','',1,1,'unrelated');",
        ).unwrap();
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.target.inserted, 0);
        assert_eq!(s.target.skipped, 1);
        assert_eq!(one::<i64>(&dest, "SELECT COUNT(*) FROM target"), 0);
    }

    #[test]
    fn schema_drift_syncs_shared_columns() {
        // Source carries a column the destination lacks (newer migration). The
        // pull must succeed, syncing the shared columns.
        let src = telescope();
        src.execute("ALTER TABLE project ADD COLUMN futurecol TEXT", [])
            .unwrap();
        src.execute("UPDATE project SET futurecol='x' WHERE guid='pg'", [])
            .unwrap();
        let dest = empty_local(); // no futurecol
        let s = sync_pull(&src, &dest, &opts()).unwrap();
        assert_eq!(s.project.inserted, 1);
        assert_eq!(
            one::<String>(&dest, "SELECT name FROM project WHERE guid='pg'"),
            "Caldwell"
        );
    }

    #[test]
    fn imagedata_copies_missing_tags() {
        let src = telescope(); // img1 + img2 each have one imagedata row (tag '')
                               // Give img1 a second tagged ImageData record.
        src.execute(
            "INSERT INTO imagedata (tag, imagedata, acquiredimageid, width, height) VALUES ('thumb', X'AABBCCDD', 1, 50, 50)",
            [],
        ).unwrap();
        let dest = empty_local();
        let mut o = opts();
        o.with_image_data = true;
        sync_pull(&src, &dest, &o).unwrap();
        let img1: i64 = one(&dest, "SELECT Id FROM acquiredimage WHERE guid='img1'");
        // Both tags copied.
        assert_eq!(
            one::<i64>(
                &dest,
                &format!(
                    "SELECT COUNT(*) FROM imagedata WHERE acquiredimageid={}",
                    img1
                )
            ),
            2
        );
        // Drop one tag locally; a re-pull restores just the missing one.
        dest.execute(
            &format!(
                "DELETE FROM imagedata WHERE acquiredimageid={} AND tag='thumb'",
                img1
            ),
            [],
        )
        .unwrap();
        let s = sync_pull(&src, &dest, &o).unwrap();
        assert_eq!(s.imagedata.inserted, 1); // only the missing 'thumb'
        assert_eq!(
            one::<i64>(
                &dest,
                &format!(
                    "SELECT COUNT(*) FROM imagedata WHERE acquiredimageid={}",
                    img1
                )
            ),
            2
        );
    }

    #[test]
    fn a_preview_says_which_calibration_choices_a_pull_brings() {
        // A Keep out made on the source changes the destination's masters
        // at Apply, so the preview has to say so.
        let temp = tempfile::tempdir().unwrap();
        let dark = temp.path().join("dark.fits");
        std::fs::write(&dark, b"dark").unwrap();
        let meta = psf_stacking::frame_headers::FrameMeta {
            path: dark,
            readable: true,
            image_type: Some("DARK".into()),
            camera: Some("Camera".into()),
            exposure_s: Some(300.0),
            ..Default::default()
        };
        let open = |name: &str| {
            let conn = Connection::open(temp.path().join(name)).unwrap();
            psf_stacking::ts_schema::apply_schema(&conn).unwrap();
            conn
        };
        let mut source = open("source.sqlite");
        let tx = source.transaction().unwrap();
        psf_stacking::calibration::import_calibration_frames(&tx, &[meta], Some("p")).unwrap();
        tx.commit().unwrap();
        let uuid: String = source
            .query_row(
                "SELECT frame_uuid FROM psf_guard_calibration_frame",
                [],
                |row| row.get(0),
            )
            .unwrap();
        psf_stacking::calibration::set_overrides(
            &source,
            &[uuid],
            Some(psf_stacking::calibration::QualityOverride::Exclude),
        )
        .unwrap();
        let destination = open("destination.sqlite");

        let preview = sync_pull(
            &source,
            &destination,
            &PullOptions {
                dry_run: true,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(preview.calibration_frames.inserted, 1);
        assert_eq!(preview.calibration_grades.inserted, 1);
        assert_eq!(preview.calibration_choices.kept_out, 1);
        assert_eq!(
            preview.changes.first().map(String::as_str),
            Some("calibration choices: 1 kept out; masters built from these frames change")
        );

        sync_pull(&source, &destination, &opts()).unwrap();
        let again = sync_pull(&source, &destination, &opts()).unwrap();
        assert_eq!(again.calibration_choices.total(), 0);
        assert!(again
            .changes
            .iter()
            .all(|line| !line.starts_with("calibration")));
    }
}
