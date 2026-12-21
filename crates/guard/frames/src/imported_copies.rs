//! Lights catalogued twice under one file name (#1100): once as N.I.N.A.'s
//! Target Scheduler recorded them, and once by a PSF Guard import of the
//! same file. A merge of two catalogs leaves these when one catalog has
//! Target Scheduler's records and the other imported the capture folder:
//! projects and targets match only by GUID, so the frames arrive in a
//! second project and target, and the sync's adoption of a row PSF Guard
//! minted needed the same target until it learned to look across targets.
//!
//! - [`plan`] groups the lights that are the same exposure under the same
//!   file name: the same capture time, exposure and filter, whatever their
//!   profile, project or target. Each group has one light Target Scheduler
//!   recorded, which stays, and the copies PSF Guard minted, which go.
//! - It also lists the projects an import created that a merge leaves with
//!   no lights, and that nothing else uses: those go too.
//! - [`fold`] does both in one transaction, and refuses when the catalog no
//!   longer matches the preview's digest.
//!
//! The light that stays keeps its project, target, exposure plan, GUID and
//! file name, so Target Scheduler's counts do not drop. It takes a copy's
//! grade when it has none. Lights with different grades are left alone.

use psf_stacking::ids::{ImageId, ProjectId, TargetId};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;

use anyhow::Result;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::commands::project_removal;
use crate::frame_derivatives::identities_match_ignoring_target;
use crate::renamed_lights::{base_name, lights, now, Light, LightRemoval, Records};
use psf_guard_core::import_settings::IMPORTED_PROJECT_MARKER;
use psf_stacking::ts_schema::{has_column, table_exists};

/// One exposure catalogued more than once: the light Target Scheduler
/// recorded, and the copies an import made of its file.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
pub struct ImportedCopies {
    /// The light Target Scheduler recorded. It stays as it is.
    pub kept: Light,
    /// The lights PSF Guard catalogued from the same file. They are removed.
    pub copies: Vec<Light>,
    /// Whether the kept light takes a copy's grade: it had none, and a copy
    /// has one.
    pub takes_grade: bool,
    /// The copy whose grade it takes.
    #[serde(skip)]
    grade_from: Option<usize>,
}

impl ImportedCopies {
    /// Whether the kept light takes this copy's grade.
    pub fn grade_from_copy(&self, copy: &Light) -> bool {
        self.grade_from
            .is_some_and(|index| self.copies[index].id == copy.id)
    }
}

/// A group left alone, and why.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "HeldImportedCopies")]
pub struct HeldCopies {
    pub kept: Light,
    pub copies: Vec<Light>,
    pub reason: String,
}

/// A project an import created that has no lights left. It is deleted with
/// its targets and their exposure plans.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "EmptyImportedProject")]
pub struct EmptyProject {
    pub id: ProjectId,
    pub name: String,
    pub targets: Vec<String>,
    pub exposure_plans: usize,
}

/// A project an import created that has no lights left, kept, and why.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "KeptImportedProject")]
pub struct KeptProject {
    pub id: ProjectId,
    pub name: String,
    pub reason: String,
}

/// What [`fold`] would do.
#[derive(Debug, Clone, Default, Serialize, ts_rs::TS)]
#[ts(rename = "ImportedCopiesPlan")]
pub struct FoldPlan {
    pub groups: Vec<ImportedCopies>,
    pub held: Vec<HeldCopies>,
    pub projects: Vec<EmptyProject>,
    pub kept_projects: Vec<KeptProject>,
    /// Changes when anything the fold would touch does.
    pub digest: String,
}

impl FoldPlan {
    /// Whether applying it would change anything.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.projects.is_empty()
    }

    /// The lights a fold removes.
    pub fn removed(&self) -> impl Iterator<Item = &Light> {
        self.groups.iter().flat_map(|group| &group.copies)
    }
}

/// What else keeps a project or target an import created.
#[derive(Debug, Clone, Default)]
pub struct Keepers {
    /// Light GUIDs a collaboration report names.
    pub reported: BTreeSet<String>,
    /// Project GUIDs, lower case, that a Director plan links.
    pub planned_projects: BTreeSet<String>,
}

/// The light's capture fields without its target's name: the two rows
/// sit in targets named differently.
fn same_exposure(left: &Light, right: &Light) -> bool {
    identities_match_ignoring_target(&left.identity, &right.identity)
}

/// Group lights of one file name into sets of the same exposure.
fn clusters(all: &[Light], members: &[usize]) -> Vec<Vec<usize>> {
    let mut parent: Vec<usize> = (0..members.len()).collect();
    fn root(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            parent[index] = parent[parent[index]];
            index = parent[index];
        }
        index
    }
    for left in 0..members.len() {
        for right in left + 1..members.len() {
            if same_exposure(&all[members[left]], &all[members[right]]) {
                let (a, b) = (root(&mut parent, left), root(&mut parent, right));
                if a != b {
                    parent[b] = a;
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, member) in members.iter().enumerate() {
        let top = root(&mut parent, index);
        groups.entry(top).or_default().push(*member);
    }
    groups
        .into_values()
        .filter(|group| group.len() > 1)
        .collect()
}

/// The groups in the catalog, and the projects and targets that would be
/// left empty.
pub fn plan(conn: &Connection, keepers: &Keepers) -> Result<FoldPlan> {
    let mut plan = FoldPlan::default();
    let all = lights(conn)?;
    let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, light) in all.iter().enumerate() {
        by_name
            .entry(base_name(&light.file_name).to_lowercase())
            .or_default()
            .push(index);
    }
    let records = Records::read(conn)?;
    let mut buckets: Vec<Vec<usize>> = by_name
        .into_values()
        .filter(|bucket| bucket.len() > 1)
        .collect();
    buckets.sort();
    for bucket in buckets {
        for group in clusters(&all, &bucket) {
            let (recorded, minted): (Vec<usize>, Vec<usize>) = group
                .iter()
                .copied()
                .partition(|index| all[*index].recorded_by_nina);
            // Two imports of one file, or two Target Scheduler records of
            // it, are not this repair's to settle.
            let (Some(&keeper), false) = (
                recorded.iter().min_by_key(|i| all[**i].id),
                minted.is_empty(),
            ) else {
                continue;
            };
            let kept = &all[keeper];
            let mut copies: Vec<&Light> = minted.iter().map(|index| &all[*index]).collect();
            copies.sort_by_key(|light| light.id);
            let hold = |reason: String| HeldCopies {
                kept: kept.clone(),
                copies: copies.iter().copied().cloned().collect(),
                reason,
            };
            if recorded.len() > 1 {
                plan.held.push(hold(
                    "Target Scheduler recorded this exposure more than once".into(),
                ));
                continue;
            }
            if !copies.iter().all(|copy| same_exposure(kept, copy)) {
                plan.held.push(hold(
                    "it matches lights that are not copies of one another".into(),
                ));
                continue;
            }
            // The kept light's row and file stay as they are, so what
            // keeps a light's own file (the reject archive, an upload)
            // does not hold the group; it holds a copy, below.
            if let Some(reason) = copies
                .iter()
                .find_map(|copy| records.must_stay(copy, &keepers.reported))
            {
                plan.held
                    .push(hold(format!("an imported copy must stay: {reason}")));
                continue;
            }
            let grades: BTreeSet<i64> = std::iter::once(kept)
                .chain(copies.iter().copied())
                .map(|light| light.grade)
                .filter(|grade| *grade != 0)
                .collect();
            if grades.len() > 1 {
                plan.held.push(hold(
                    "the lights have different grades; grade them to match".into(),
                ));
                continue;
            }
            let grade_from = (kept.grade == 0)
                .then(|| copies.iter().position(|copy| copy.grade != 0))
                .flatten();
            plan.groups.push(ImportedCopies {
                kept: kept.clone(),
                copies: copies.into_iter().cloned().collect(),
                takes_grade: grade_from.is_some(),
                grade_from,
            });
        }
    }
    plan.groups.sort_by_key(|group| group.kept.id);
    plan.held.sort_by_key(|held| held.kept.id);
    let removed: HashSet<ImageId> = plan.removed().map(|light| light.id).collect();
    empty_imports(conn, &removed, keepers, &mut plan)?;
    plan.digest = digest(conn, &plan)?;
    Ok(plan)
}

/// A light's place, for counting what a project or target keeps.
struct Place {
    id: ImageId,
    project_id: Option<ProjectId>,
    target_id: Option<TargetId>,
}

fn guids_in(conn: &Connection, table: &str, column: &str) -> Result<HashSet<String>> {
    if !has_column(conn, table, column) {
        return Ok(HashSet::new());
    }
    let mut statement = conn.prepare(&format!(
        "SELECT DISTINCT lower(\"{column}\") FROM \"{table}\" WHERE \"{column}\" IS NOT NULL"
    ))?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The projects an import created that a merge leaves with no lights:
/// this one, which removes the plan's copies, or an earlier one recorded in
/// `psf_guard_merged_light`, sync's adoption of a row in another target
/// included. A project goes when each of its targets lost its last light
/// that way. Only whole projects go: a deleted project leaves a record that
/// keeps a sync from bringing it back, and a lone target would have none.
/// A project stays when Target Scheduler has it active, or Planning uses it
/// or one of its targets.
fn empty_imports(
    conn: &Connection,
    removed: &HashSet<ImageId>,
    keepers: &Keepers,
    plan: &mut FoldPlan,
) -> Result<()> {
    if !has_column(conn, "project", "description") || !table_exists(conn, "target") {
        return Ok(());
    }
    let project_guid = if has_column(conn, "project", "guid") {
        "guid"
    } else {
        "NULL"
    };
    let state = if has_column(conn, "project", "state") {
        "state"
    } else {
        "0"
    };
    let mut statement = conn.prepare(&format!(
        "SELECT Id, name, {project_guid}, {state} FROM project
         WHERE description LIKE ?1 ORDER BY Id"
    ))?;
    let projects: Vec<(ProjectId, String, Option<String>, Option<i64>)> = statement
        .query_map([format!("{IMPORTED_PROJECT_MARKER}%")], |row| {
            Ok((
                row.get(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get(2)?,
                row.get(3)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    if projects.is_empty() {
        return Ok(());
    }
    let places: Vec<Place> = {
        let mut statement = conn.prepare("SELECT Id, projectId, targetId FROM acquiredimage")?;
        let rows = statement.query_map([], |row| {
            Ok(Place {
                id: row.get(0)?,
                project_id: row.get(1)?,
                target_id: row.get(2)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|place| !removed.contains(&place.id))
            .collect()
    };
    let mut lights_in_target: HashMap<TargetId, usize> = HashMap::new();
    let mut lights_in_project: HashMap<ProjectId, usize> = HashMap::new();
    for place in &places {
        if let Some(target) = place.target_id {
            *lights_in_target.entry(target).or_default() += 1;
        }
        if let Some(project) = place.project_id {
            *lights_in_project.entry(project).or_default() += 1;
        }
    }
    let target_guid = if has_column(conn, "target", "guid") {
        "guid"
    } else {
        "NULL"
    };
    let mut targets_of = conn.prepare(&format!(
        "SELECT Id, name, {target_guid} FROM target WHERE projectid = ?1 ORDER BY Id"
    ))?;
    let has_plans = table_exists(conn, "exposureplan");
    let plans_of = |target: TargetId| -> Result<usize> {
        if !has_plans {
            return Ok(0);
        }
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM exposureplan WHERE targetid = ?1",
            [target],
            |row| row.get::<_, i64>(0),
        )? as usize)
    };
    // Planning's records in this database: a project deletion removes those
    // of its targets, so a project with any stays.
    let planned_projects = guids_in(conn, "psf_guard_director_project", "project_guid")?;
    let mut planned_targets = HashSet::new();
    for table in [
        "psf_guard_director_target",
        "psf_guard_director_plan",
        "psf_guard_collaboration_plan",
    ] {
        planned_targets.extend(guids_in(conn, table, "target_guid")?);
    }
    // Targets a merge took a light from, now or before: an empty target
    // that never lost one to a merge is left as it is.
    let merged_from = guids_in(conn, "psf_guard_merged_light", "target_guid")?;
    let losing: HashSet<TargetId> = plan.removed().filter_map(|light| light.target_id).collect();
    let lower = |guid: &Option<String>| guid.as_ref().map(|guid| guid.trim().to_lowercase());
    for (project_id, name, guid, state) in projects {
        let targets: Vec<(TargetId, String, Option<String>)> = targets_of
            .query_map([project_id], |row| {
                Ok((
                    row.get(0)?,
                    row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    row.get(2)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let emptied = |(id, _, guid): &(TargetId, String, Option<String>)| {
            lights_in_target.get(id).copied().unwrap_or(0) == 0
                && (losing.contains(id)
                    || lower(guid).is_some_and(|guid| merged_from.contains(&guid)))
        };
        // Only a project a merge emptied is this repair's to delete.
        if lights_in_project.get(&project_id).copied().unwrap_or(0) > 0
            || targets
                .iter()
                .any(|(id, _, _)| lights_in_target.get(id).copied().unwrap_or(0) > 0)
            || !targets.iter().any(emptied)
        {
            continue;
        }
        let keep = |reason: &str| KeptProject {
            id: project_id,
            name: name.clone(),
            reason: reason.into(),
        };
        let guid = lower(&guid);
        if guid.as_ref().is_some_and(|guid| {
            keepers.planned_projects.contains(guid) || planned_projects.contains(guid)
        }) {
            plan.kept_projects.push(keep("a Director plan uses it"));
            continue;
        }
        if targets
            .iter()
            .any(|(_, _, guid)| lower(guid).is_some_and(|guid| planned_targets.contains(&guid)))
        {
            plan.kept_projects
                .push(keep("Planning uses one of its targets"));
            continue;
        }
        if state == Some(1) {
            plan.kept_projects
                .push(keep("it is active in Target Scheduler"));
            continue;
        }
        if !targets.iter().all(emptied) {
            plan.kept_projects
                .push(keep("a merge did not empty all of its targets"));
            continue;
        }
        let mut exposure_plans = 0;
        for (id, _, _) in &targets {
            exposure_plans += plans_of(*id)?;
        }
        plan.projects.push(EmptyProject {
            id: project_id,
            name,
            targets: targets.iter().map(|(_, name, _)| name.clone()).collect(),
            exposure_plans,
        });
    }
    Ok(())
}

/// What the plan touches, hashed: each light's row, grade and plan, and each
/// project's and target's rows. Exposure plans are listed by Id.
fn digest(conn: &Connection, plan: &FoldPlan) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut light = |label: u8, light: &Light| {
        hasher.update([label]);
        hasher.update(light.id.to_le_bytes());
        hasher.update(light.guid.as_bytes());
        hasher.update([0]);
        hasher.update(light.grade.to_le_bytes());
        hasher.update(light.exposure_id.unwrap_or(-1).to_le_bytes());
        hasher.update(light.target_id.unwrap_or(TargetId(-1)).to_le_bytes());
    };
    for group in &plan.groups {
        light(b'G', &group.kept);
        for copy in &group.copies {
            light(b'C', copy);
        }
    }
    for held in &plan.held {
        light(b'H', &held.kept);
        for copy in &held.copies {
            light(b'c', copy);
        }
    }
    let has_plans = table_exists(conn, "exposureplan");
    let plan_ids = |target: i64| -> Result<Vec<i64>> {
        if !has_plans {
            return Ok(Vec::new());
        }
        let mut statement =
            conn.prepare_cached("SELECT Id FROM exposureplan WHERE targetid = ?1 ORDER BY Id")?;
        let rows = statement.query_map([target], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    };
    let mut ids: Vec<(u8, i64, Vec<i64>)> = Vec::new();
    for project in &plan.projects {
        let mut statement =
            conn.prepare_cached("SELECT Id FROM target WHERE projectid = ?1 ORDER BY Id")?;
        let targets: Vec<i64> = statement
            .query_map([project.id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        ids.push((b'P', i64::from(project.id), targets.clone()));
        for target in targets {
            ids.push((b'E', target, plan_ids(target)?));
        }
    }
    for (label, id, children) in ids {
        hasher.update([label]);
        hasher.update(id.to_le_bytes());
        for child in children {
            hasher.update(child.to_le_bytes());
        }
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// How [`fold`] ended.
#[derive(Debug, Clone)]
pub enum FoldOutcome {
    /// It did what the plan lists.
    Folded(FoldPlan),
    /// The catalog changed since the preview, so nothing changed. The plan
    /// is the new preview.
    Changed(FoldPlan),
}

/// Fold each group into its kept light and delete the empty projects, in
/// one transaction. With `digest`, refuse when the plan made inside the
/// transaction has another one.
pub fn fold(conn: &mut Connection, digest: Option<&str>, keepers: &Keepers) -> Result<FoldOutcome> {
    fold_with(conn, digest, keepers, || Ok(()))
}

/// [`fold`], calling `before_write` once the plan inside the transaction
/// matches and has something to do, before anything is written. The
/// transaction holds the write lock, so a copy taken there is the catalog
/// the plan was made from.
fn fold_with(
    conn: &mut Connection,
    digest: Option<&str>,
    keepers: &Keepers,
    before_write: impl FnOnce() -> Result<()>,
) -> Result<FoldOutcome> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let plan = plan(&tx, keepers)?;
    if digest.is_some_and(|digest| digest != plan.digest) {
        return Ok(FoldOutcome::Changed(plan));
    }
    if plan.is_empty() {
        return Ok(FoldOutcome::Folded(plan));
    }
    before_write()?;
    let now = now();
    let removal = LightRemoval::new(&tx)?;
    let has_plans = has_column(&tx, "exposureplan", "accepted");
    let dates_rejects = table_exists(&tx, "psf_guard_rejected_at");
    for group in &plan.groups {
        let kept = &group.kept;
        if let Some(copy) = group.grade_from.map(|index| &group.copies[index]) {
            tx.execute(
                "UPDATE acquiredimage SET gradingStatus = ?1, rejectreason = ?2 WHERE Id = ?3",
                params![copy.grade, copy.reject_reason, kept.id],
            )?;
            // A reject keeps the date it was rejected on.
            if copy.grade == 2 && dates_rejects {
                tx.execute(
                    "UPDATE OR IGNORE psf_guard_rejected_at SET acquired_image_guid = ?1
                     WHERE acquired_image_guid = ?2",
                    params![kept.guid, copy.guid],
                )?;
            }
            // Target Scheduler's plan counts one more accepted frame. Its
            // counters are moved by one, not counted again, so a counter
            // that already differs from the catalog's lights never drops.
            if copy.grade == 1
                && has_plans
                && let Some(exposure_id) = kept.exposure_id
            {
                tx.execute(
                    "UPDATE exposureplan SET accepted = accepted + 1 WHERE Id = ?1",
                    [exposure_id],
                )?;
            }
        }
        for copy in &group.copies {
            removal.remove(&tx, kept, copy, now)?;
            removal.uncount(&tx, copy, copy.grade == 1)?;
        }
    }
    for project in &plan.projects {
        let Some(removal) = project_removal::plan(&tx, project.id, &keepers.reported)? else {
            continue;
        };
        if removal.frames.total > 0 {
            anyhow::bail!(
                "project {} still has {} lights; nothing was changed",
                project.name,
                removal.frames.total
            );
        }
        project_removal::remove_planned(&tx, &removal, now)?;
    }
    psf_stacking::db::record_rejection_times(&tx)?;
    tx.commit()?;
    Ok(FoldOutcome::Folded(plan))
}

/// What a fold on a database file did, and the copy taken first; no copy
/// when there was nothing to do or the catalog changed.
#[derive(Debug)]
pub struct RepairOutcome {
    pub outcome: FoldOutcome,
    pub backup: Option<PathBuf>,
}

/// The whole repair on a database file: refuse a file this process cannot
/// write, then fold, copying the file beside itself first when there is
/// something to do. Runs on its own connection.
pub fn repair_database(
    path: &std::path::Path,
    digest: Option<&str>,
    keepers: &Keepers,
) -> Result<RepairOutcome> {
    let mut conn = crate::ts_guids::open_existing(path, true)?;
    repair_on(&mut conn, path, digest, keepers)
}

/// [`repair_database`] on `conn`, a connection to the file at `path` that
/// can write, such as the server's writer.
pub fn repair_on(
    conn: &mut rusqlite::Connection,
    path: &std::path::Path,
    digest: Option<&str>,
    keepers: &Keepers,
) -> Result<RepairOutcome> {
    if conn.is_readonly(rusqlite::MAIN_DB)? {
        anyhow::bail!(
            "{} is read only here; nothing was copied or changed",
            path.display()
        );
    }
    // The copy is taken inside the fold's transaction, once its plan
    // matches the preview: a catalog that changed is neither copied nor
    // changed.
    let mut backup = None;
    let outcome = fold_with(conn, digest, keepers, || {
        backup = Some(crate::ts_guids::backup_beside_as(path, "imported-copies")?);
        Ok(())
    })?;
    Ok(RepairOutcome { outcome, backup })
}

#[cfg(test)]
mod tests;
