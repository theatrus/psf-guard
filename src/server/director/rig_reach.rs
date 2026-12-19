//! Whether what the server has for a rig reaches it: when its plugins last
//! pulled planning, grades or the program, and the problems that stop them,
//! such as a plugin that sends captures but no longer pulls, or a pairing
//! made twice. Live and the MCP tools show these per rig.

use super::night_plans::Runtime;
use crate::db_registry::{RemoteClientKind, RemoteImageUploadConfig};
use crate::server::remote_audit::{AuditAction, AuditOutcome, RemoteAuditLog};
use crate::server::rig_plugins::SyncContact;
use psf_guard_director_meta::client::Client;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

const HOUR_MS: u64 = 60 * 60 * 1000;
/// A Sync plugin that sent captures within this long, and pulled no
/// planning in as long, is reported: its rig runs on planning the server
/// may have changed since.
const PLANNING_PULL_DUE_MS: u64 = 3 * 24 * HOUR_MS;
/// A Director rig that called within this long counts as active.
const ACTIVE_WITHIN_MS: u64 = 24 * HOUR_MS;
/// A Director rig that is active, and pulled no program for this long
/// before its newest call, is reported.
const PROGRAM_PULL_DUE_MS: u64 = 6 * HOUR_MS;

/// What reached one rig, and what stops the rest.
#[derive(Debug, Default, Serialize, PartialEq, ts_rs::TS)]
#[ts(rename = "DirectorRigReach")]
pub(super) struct RigReach {
    /// When the Sync plugin last pulled planning: an export of planning, or
    /// of the whole catalog, that worked.
    pub(super) planning_pulled_ms: Option<u64>,
    /// When the Sync plugin last pulled grades.
    pub(super) grades_pulled_ms: Option<u64>,
    /// When the Sync plugin last sent its captures: a merge applied here.
    pub(super) merged_ms: Option<u64>,
    /// When rig scheduling last changed the rig's projects.
    pub(super) scheduling_applied_ms: Option<u64>,
    /// An activation or rig scheduling changed the rig's planning after the
    /// Sync plugin's newest planning pull, so N.I.N.A. does not have it yet.
    /// Only for a Target Scheduler rig whose plugin pulls its planning.
    pub(super) changes_waiting: bool,
    pub(super) problems: Vec<RigProblem>,
}

/// Something that keeps the server's changes from a rig, or its captures
/// from the server.
#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorRigProblem")]
pub(super) enum RigProblem {
    /// The Sync plugin sends captures, but has pulled no planning for three
    /// days or more: N.I.N.A. runs without the server's changes.
    PlanningNotPulled {
        merged_ms: u64,
        planning_pulled_ms: Option<u64>,
        changes_waiting: bool,
    },
    /// The rig calls in, but the Director plugin has pulled no program for
    /// six hours or more before that. `active_from` is the plugin whose call
    /// was newest: `target_scheduler` when only the Sync plugin still calls.
    ProgramNotPulled {
        active_ms: u64,
        #[ts(type = "'director' | 'target_scheduler'")]
        active_from: &'static str,
        program_pulled_ms: Option<u64>,
    },
    /// Two or more pairings of one plugin share a name. Each pairing is one
    /// client; all but one are usually left from pairing again.
    DuplicatePairing {
        #[ts(type = "'sync' | 'director'")]
        plugin: &'static str,
        name: String,
        clients: Vec<PairedClient>,
    },
    /// The database accepts the Sync plugin, but no plugin is paired with
    /// it or with the rig, so nothing reaches the rig.
    NoPluginPaired,
}

/// One pairing, for telling a stale one from the one in use.
#[derive(Debug, Serialize, PartialEq, ts_rs::TS)]
#[ts(rename = "DirectorPairedClient")]
pub(super) struct PairedClient {
    /// The ID a removal takes.
    pub(super) client_id: String,
    pub(super) paired_at_ms: u64,
    /// Sync pairings only: when this pairing last called.
    pub(super) last_contact_ms: Option<u64>,
    /// Sync pairings only: the plugin version it last reported.
    pub(super) version: Option<String>,
}

/// The Sync plugin's newest exchanges with one database that worked.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct SyncPulls {
    pub(super) merged_ms: Option<u64>,
    pub(super) planning_pulled_ms: Option<u64>,
    pub(super) grades_pulled_ms: Option<u64>,
}

impl SyncPulls {
    pub(super) fn read(audit: &RemoteAuditLog, catalog_id: &str) -> Self {
        let worked = |action, operation| {
            audit
                .latest_of(catalog_id, action, Some(operation))
                .filter(|entry| entry.outcome == AuditOutcome::Ok)
                .map(|entry| entry.at_ms.max(0) as u64)
        };
        Self {
            merged_ms: worked(AuditAction::Apply, "merge"),
            planning_pulled_ms: worked(AuditAction::Export, "push_planning")
                .max(worked(AuditAction::Export, "merge")),
            grades_pulled_ms: worked(AuditAction::Export, "push_grades"),
        }
    }
}

/// What [`reach`] reads for one rig.
pub(super) struct ReachInputs<'a> {
    pub(super) runtime: Runtime,
    /// The rig's real database is on a Sync peer, which takes planning by
    /// push rather than by pull.
    pub(super) on_peer: bool,
    pub(super) upload: Option<&'a RemoteImageUploadConfig>,
    /// Each Sync credential holder's last call to the rig's database.
    pub(super) sync_contacts: &'a BTreeMap<String, SyncContact>,
    pub(super) director_clients: &'a [Client],
    pub(super) pulls: SyncPulls,
    pub(super) program_pulled_ms: Option<u64>,
    /// The Director plugin's newest call: a status, check-in or upload.
    pub(super) director_active_ms: Option<u64>,
    /// The Sync plugin's newest call.
    pub(super) sync_active_ms: Option<u64>,
    /// The newest activation of a plan on the rig, or rig scheduling write.
    pub(super) planning_changed_ms: Option<u64>,
    pub(super) scheduling_applied_ms: Option<u64>,
    pub(super) now: u64,
}

pub(super) fn reach(inputs: ReachInputs<'_>) -> RigReach {
    let ReachInputs {
        runtime,
        on_peer,
        upload,
        sync_contacts,
        director_clients,
        pulls,
        program_pulled_ms,
        director_active_ms,
        sync_active_ms,
        planning_changed_ms,
        scheduling_applied_ms,
        now,
    } = inputs;
    let sync_paired = upload.is_some_and(|config| config.has_client_of(RemoteClientKind::Plugin));
    let pulls_planning = runtime == Runtime::TargetScheduler && !on_peer && sync_paired;
    let changes_waiting = pulls_planning
        && planning_changed_ms.is_some_and(|changed| {
            pulls
                .planning_pulled_ms
                .is_none_or(|pulled| changed > pulled)
        });
    let mut problems = Vec::new();
    if pulls_planning
        && let Some(merged_ms) = pulls.merged_ms
        && now.saturating_sub(merged_ms) <= PLANNING_PULL_DUE_MS
        && pulls
            .planning_pulled_ms
            .is_none_or(|pulled| now.saturating_sub(pulled) > PLANNING_PULL_DUE_MS)
    {
        problems.push(RigProblem::PlanningNotPulled {
            merged_ms,
            planning_pulled_ms: pulls.planning_pulled_ms,
            changes_waiting,
        });
    }
    if runtime == Runtime::Director {
        let newest = match (director_active_ms, sync_active_ms) {
            (Some(director), Some(sync)) if sync > director => Some((sync, "target_scheduler")),
            (Some(director), _) => Some((director, "director")),
            (None, Some(sync)) => Some((sync, "target_scheduler")),
            (None, None) => None,
        };
        if let Some((active_ms, active_from)) = newest
            && now.saturating_sub(active_ms) <= ACTIVE_WITHIN_MS
            && program_pulled_ms
                .is_none_or(|pulled| active_ms.saturating_sub(pulled) > PROGRAM_PULL_DUE_MS)
        {
            problems.push(RigProblem::ProgramNotPulled {
                active_ms,
                active_from,
                program_pulled_ms,
            });
        }
    }
    if let Some(config) = upload {
        problems.extend(duplicates(
            "sync",
            config
                .clients
                .iter()
                .filter(|client| client.kind == RemoteClientKind::Plugin)
                .map(|client| {
                    let contact = sync_contacts.get(&client.client_uuid);
                    (
                        client.name.as_str(),
                        PairedClient {
                            client_id: client.client_uuid.clone(),
                            paired_at_ms: (client.paired_at.max(0) as u64).saturating_mul(1000),
                            last_contact_ms: contact
                                .map(|contact| (contact.at.max(0) as u64).saturating_mul(1000)),
                            version: contact.and_then(|contact| contact.version.clone()),
                        },
                    )
                }),
        ));
    }
    problems.extend(duplicates(
        "director",
        director_clients.iter().map(|client| {
            (
                client.client_name.as_str(),
                PairedClient {
                    client_id: client.client_id.to_string(),
                    paired_at_ms: client.created_at_ms.max(0) as u64,
                    last_contact_ms: None,
                    version: None,
                },
            )
        }),
    ));
    if !on_peer
        && director_clients.is_empty()
        && upload.is_some_and(|config| {
            (config.sync_enabled || config.enabled)
                && !config.has_client_of(RemoteClientKind::Plugin)
                && !config.legacy_key_configured()
        })
    {
        problems.push(RigProblem::NoPluginPaired);
    }
    RigReach {
        planning_pulled_ms: pulls.planning_pulled_ms,
        grades_pulled_ms: pulls.grades_pulled_ms,
        merged_ms: pulls.merged_ms,
        scheduling_applied_ms,
        changes_waiting,
        problems,
    }
}

/// A problem for each name two or more pairings share, newest pairing first.
fn duplicates<'a>(
    plugin: &'static str,
    clients: impl Iterator<Item = (&'a str, PairedClient)>,
) -> Vec<RigProblem> {
    let mut by_name: BTreeMap<&str, Vec<PairedClient>> = BTreeMap::new();
    for (name, client) in clients {
        by_name.entry(name.trim()).or_default().push(client);
    }
    by_name
        .into_iter()
        .filter(|(_, clients)| clients.len() > 1)
        .map(|(name, mut clients)| {
            clients.sort_by_key(|client| std::cmp::Reverse(client.paired_at_ms));
            RigProblem::DuplicatePairing {
                plugin,
                name: name.to_owned(),
                clients,
            }
        })
        .collect()
}

/// When rig scheduling last changed each rig's projects. Kept in memory and
/// in a small file beside the planning store; losing the file loses only
/// these times.
pub(super) struct SchedulingApplied {
    path: Option<PathBuf>,
    at: Mutex<HashMap<Uuid, u64>>,
}

impl SchedulingApplied {
    pub(super) fn beside(store: &Path) -> Self {
        let path = store.with_file_name("rig-scheduling-applied.json");
        let at = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            path: Some(path),
            at: Mutex::new(at),
        }
    }

    pub(super) fn get(&self, rig: Uuid) -> Option<u64> {
        self.at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&rig)
            .copied()
    }

    /// Record a write and save the file. Call off the async runtime.
    pub(super) fn record(&self, rig: Uuid, at_ms: u64) {
        // The lock is held through the write, so an older snapshot never
        // replaces a newer one.
        let mut at = self
            .at
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        at.insert(rig, at_ms);
        let Some(path) = &self.path else { return };
        let temporary = path.with_extension("json.tmp");
        let written = serde_json::to_vec(&*at)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&temporary, bytes))
            .and_then(|()| std::fs::rename(&temporary, path));
        if let Err(error) = written {
            tracing::warn!(%error, "when rig scheduling was applied was not saved");
        }
    }
}

/// The types this module sends, for the browser's generated types
/// (`crate::server::api_types`).
#[cfg(test)]
pub(in crate::server) const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<RigReach>(),
        declaration::<RigProblem>(),
        declaration::<PairedClient>(),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db_registry::RemoteClient;

    const NOW: u64 = 100 * 24 * HOUR_MS;

    fn plugin(uuid: &str, name: &str, paired_at: i64) -> RemoteClient {
        RemoteClient {
            client_uuid: uuid.into(),
            name: name.into(),
            token_salt: String::new(),
            token_sha256: String::new(),
            paired_at,
            kind: RemoteClientKind::Plugin,
        }
    }

    fn config(clients: Vec<RemoteClient>) -> RemoteImageUploadConfig {
        RemoteImageUploadConfig {
            sync_enabled: true,
            clients,
            ..Default::default()
        }
    }

    fn inputs<'a>(
        runtime: Runtime,
        upload: Option<&'a RemoteImageUploadConfig>,
        contacts: &'a BTreeMap<String, SyncContact>,
    ) -> ReachInputs<'a> {
        ReachInputs {
            runtime,
            on_peer: false,
            upload,
            sync_contacts: contacts,
            director_clients: &[],
            pulls: SyncPulls::default(),
            program_pulled_ms: None,
            director_active_ms: None,
            sync_active_ms: None,
            planning_changed_ms: None,
            scheduling_applied_ms: None,
            now: NOW,
        }
    }

    #[test]
    fn a_plugin_that_merges_but_never_pulls_planning_is_reported() {
        let config = config(vec![plugin("a", "Observatory PC", 1)]);
        let contacts = BTreeMap::new();
        let mut rig = inputs(Runtime::TargetScheduler, Some(&config), &contacts);
        rig.pulls.merged_ms = Some(NOW - HOUR_MS);
        rig.planning_changed_ms = Some(NOW - 2 * HOUR_MS);
        let reach = reach(rig);
        assert!(reach.changes_waiting);
        assert_eq!(
            reach.problems,
            vec![RigProblem::PlanningNotPulled {
                merged_ms: NOW - HOUR_MS,
                planning_pulled_ms: None,
                changes_waiting: true,
            }]
        );
    }

    #[test]
    fn a_recent_planning_pull_or_an_idle_rig_is_not_reported() {
        let config = config(vec![plugin("a", "Observatory PC", 1)]);
        let contacts = BTreeMap::new();
        let mut pulled = inputs(Runtime::TargetScheduler, Some(&config), &contacts);
        pulled.pulls.merged_ms = Some(NOW - HOUR_MS);
        pulled.pulls.planning_pulled_ms = Some(NOW - 2 * 24 * HOUR_MS);
        pulled.planning_changed_ms = Some(NOW - 3 * 24 * HOUR_MS);
        let pulled = reach(pulled);
        assert!(pulled.problems.is_empty());
        assert!(!pulled.changes_waiting);

        let mut idle = inputs(Runtime::TargetScheduler, Some(&config), &contacts);
        idle.pulls.merged_ms = Some(NOW - 10 * 24 * HOUR_MS);
        assert!(reach(idle).problems.is_empty());

        // A rig on a peer takes planning by push.
        let mut peer = inputs(Runtime::TargetScheduler, Some(&config), &contacts);
        peer.on_peer = true;
        peer.pulls.merged_ms = Some(NOW - HOUR_MS);
        assert!(reach(peer).problems.is_empty());
    }

    #[test]
    fn a_director_rig_imaging_through_sync_without_its_program_is_reported() {
        let contacts = BTreeMap::new();
        let mut rig = inputs(Runtime::Director, None, &contacts);
        rig.program_pulled_ms = Some(NOW - 10 * 24 * HOUR_MS);
        rig.director_active_ms = Some(NOW - 10 * 24 * HOUR_MS);
        rig.sync_active_ms = Some(NOW - 60_000);
        assert_eq!(
            reach(rig).problems,
            vec![RigProblem::ProgramNotPulled {
                active_ms: NOW - 60_000,
                active_from: "target_scheduler",
                program_pulled_ms: Some(NOW - 10 * 24 * HOUR_MS),
            }]
        );

        let mut pulling = inputs(Runtime::Director, None, &contacts);
        pulling.program_pulled_ms = Some(NOW - HOUR_MS);
        pulling.director_active_ms = Some(NOW - 60_000);
        assert!(reach(pulling).problems.is_empty());

        let mut quiet = inputs(Runtime::Director, None, &contacts);
        quiet.director_active_ms = Some(NOW - 3 * 24 * HOUR_MS);
        assert!(reach(quiet).problems.is_empty());
    }

    #[test]
    fn pairings_that_share_a_name_are_listed_newest_first() {
        let config = config(vec![
            plugin("old", "Observatory PC", 10),
            plugin("new", "Observatory PC", 20),
            plugin("other", "Second PC", 15),
        ]);
        let contacts = BTreeMap::from([(
            "new".to_owned(),
            SyncContact {
                at: 30,
                version: Some("1.2.3".into()),
                capabilities: vec![],
            },
        )]);
        let problems = reach(inputs(Runtime::TargetScheduler, Some(&config), &contacts)).problems;
        assert_eq!(
            problems,
            vec![RigProblem::DuplicatePairing {
                plugin: "sync",
                name: "Observatory PC".into(),
                clients: vec![
                    PairedClient {
                        client_id: "new".into(),
                        paired_at_ms: 20_000,
                        last_contact_ms: Some(30_000),
                        version: Some("1.2.3".into()),
                    },
                    PairedClient {
                        client_id: "old".into(),
                        paired_at_ms: 10_000,
                        last_contact_ms: None,
                        version: None,
                    },
                ],
            }]
        );
    }

    #[test]
    fn a_database_open_to_sync_with_nothing_paired_is_reported() {
        let contacts = BTreeMap::new();
        let empty = config(vec![]);
        assert_eq!(
            reach(inputs(Runtime::TargetScheduler, Some(&empty), &contacts)).problems,
            vec![RigProblem::NoPluginPaired]
        );
        // A database without remote access is read here directly.
        assert!(reach(inputs(Runtime::TargetScheduler, None, &contacts))
            .problems
            .is_empty());
    }

    #[test]
    fn scheduling_times_survive_a_restart() {
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("director.sqlite");
        let rig = Uuid::new_v4();
        SchedulingApplied::beside(&store).record(rig, 42);
        assert_eq!(SchedulingApplied::beside(&store).get(rig), Some(42));
    }
}
