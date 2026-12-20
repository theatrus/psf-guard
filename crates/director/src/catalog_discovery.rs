//! Read-only TS exchange discovery. Local row IDs locate evidence, never identity.

use super::*;
use crate::Host;
use psf_stacking::ids::DatabaseId;
use psf_stacking::ids::ProjectId;
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write as _,
    path::Path,
    time::Duration,
};

const MAX_PROJECTS: usize = 4096;
const MAX_TEXT_BYTES: usize = 512;

#[derive(Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[derive(ts_rs::TS)]
enum Issue {
    MissingProjectGuid,
    InvalidProjectGuid,
    DuplicateProjectGuid,
    MissingProfileId,
    InvalidProfileId,
    InvalidProjectName,
}

#[derive(Debug, Serialize, ts_rs::TS)]
#[ts(rename = "DirectorDiscoveredProject")]
struct Project {
    source_row_id: ProjectId,
    source_project_guid: Option<Uuid>,
    source_profile_id: Option<String>,
    name: Option<String>,
    issues: Vec<Issue>,
}

#[derive(Debug, Serialize, ts_rs::TS)]
struct Profile {
    source_profile_id: String,
    project_count: usize,
}

#[derive(Debug, Serialize, ts_rs::TS)]
pub struct Evidence {
    has_project_guid: bool,
    has_profile_id: bool,
    projects: Vec<Project>,
    profiles: Vec<Profile>,
}

impl Evidence {
    /// Source rows that carry a usable GUID and profile: `(guid, row id,
    /// name, profile)`. A row with an issue is not identified.
    pub fn identified_projects(
        &self,
    ) -> impl Iterator<Item = (Uuid, ProjectId, Option<&str>, &str)> {
        self.projects.iter().filter_map(|project| {
            let guid = project.source_project_guid?;
            let profile = project.source_profile_id.as_deref()?;
            project.issues.is_empty().then_some((
                guid,
                project.source_row_id,
                project.name.as_deref(),
                profile,
            ))
        })
    }

    pub fn mapping_names(
        &self,
        mappings: &[psf_guard_director_meta::catalog::ProjectMapping],
    ) -> Result<Vec<String>, Error> {
        mappings
            .iter()
            .map(|mapping| {
                let project = self
                    .projects
                    .iter()
                    .find(|project| {
                        project.source_project_guid == Some(mapping.source_project_guid)
                    })
                    .ok_or(Error::Conflict)?;
                if !project.issues.is_empty()
                    || project.source_profile_id.as_deref()
                        != Some(mapping.source_profile_id.as_str())
                {
                    return Err(Error::Conflict);
                }
                project.name.clone().ok_or(Error::Conflict)
            })
            .collect()
    }
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorDiscovery")]
pub struct Discovery {
    catalog_slug: DatabaseId,
    catalog_name: String,
    catalog_identity: Option<psf_guard_director_meta::CatalogIdentity>,
    // An optimistic-preview token, not a catalog identity or execution authority.
    snapshot_digest: String,
    evidence: Evidence,
}

#[derive(Debug)]
pub enum DiscoveryError {
    Api(Error),
    UnsupportedSchema,
    TooManyProjects,
    MissingCatalog,
}

impl From<Error> for DiscoveryError {
    fn from(error: Error) -> Self {
        Self::Api(error)
    }
}
impl From<rusqlite::Error> for DiscoveryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Api(StoreError::Sqlite(error).into())
    }
}
impl IntoResponse for DiscoveryError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Api(error) => return error.into_response(),
            Self::UnsupportedSchema => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Catalog has no supported project table",
            ),
            Self::TooManyProjects => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Catalog discovery supports at most 4096 projects; no partial result was returned",
            ),
            Self::MissingCatalog => (StatusCode::NOT_FOUND, "Catalog not found"),
        };
        (status, Json(ApiResponse::<()>::error(message.into()))).into_response()
    }
}

pub async fn discover<S: Host>(
    State(state): State<Arc<S>>,
    axum::extract::Path(slug): axum::extract::Path<DatabaseId>,
) -> Result<Json<ApiResponse<Discovery>>, DiscoveryError> {
    let service = enabled(&state)?;
    let catalog = state
        .get_database(&slug)
        .ok_or(DiscoveryError::MissingCatalog)?;
    let permit = admit(&service.discovery_admission).await?;
    let result = tokio::task::spawn_blocking(move || {
        // Cancellation keeps admission held until the SQLite read actually ends.
        let _permit = permit;
        let (evidence, catalog_identity) =
            read_snapshot(Path::new(&catalog.catalog().database_path.as_str()))?;
        let bytes =
            serde_json::to_vec(&(&evidence, catalog_identity)).map_err(|_| Error::Internal)?;
        let snapshot_digest = digest(&bytes);
        Ok::<_, DiscoveryError>(Discovery {
            catalog_slug: catalog.catalog().id.clone(),
            catalog_name: catalog.catalog().name.clone(),
            catalog_identity,
            snapshot_digest,
            evidence,
        })
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "Director catalog discovery worker failed");
        Error::Internal
    })??;
    Ok(Json(ApiResponse::success(result)))
}

pub fn digest(bytes: &[u8]) -> String {
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(digest, "{byte:02x}").expect("writing to a String cannot fail");
    }
    digest
}

#[cfg(test)]
fn read_catalog(path: &Path) -> Result<Evidence, DiscoveryError> {
    read_snapshot(path).map(|(evidence, _)| evidence)
}

fn read_snapshot(
    path: &Path,
) -> Result<(Evidence, Option<psf_guard_director_meta::CatalogIdentity>), DiscoveryError> {
    let mut connection =
        psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
    // Interactive discovery should return retryable busy instead of waiting for
    // the full sync timeout. No shared request connection or meta lock is held.
    connection.busy_timeout(Duration::from_secs(2))?;
    let tx = connection.transaction()?;
    let evidence = read_evidence(&tx)?;
    let identity = psf_guard_core::catalog_identity::read(&tx).map_err(Error::from)?;
    tx.commit()?;
    Ok((evidence, identity))
}

pub fn read_evidence(connection: &Connection) -> Result<Evidence, DiscoveryError> {
    if !connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='project' COLLATE NOCASE)",
        [], |row| row.get::<_, bool>(0),
    )? {
        return Err(DiscoveryError::UnsupportedSchema);
    }
    let mut columns = connection.prepare("PRAGMA table_info(project)")?;
    let columns = columns
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    let has = |name: &str| {
        columns
            .iter()
            .any(|column| column.eq_ignore_ascii_case(name))
    };
    if !has("id") || !has("name") {
        return Err(DiscoveryError::UnsupportedSchema);
    }
    let has_project_guid = has("guid");
    let has_profile_id = has("profileId");
    let guid = if has_project_guid { "guid" } else { "NULL" };
    let profile = if has_profile_id { "profileId" } else { "NULL" };
    let mut statement = connection.prepare(&format!(
        "SELECT Id, name, {guid}, {profile} FROM project ORDER BY Id LIMIT ?1"
    ))?;
    let mut rows = statement.query([(MAX_PROJECTS + 1) as i64])?;
    let mut projects = Vec::new();
    let mut guid_counts = HashMap::new();
    let mut profile_counts = BTreeMap::new();
    while let Some(row) = rows.next()? {
        if projects.len() == MAX_PROJECTS {
            return Err(DiscoveryError::TooManyProjects);
        }
        let mut issues = Vec::new();
        let name = text(row.get_ref(1)?);
        if name.is_none() {
            issues.push(Issue::InvalidProjectName);
        }
        let raw_guid = row.get_ref(2)?;
        let source_project_guid = text(raw_guid)
            .and_then(|s| Uuid::parse_str(&s).ok())
            .filter(|id| !id.is_nil());
        if let Some(guid) = source_project_guid {
            *guid_counts.entry(guid).or_insert(0usize) += 1;
        } else {
            issues.push(if matches!(raw_guid, ValueRef::Null) {
                Issue::MissingProjectGuid
            } else {
                Issue::InvalidProjectGuid
            });
        }
        let raw_profile = row.get_ref(3)?;
        let source_profile_id = text(raw_profile);
        if let Some(profile) = &source_profile_id {
            *profile_counts.entry(profile.clone()).or_insert(0usize) += 1;
        } else {
            issues.push(if matches!(raw_profile, ValueRef::Null) {
                Issue::MissingProfileId
            } else {
                Issue::InvalidProfileId
            });
        }
        projects.push(Project {
            source_row_id: row.get(0).map_err(|_| DiscoveryError::UnsupportedSchema)?,
            source_project_guid,
            source_profile_id,
            name,
            issues,
        });
    }
    for project in &mut projects {
        if project
            .source_project_guid
            .is_some_and(|id| guid_counts[&id] > 1)
        {
            project.issues.push(Issue::DuplicateProjectGuid);
        }
    }
    Ok(Evidence {
        has_project_guid,
        has_profile_id,
        projects,
        profiles: profile_counts
            .into_iter()
            .map(|(source_profile_id, project_count)| Profile {
                source_profile_id,
                project_count,
            })
            .collect(),
    })
}

fn text(value: ValueRef<'_>) -> Option<String> {
    let ValueRef::Text(bytes) = value else {
        return None;
    };
    if bytes.len() > MAX_TEXT_BYTES {
        return None;
    }
    let value = std::str::from_utf8(bytes).ok()?;
    if value.trim().is_empty() || value.chars().any(char::is_control) {
        return None;
    }
    Some(value.to_owned())
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Discovery>(),
        declaration::<Evidence>(),
        declaration::<Issue>(),
        declaration::<Profile>(),
        declaration::<Project>(),
    ]
};

#[cfg(test)]
mod tests;
