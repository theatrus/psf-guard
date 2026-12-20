//! Explicit operator preview/apply; never a startup or source-sync side effect.
use super::*;
use crate::Host;
use psf_guard_core::catalog_identity;
use psf_guard_director_meta::{catalog::ProjectMapping, CatalogIdentity};
use psf_stacking::ids::DatabaseId;
use rusqlite::{OpenFlags, TransactionBehavior};
use std::time::Duration;

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorAdoptionPlan")]
pub struct Plan {
    catalog_id: Uuid,
    mappings: Vec<ProjectMapping>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(ts_rs::TS)]
#[ts(rename = "DirectorAdoptionApply")]
pub struct Apply {
    plan: Plan,
    preview_digest: String,
}

#[derive(Serialize, ts_rs::TS)]
struct ReviewedMapping {
    mapping: ProjectMapping,
    source_name: String,
    project: NamedIdentity,
    rig: NamedIdentity,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorAdoptionReport")]
pub struct Report {
    catalog_identity: CatalogIdentity,
    preview_digest: String,
    mappings: Vec<ReviewedMapping>,
    applied: bool,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(rename = "DirectorMappingPage")]
pub struct MappingInventory {
    catalog_identity: Option<CatalogIdentity>,
    rig: Option<NamedIdentity>,
    items: Vec<ProjectMapping>,
    next_after: Option<Uuid>,
}

pub async fn mappings<S: Host>(
    State(state): State<Arc<S>>,
    Path(slug): Path<DatabaseId>,
    axum::extract::Query(page): axum::extract::Query<Page>,
) -> Result<Json<ApiResponse<MappingInventory>>, AdoptionError> {
    let service = enabled(&state)?;
    if !(1..=256).contains(&page.limit) || page.after.is_some_and(|id| id.is_nil()) {
        return Err(Error::Invalid.into());
    }
    let catalog = state.get_database(&slug).ok_or(Error::Missing)?;
    let permit = admit(&service.discovery_admission).await?;
    let identity = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let connection =
            psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
                FilePath::new(&catalog.catalog().database_path.as_str()),
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(StoreError::from)
            .map_err(Error::from)?;
        connection
            .busy_timeout(Duration::from_secs(2))
            .map_err(StoreError::from)
            .map_err(Error::from)?;
        catalog_identity::read(&connection).map_err(Error::from)
    })
    .await
    .map_err(|error| {
        tracing::error!(%error, "Director catalog mapping discovery worker failed");
        Error::Internal
    })??;
    let inventory = service
        .query(move |store| {
            let Some(identity) = identity else {
                return Ok(MappingInventory {
                    catalog_identity: None,
                    rig: None,
                    items: vec![],
                    next_after: None,
                });
            };
            match store.catalog_identity(identity.id)? {
                Some(registered) if registered != identity => return Err(StoreError::Conflict),
                None => {
                    return Ok(MappingInventory {
                        catalog_identity: Some(identity),
                        rig: None,
                        items: vec![],
                        next_after: None,
                    })
                }
                _ => {}
            }
            let mappings = store.catalog_project_mappings(identity.id, page.after, page.limit)?;
            Ok(MappingInventory {
                catalog_identity: Some(identity),
                rig: store.catalog_rig(identity.id)?.map(|binding| binding.rig),
                items: mappings.items,
                next_after: mappings.next_after,
            })
        })
        .await?;
    Ok(Json(ApiResponse::success(inventory)))
}

pub async fn preview<S: Host>(
    State(state): State<Arc<S>>,
    Path(slug): Path<DatabaseId>,
    Json(plan): Json<Plan>,
) -> Result<Json<ApiResponse<Report>>, AdoptionError> {
    execute(state, slug, plan, None).await
}

pub async fn apply<S: Host>(
    State(state): State<Arc<S>>,
    Path(slug): Path<DatabaseId>,
    Json(request): Json<Apply>,
) -> Result<Json<ApiResponse<Report>>, AdoptionError> {
    if request.preview_digest.len() != 64
        || !request
            .preview_digest
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return Err(Error::Invalid.into());
    }
    execute(state, slug, request.plan, Some(request.preview_digest)).await
}

async fn execute<S: Host>(
    state: Arc<S>,
    slug: DatabaseId,
    plan: Plan,
    expected: Option<String>,
) -> Result<Json<ApiResponse<Report>>, AdoptionError> {
    // A preview reads the file; applying writes its identity table.
    let service = if expected.is_some() {
        writable(&state)?
    } else {
        enabled(&state)?
    };
    let mut projects = std::collections::HashSet::new();
    if plan.catalog_id.is_nil()
        || !(1..=256).contains(&plan.mappings.len())
        || plan
            .mappings
            .iter()
            .any(|mapping| mapping.catalog_id != plan.catalog_id)
        || plan
            .mappings
            .iter()
            .any(|mapping| !projects.insert(mapping.source_project_guid))
    {
        return Err(Error::Invalid.into());
    }
    let catalog = state.get_database(&slug).ok_or(Error::Missing)?;
    // Both permits stay with the worker on HTTP cancellation. Only this workflow
    // needs both; other metadata and discovery operations use one each.
    let catalog_permit = admit(&service.discovery_admission).await?;
    let report = service
        .clone()
        .with_writer(move |store| {
            let _catalog_permit = catalog_permit;
            let applying = expected.is_some();
            let flags = if applying {
                OpenFlags::SQLITE_OPEN_READ_WRITE
            } else {
                OpenFlags::SQLITE_OPEN_READ_ONLY
            };
            let mut connection =
                psf_guard_core::scheduler_connection::open_scheduler_connection_with_flags(
                    FilePath::new(&catalog.catalog().database_path.as_str()),
                    flags | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
                .map_err(StoreError::from)
                .map_err(Error::from)?;
            connection
                .busy_timeout(Duration::from_secs(2))
                .map_err(StoreError::from)
                .map_err(Error::from)?;
            let mut tx = connection
                .transaction_with_behavior(if applying {
                    TransactionBehavior::Immediate
                } else {
                    TransactionBehavior::Deferred
                })
                .map_err(StoreError::from)
                .map_err(Error::from)?;
            let evidence = catalog_discovery::read_evidence(&tx)?;
            let source_names = evidence.mapping_names(&plan.mappings)?;
            let saved_identity = catalog_identity::read(&tx)?;
            let (identity, require_new) = super::reviewed_identity(
                store,
                saved_identity,
                service.instance_id,
                catalog.catalog().database_path.as_str(),
                plan.catalog_id,
            )?;
            if identity.id != plan.catalog_id {
                return Err(Error::Conflict.into());
            }

            // Finish discovery before taking the shared metadata mutex.
            store
                .preview_catalog_adoption(identity, &plan.mappings, require_new)
                .map_err(Error::from)?;
            let mappings = plan
                .mappings
                .iter()
                .zip(source_names)
                .map(|(mapping, source_name)| {
                    Ok(ReviewedMapping {
                        mapping: mapping.clone(),
                        source_name,
                        project: store
                            .project(mapping.project_id)
                            .map_err(Error::from)?
                            .ok_or(Error::Missing)?,
                        rig: store
                            .rig(mapping.rig_id)
                            .map_err(Error::from)?
                            .ok_or(Error::Missing)?,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            // A preview binds the exact evidence, choices, names/revisions, instance,
            // and registered locator. The locator is hashed, never returned as identity.
            let bytes = serde_json::to_vec(&(
                &plan,
                identity,
                &evidence,
                &mappings,
                service.instance_id,
                &catalog.catalog().id.as_str(),
                &catalog.catalog().name.as_str(),
                &catalog.catalog().database_path.as_str(),
            ))
            .map_err(|_| Error::Internal)?;
            let digest = catalog_discovery::digest(&bytes);
            if expected
                .as_ref()
                .is_some_and(|expected| expected != &digest)
            {
                return Err(Error::Conflict.into());
            }
            if applying {
                // Two SQLite files cannot share this transaction. Keep durable lineage
                // after a coordinator failure; the identical request can finish later.
                store
                    .adopt_catalog_projects_after(identity, &plan.mappings, require_new, || {
                        catalog_identity::adopt(&mut tx, identity).map_err(
                            |error| match error {
                                catalog_identity::Error::Sqlite(error) => StoreError::Sqlite(error),
                                catalog_identity::Error::Conflict => StoreError::Conflict,
                                catalog_identity::Error::InvalidIdentity => {
                                    StoreError::InvalidInput
                                }
                                catalog_identity::Error::InvalidRecord => {
                                    StoreError::CorruptDatabase
                                }
                                catalog_identity::Error::UnsupportedVersion => {
                                    StoreError::UnsupportedSchema
                                }
                            },
                        )?;
                        tx.commit().map_err(StoreError::from)
                    })
                    .map_err(Error::from)?;
            } else {
                tx.commit().map_err(StoreError::from).map_err(Error::from)?;
            }
            Ok::<_, AdoptionError>(Report {
                catalog_identity: identity,
                preview_digest: digest,
                mappings,
                applied: applying,
            })
        })
        .await?;
    Ok(Json(ApiResponse::success(report)))
}

pub enum AdoptionError {
    Api(Error),
    Discovery(catalog_discovery::DiscoveryError),
    RigConflict,
}

impl From<Error> for AdoptionError {
    fn from(error: Error) -> Self {
        Self::Api(error)
    }
}
impl From<catalog_discovery::DiscoveryError> for AdoptionError {
    fn from(error: catalog_discovery::DiscoveryError) -> Self {
        Self::Discovery(error)
    }
}
impl From<catalog_identity::Error> for AdoptionError {
    fn from(error: catalog_identity::Error) -> Self {
        Self::Api(error.into())
    }
}
impl IntoResponse for AdoptionError {
    fn into_response(self) -> Response {
        match self {
            Self::Api(error) => error.into_response(),
            Self::Discovery(error) => error.into_response(),
            Self::RigConflict => (StatusCode::CONFLICT, Json(ApiResponse::<()>::error(
                "Database has conflicting prototype rig associations; review its existing links before enabling planning".into()
            ))).into_response(),
        }
    }
}

/// The types this module's routes send and receive, for the browser's
/// generated types (`psf_guard::server::api_types`).
#[cfg(any(test, feature = "test-support"))]
pub const API_TYPES: &[psf_guard_api::declarations::Declaration] = {
    use psf_guard_api::declarations::declaration;
    &[
        declaration::<Plan>(),
        declaration::<Apply>(),
        declaration::<MappingInventory>(),
        declaration::<Report>(),
        declaration::<ReviewedMapping>(),
    ]
};
