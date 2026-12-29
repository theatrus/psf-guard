//! Model Context Protocol server for agents.
//!
//! The endpoint sits inside the API router at `/api/mcp`, behind the same
//! middleware that guards the UI: a session cookie, a personal
//! `Authorization: Bearer psfg_…` token, or the open access a server with no
//! accounts gives its own machine. Each tool sends its request back through
//! that router as the caller (see [`api`]), so the read-only role, database
//! management and every handler's own checks apply to an agent exactly as
//! they do to a person.

use axum::http::Method;
use psf_stacking::ids::{ImageId, ProjectId, TargetId};
use rmcp::{
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    service::RequestContext,
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ErrorData as McpError, RoleServer, ServerHandler,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

use api::{Caller, Reply};
use psf_guard_api::error::AppError;
use psf_guard_core::catalog::Catalog;
use psf_guard_stack_preview::{LatestStackPreviews, StackGroupStatus, StackPreviewJob};
use psf_stacking::ids::DatabaseId;

pub mod api;
mod stacks;

const DEFAULT_IMAGE_LIMIT: i32 = 100;
const MAX_IMAGE_LIMIT: i32 = 1000;
/// The longest side `get_stack_image` returns by default, and its bounds.
const DEFAULT_STACK_IMAGE_SIZE: u32 = 1024;
const STACK_IMAGE_SIZES: std::ops::RangeInclusive<u32> = 256..=2048;

/// What the tools need from the server they run in. The server implements
/// it for its state.
pub trait McpHost: Send + Sync + 'static {
    /// The API router the tools send their requests through, or `None` while
    /// the server is still building it.
    fn api_router(&self) -> Option<axum::Router>;
    /// The catalogs the server serves.
    fn catalogs(&self) -> Vec<Catalog>;
    /// How a color picture is processed when the request names no setup:
    /// the default processing setup Settings saved.
    fn default_color_processing(&self) -> psf_guard_stack_preview::color::StackColorProcessing;
}

/// What a tool says when asked for secrets.
pub const NO_SECRETS: &str = "Backups made through MCP never include secrets (peer keys, \
     collaboration credentials, server tokens). A person signed in to the server, or in the \
     desktop app, makes one with secrets from Settings › Backups.";

/// Build the tower service the API router nests at `/mcp`.
pub fn service(host: Arc<dyn McpHost>) -> StreamableHttpService<PsfGuardMcp, LocalSessionManager> {
    // The API already answers any Host a proxy forwards, and a network bind
    // needs a login before this endpoint answers, so rmcp's own Host
    // allowlist (loopback names only) would only break reverse proxies.
    // Stateless: every call carries its own credentials, nothing lives
    // between calls, and a reverse proxy needs no sticky sessions. Plain
    // JSON answers suit scripts as well as MCP clients.
    let config = StreamableHttpServerConfig::default()
        .with_legacy_session_mode(false)
        .with_json_response(true)
        .disable_allowed_hosts();
    StreamableHttpService::new(
        move || Ok(PsfGuardMcp::new(Arc::clone(&host))),
        LocalSessionManager::default().into(),
        config,
    )
}

/// Which part of a picture an image tool returns, how large, and how it is
/// stretched.
struct ImageView {
    crop: Option<stacks::CropArgs>,
    max_size: Option<u32>,
    stretch: stacks::ImageStretch,
}

#[derive(Clone)]
pub struct PsfGuardMcp {
    host: Arc<dyn McpHost>,
}

type ToolResult = Result<CallToolResult, McpError>;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DatabaseArgs {
    /// Database id (slug) or name, as `list_databases` reports it.
    pub database: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ListProjectsArgs {
    /// Database id (slug) or name, as `list_databases` reports it.
    pub database: String,
    /// List only projects with captured frames. Without it, every project
    /// is listed, including active projects with no frames yet.
    #[serde(default)]
    pub with_frames: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PauseArgs {
    /// Database id (slug) or name, as `list_databases` reports it.
    pub database: String,
    /// `quality`: the database-wide quality analysis, which also scans new
    /// frames. `pregeneration`: preview pre-generation. `flats`: flat
    /// measuring. `sites`: reading the sites of calibration frames.
    pub job: psf_guard_core::job_line::catalog::PausableJob,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImageListArgs {
    /// Return only these comma-separated query fields, for example "id,hfr,quality".
    pub fields: Option<String>,
    /// Selection expression, for example "accepted and hfr < median(hfr)".
    #[serde(rename = "where")]
    pub expression: Option<String>,
    /// An expression that limits the rows used by aggregates.
    pub scope: Option<String>,
    /// Flat group key for flat_group and flat_flagged queries.
    pub group: Option<String>,
    /// Comma-separated fields. Prefix with - for descending order.
    pub sort: Option<String>,
    /// Database id (slug) or name.
    pub database: String,
    /// Restrict to one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to one target.
    pub target_id: Option<TargetId>,
    /// Grade filter: `pending`, `accepted`, or `rejected`.
    pub status: Option<String>,
    /// Only this filter's frames, such as `SII`; case does not matter.
    pub filter_name: Option<String>,
    /// Keep only these header keys in each frame's metadata, such as
    /// `["HFR", "DetectedStars", "RotatorPosition", "PierSide"]`. Omitted
    /// keeps every key.
    pub metadata_keys: Option<Vec<String>>,
    /// Page size, at most 1000 (default 100).
    pub limit: Option<i32>,
    /// Rows to skip for paging.
    pub offset: Option<i32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StackArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: ProjectId,
    /// The stack's job id from `list_stacks`.
    pub job_id: String,
    /// Which channel of that job, from `list_stacks`. Default 0.
    #[serde(default)]
    pub group_index: usize,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StackImageArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: ProjectId,
    /// The stack's job id from `list_stacks`.
    pub job_id: String,
    /// Which channel of that job, from `list_stacks`. Default 0.
    #[serde(default)]
    pub group_index: usize,
    /// `display` (default), as the app shows it, or `background`, stretched
    /// hard so gradients, vignetting, streaks and calibration patterns show.
    #[serde(default)]
    pub stretch: stacks::ImageStretch,
    /// Show only this part, as fractions of the width and height from the
    /// top left, e.g. `{"x": 0.5, "y": 0, "width": 0.5, "height": 0.5}` for
    /// the top-right quarter.
    pub crop: Option<stacks::CropArgs>,
    /// Longest side of the returned image, 256 to 2048 pixels (default 1024).
    pub max_size: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImageArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The image id from `list_images`.
    pub image_id: ImageId,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ExplainArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The image id from `list_images`.
    pub image_id: ImageId,
    /// Only these kinds: `bias`, `dark`, `dark_flat`, `flat`. Omitted keeps
    /// every kind.
    pub kinds: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ProjectArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: ProjectId,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CalibrationReportArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project id from `list_projects`.
    pub project_id: ProjectId,
    /// Count rejected lights too. They are left out by default, since no
    /// stack uses them.
    #[serde(default)]
    pub include_rejected: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SequenceArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Score one target's sequence.
    pub target_id: Option<TargetId>,
    /// Score every target in one project.
    pub project_id: Option<ProjectId>,
    /// Score every target in the database.
    #[serde(default)]
    pub all_projects: bool,
    /// Only this filter's frames.
    pub filter_name: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GradeEntry {
    pub image_id: ImageId,
    /// `accepted`, `rejected`, or `pending`.
    pub status: String,
    /// Why, for a rejection. Stored as the reject reason.
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct GradeArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The grades to set. Entries may mix statuses.
    pub updates: Vec<GradeEntry>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BackfillArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Recompute evidence that is already cached.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ImportArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// `all` (default), `lights`, or `calibration`.
    pub scope: Option<ImportScopeArg>,
    /// Plan and count without writing anything.
    #[serde(default)]
    pub dry_run: bool,
    /// Queue the quality scan for the new frames afterwards.
    pub backfill: Option<bool>,
    /// Take lights from a rig the catalog has not seen before.
    pub accept_other_rigs: Option<bool>,
    /// Folders on the server to read instead of the database's own image
    /// folders, such as a folder of new frames.
    pub image_dirs: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WbppArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Stack one project; give this or `target_id`.
    pub project_id: Option<ProjectId>,
    /// Stack one target.
    pub target_id: Option<TargetId>,
    /// Include ungraded lights. Rejects never go in.
    #[serde(default)]
    pub include_pending: bool,
    /// Only this filter's frames.
    pub filter_name: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AstroBinArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Export one project; give this or `target_id`.
    pub project_id: Option<ProjectId>,
    /// Export one target.
    pub target_id: Option<TargetId>,
    /// Count ungraded lights too. Rejects never count.
    #[serde(default)]
    pub include_pending: bool,
    /// `essentials` (default) or `full`.
    pub detail: Option<AstroBinDetailArg>,
}

/// Which frames an import touches.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportScopeArg {
    All,
    Lights,
    Calibration,
}

/// How much an AstroBin export says.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AstroBinDetailArg {
    Essentials,
    Full,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ApiGetArgs {
    /// A route below `/api` from `api_routes`, with its placeholders filled,
    /// such as `/db/c925/images/4796` or `/director/v1/plans`.
    pub path: String,
    /// Query parameters, such as `{"project_id": "1", "limit": "50"}`.
    #[serde(default)]
    pub query: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PlanArgs {
    /// The plan's id (a UUID): `project.id` of a row in `list_plans`.
    pub plan_id: String,
}

/// Which plugin a pairing belongs to.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PairingPluginArg {
    Sync,
    Director,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RemovePairingArgs {
    /// The rig's id: `rig.id` in `get_live` or `list_rigs`.
    pub rig: String,
    /// `plugin` of the rig's `duplicate_pairing` problem.
    pub plugin: PairingPluginArg,
    /// `client_id` of the pairing to remove, from that problem's `clients`.
    pub client_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RigArgs {
    /// The rig's id (a UUID): `rig.id` of a profile in `list_rigs`.
    pub rig: String,
    /// A plan id, to see the preferences as that plan's project gets them.
    pub plan_id: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TemplateArgs {
    /// A rig catalog's database id, for the templates in that rig's
    /// database. Omitted gives the shared template library.
    pub database: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SkySearchArgs {
    /// A name or catalog designation, such as `NGC 7635` or `Bubble`.
    pub query: String,
    /// Also ask the online name resolver (Sesame), through the cache.
    #[serde(default)]
    pub online: bool,
    /// At most this many matches (default 10).
    pub limit: Option<usize>,
}
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CreatePlanArgs {
    /// The new plan's name, usually the target's.
    pub name: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RenamePlanArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    pub name: String,
    /// The plan's `revision` as `list_plans` or `get_plan` showed it; a
    /// rename since then refuses.
    pub expected_revision: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SavePlanArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// The whole plan: the object `get_plan` returns under `plan`, changed
    /// where you mean to. Its `project_id` is `plan_id` and its `revision`
    /// the one you read; a save since then refuses.
    pub plan: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveFramingArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// The whole framing draft: the object `get_framing` returns under
    /// `draft`, changed. Its `project_id` is `plan_id` and its `revision`
    /// the one you read.
    pub framing: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TakeFromSchedulerArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// The rig (UUID from `list_rigs`) whose Target Scheduler database holds
    /// the values to take.
    pub rig: String,
    /// The plan's and framing's revisions as you last read them.
    pub plan_revision: u64,
    pub framing_revision: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct FeasibilityArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// How many nights ahead to look (the server's default when omitted).
    pub nights: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NightPlansArgs {
    /// Rig ids (`rig.id` from `list_rigs`) to plan; none for every rig with
    /// a site.
    #[serde(default)]
    pub rigs: Vec<String>,
    /// The first night, as the evening's date at each rig's site
    /// (`YYYY-MM-DD`); the night under way by default.
    pub first_night: Option<String>,
    /// How many nights (7 by default).
    pub nights: Option<u32>,
    /// Also schedule each night: the blocks each rig's runtime, Target
    /// Scheduler or Director, would shoot, in order. Off by default, which
    /// gives each night's hours only.
    #[serde(default)]
    pub schedule: bool,
    /// A scheduled night (`YYYY-MM-DD`) whose blocks list every candidate
    /// and its scores: why the runtime chose what it did. Needs
    /// `schedule`.
    pub explain: Option<String>,
    /// Plan as this runtime would: `auto` (the rig's own, the default),
    /// `target_scheduler` or `director`.
    pub runtime: Option<String>,
    /// `estimate` (the default) or `target_scheduler_preview`, which plans
    /// a Target Scheduler rig's nights as Target Scheduler itself would.
    pub fidelity: Option<String>,
    /// Compute the plans afresh instead of answering from the view the
    /// server keeps.
    #[serde(default)]
    pub refresh: bool,
    /// Plan one Director rig's night with an unsaved list of overrides, to
    /// see what it would shoot before `save_night_overrides`: `{"rig",
    /// "date", "entries"}`, the entries as that tool takes them. Nothing is
    /// saved.
    pub override_draft: Option<Value>,
    /// Plan a Target Scheduler rig with unsaved project and target changes,
    /// to see what it would shoot before `save_target_scheduler_changes`:
    /// `{"rig", "changes": {"projects", "targets"}}`, as that tool takes
    /// them without `was` and `was_active`. Nothing is saved.
    pub ts_draft: Option<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ActivationArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// Collaboration visits to include, as the activation preview lists
    /// them; omitted for none.
    #[serde(default)]
    pub collaboration: Vec<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ApplyActivationArgs {
    /// The plan's id from `list_plans`.
    pub plan_id: String,
    /// The `preview_digest` from `preview_activation`. If anything changed
    /// since that preview, the apply refuses; preview again.
    pub preview_digest: String,
    /// The same collaboration visits the preview had.
    #[serde(default)]
    pub collaboration: Vec<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ApplySchedulingArgs {
    /// The rig's id from `list_rigs`.
    pub rig: String,
    /// The `digest` from `get_rig_scheduling`. If the rig or its database
    /// changed since, the apply refuses; read it again.
    pub digest: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveTemplateArgs {
    /// The template's id (a UUID): one from `list_templates` to change it,
    /// or a new one to add a template.
    pub template_id: String,
    /// The whole template: `id` (the same UUID), `revision` (0 for a new
    /// one, else the one you read), `name`, `filter_name`, `gain`, `offset`,
    /// `bin`, `readout_mode`, `default_exposure_seconds`, `updated_at_ms`,
    /// and optionally `moon` and `dither_every` (exposures of the filter
    /// between dithers; 0 never dithers; absent uses the project's or the
    /// Director Session's interval).
    pub template: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TemplateIdArgs {
    /// The template's id from `list_templates`.
    pub template_id: String,
    /// The template's `revision` as you read it; a change since refuses.
    pub revision: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SavePreferencesArgs {
    /// `global`, `site` or `rig`.
    pub scope: String,
    /// The site or rig id; for `global`, the `global_id` from
    /// `api_get /director/v1/preferences`.
    pub id: String,
    /// The whole settings object as `api_get
    /// /director/v1/preferences/{scope}/{id}` returns it, changed.
    pub settings: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct StartStackArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The project to stack.
    pub project_id: ProjectId,
    /// Only this target's frames.
    pub target_id: Option<TargetId>,
    /// Only this filter's frames, such as `SII`.
    pub filter_name: Option<String>,
    /// Leave out pending frames as well as rejected ones.
    #[serde(default)]
    pub accepted_only: bool,
    /// `auto` (default), `on` (refuse to stack without masters) or `off`.
    pub calibration: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ProjectChangesArgs {
    /// Database id (slug) or name.
    pub database: String,
    pub project_id: ProjectId,
    /// Only the fields to change: `name`, `description`, `state`,
    /// `priority`, `minimum_time`, `minimum_altitude`, `maximum_altitude`,
    /// `use_custom_horizon`, `horizon_offset`, `meridian_window`,
    /// `filter_switch_frequency`, `dither_every`, `flats_handling`,
    /// `smart_exposure_order`, … as `get_project_scheduler` spells them.
    /// An unknown field is refused by name and nothing changes.
    pub changes: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TargetChangesArgs {
    /// Database id (slug) or name.
    pub database: String,
    pub target_id: TargetId,
    /// Only the fields to change: `name`, `active`, `ra_hours`,
    /// `dec_degrees`, `rotation`, `roi`, `project_id`, `epoch_code`. A new
    /// `project_id` moves the target with its frames, exposure plans and
    /// stack previews. A target with frames moves only to a project of its
    /// own profile, and the destination must not have a target of the same
    /// name.
    pub changes: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ExposurePlanChangeArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The exposure plan's id from `get_project_scheduler`.
    pub exposure_plan_id: i32,
    /// Seconds per frame.
    pub exposure: f64,
    /// Frames wanted.
    pub desired: i32,
    pub enabled: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NewExposurePlanArgs {
    /// Database id (slug) or name.
    pub database: String,
    pub target_id: TargetId,
    /// `exposure`, `desired`, `enabled`, and either `exposure_template_id`
    /// or a new template's `filter_name`, `template_name`, `gain`, `offset`,
    /// `bin`, `readout_mode`.
    pub plan: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RejectRemovalArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Only rejects rejected at least this many days ago.
    pub min_age_days: u32,
    pub project_id: Option<i64>,
    pub target_id: Option<i64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ApplyRejectRemovalArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// The same as the preview.
    pub min_age_days: u32,
    pub project_id: Option<i64>,
    pub target_id: Option<i64>,
    /// The preview's `digest`; refuses when the rejects changed since.
    pub digest: String,
    /// Days the files wait in the trash before they may be deleted
    /// (the server's default when omitted).
    pub retention_days: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RemovedBatchArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// A batch id from `api_get /db/{db}/rejects/removed`.
    pub batch_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SyncPreviewArgs {
    /// The database to change (id or name).
    pub database: String,
    /// The other database: the source for `pull`, the destination for
    /// `push_planning` and `push_grades`.
    pub peer_database: String,
    /// `pull` (frames and structure from the telescope), `push_planning`,
    /// or `push_grades`.
    pub kind: String,
    /// Limit to one project or target, by name.
    pub project: Option<String>,
    pub target: Option<String>,
    /// For `pull`, copy image files too.
    pub with_image_data: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SyncApplyArgs {
    /// The database the preview changes (id or name).
    pub database: String,
    /// The preview's id from `preview_sync`.
    pub preview_id: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ValidityArgs {
    /// Database id (slug) or name.
    pub database: String,
    /// Calibration frame UUIDs, as `api_get` reads them from
    /// `/db/{db}/calibrations/details`.
    pub frame_uuids: Vec<String>,
    /// `forward` (serve only lights after them), `backward`, or `both`
    /// (clear the mark).
    pub direction: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RejectUncalibratedArgs {
    /// Database id (slug) or name.
    pub database: String,
    pub project_id: ProjectId,
    /// The `digest` from `check_uncalibrated_lights`; refuses if the list
    /// changed since.
    pub digest: String,
}

/// A database by id or name, or the tool error that names the known ones.
macro_rules! database {
    ($self:ident, $name:expr) => {
        match $self.database($name) {
            Ok(db) => db,
            Err(error) => return Ok(error),
        }
    };
}

/// The value, or return the tool error.
macro_rules! attempt {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Ok(error),
        }
    };
}

mod backups;
mod calibration;
mod comets;
mod nights;

#[tool_router]
impl PsfGuardMcp {
    pub fn new(host: Arc<dyn McpHost>) -> Self {
        Self { host }
    }

    /// Every tool: these, the calibration tools and the backup tools.
    fn all_tools() -> rmcp::handler::server::router::tool::ToolRouter<Self> {
        Self::tool_router()
            + Self::calibration_tools()
            + Self::backup_tools()
            + Self::comet_tools()
            + Self::night_tools()
    }

    fn database(&self, name: &str) -> Result<Catalog, CallToolResult> {
        let wanted = name.trim();
        let databases = self.host.catalogs();
        databases
            .iter()
            .find(|db| db.id == wanted)
            .or_else(|| {
                databases
                    .iter()
                    .find(|db| db.name.eq_ignore_ascii_case(wanted))
            })
            .cloned()
            .ok_or_else(|| {
                let known = databases
                    .iter()
                    .map(|db| format!("{} ({})", db.id, db.name))
                    .collect::<Vec<_>>()
                    .join(", ");
                failure(&format!("No database '{wanted}'. Known: {known}"))
            })
    }

    /// Send a request through the API as the caller and keep its data.
    async fn send(
        &self,
        ctx: &RequestContext<RoleServer>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, CallToolResult> {
        let reply = api::send(&*self.host, &Caller::of(ctx), method, path, body.as_ref())
            .await
            .map_err(|error| failure(&error))?;
        api::data(reply).map_err(|error| failure(&error))
    }

    async fn get(
        &self,
        ctx: &RequestContext<RoleServer>,
        path: &str,
    ) -> Result<Value, CallToolResult> {
        self.send(ctx, Method::GET, path, None).await
    }

    /// A part of a larger answer: its data, or `{"unavailable": why}` when
    /// the caller may not read it, so the rest still answers.
    async fn optional(&self, ctx: &RequestContext<RoleServer>, path: &str) -> Value {
        match api::send(&*self.host, &Caller::of(ctx), Method::GET, path, None).await {
            Ok(reply) => api::data(reply).unwrap_or_else(|error| json!({ "unavailable": error })),
            Err(error) => json!({ "unavailable": error }),
        }
    }

    /// A request whose data is the tool's whole answer.
    async fn answer(
        &self,
        ctx: &RequestContext<RoleServer>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> ToolResult {
        Ok(match self.send(ctx, method, path, body).await {
            Ok(value) => text_result(&value),
            Err(error) => error,
        })
    }

    /// `POST /db/{db}/jobs/{job}/pause` or `/resume`, as `action` says.
    async fn pause_or_resume(
        &self,
        ctx: &RequestContext<RoleServer>,
        args: &PauseArgs,
        action: &str,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let job = serde_json::to_value(args.job).unwrap_or_default();
        let path = format!(
            "/db/{}/jobs/{}/{action}",
            api::encode(&db.id),
            job.as_str().unwrap_or_default()
        );
        self.answer(ctx, Method::POST, &path, None).await
    }

    /// A stack job of this project, with a pointer to `list_stacks` when it
    /// is not one.
    async fn stack_job(
        &self,
        ctx: &RequestContext<RoleServer>,
        db: &DatabaseId,
        project_id: ProjectId,
        job_id: &str,
    ) -> Result<StackPreviewJob, CallToolResult> {
        let path = format!(
            "/db/{}/projects/{project_id}/stack-previews/{}",
            api::encode(db),
            api::encode(job_id)
        );
        let reply = api::send(&*self.host, &Caller::of(ctx), Method::GET, &path, None)
            .await
            .map_err(|error| failure(&error))?;
        if reply.status() == axum::http::StatusCode::NOT_FOUND {
            return Err(failure(&format!(
                "No stack {job_id} in project {project_id}; list_stacks gives the current ones"
            )));
        }
        let value = api::data(reply).map_err(|error| failure(&error))?;
        serde_json::from_value(value)
            .map_err(|error| failure(&format!("Could not read the stack job: {error}")))
    }

    /// A preview image as the tool's answer: read through the API as the
    /// caller, cropped and scaled to a PNG, with a note of the part it
    /// shows. `what` is the thing previewed, such as "stack"; `missing` is
    /// the error when it has no image yet.
    async fn image_answer(
        &self,
        ctx: &RequestContext<RoleServer>,
        path: &str,
        what: &str,
        missing: &str,
        view: ImageView,
    ) -> ToolResult {
        let ImageView {
            crop,
            max_size,
            stretch,
        } = view;
        let reply = attempt!(
            api::send(&*self.host, &Caller::of(ctx), Method::GET, path, None)
                .await
                .map_err(|error| failure(&error))
        );
        let bytes = match reply {
            Reply::Bytes { status, body, .. } if status.is_success() => body,
            Reply::Bytes { status, .. } | Reply::Json(status, _)
                if status == axum::http::StatusCode::NOT_FOUND =>
            {
                return Ok(failure(missing))
            }
            other => {
                return Ok(failure(
                    &api::data(other)
                        .err()
                        .unwrap_or_else(|| format!("The {what} image is not a picture")),
                ))
            }
        };
        let max_size = max_size
            .unwrap_or(DEFAULT_STACK_IMAGE_SIZE)
            .clamp(*STACK_IMAGE_SIZES.start(), *STACK_IMAGE_SIZES.end());
        let rendered = tokio::task::spawn_blocking(move || {
            stacks::render_png(&bytes, crop, max_size, stretch)
        })
        .await;
        let (png, note) = match rendered {
            Ok(Ok(rendered)) => rendered,
            Ok(Err(error)) => return Ok(failure(&error)),
            Err(error) => {
                return Ok(failure(&format!(
                    "Rendering the {what} image failed: {error}"
                )))
            }
        };
        use base64::Engine as _;
        let encoded = base64::engine::general_purpose::STANDARD.encode(&png);
        let note = serde_json::to_string(&note).unwrap_or_default();
        Ok(CallToolResult::success(vec![
            ContentBlock::image(encoded, "image/png"),
            ContentBlock::text(format!(
                "The {what}'s preview, {note}. `crop` is [x, y, width, height] in the \
                 preview's pixels; the preview is the {what} scaled down, in the orientation \
                 the app shows."
            )),
        ]))
    }

    // ---------- The whole API, read only ----------

    #[tool(
        description = "Every route api_get can read: its path below /api, with placeholders such as {db} (a database id), {project_id}, {image_id}, {plan_id} (a planning UUID) and {rig} (a rig UUID), and what it answers. Use it to find data no other tool gives."
    )]
    async fn api_routes(&self) -> ToolResult {
        let routes: Vec<Value> = api::READABLE_ROUTES
            .iter()
            .map(|(path, answers)| json!({ "path": path, "answers": answers }))
            .collect();
        Ok(text_result(&json!({ "routes": routes })))
    }

    #[tool(
        description = "Read any route the UI reads, as you: GET below /api, such as /db/c925/flat-history or /director/v1/projects/<uuid>/mosaic. api_routes lists them. Answers JSON only; images come from get_stack_image."
    )]
    async fn api_get(
        &self,
        Parameters(args): Parameters<ApiGetArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        if let Err(error) = api::readable_path(&args.path) {
            return Ok(failure(&error));
        }
        let path = api::with_query(
            &args.path,
            args.query
                .iter()
                .map(|(key, value)| (key.as_str(), Some(value.clone()))),
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    // ---------- Catalogs ----------

    #[tool(
        description = "List the catalogs this server has open: id (slug), name, database path, and image folders. Every other tool takes one of these ids."
    )]
    async fn list_databases(&self, ctx: RequestContext<RoleServer>) -> ToolResult {
        self.answer(&ctx, Method::GET, "/databases", None).await
    }

    #[tool(
        description = "Every project in a database, including projects with no frames yet, with its targets, exposure plans, progress and recent frames. `with_frames` lists only projects with captured frames."
    )]
    async fn list_projects(
        &self,
        Parameters(args): Parameters<ListProjectsArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let filter = if args.with_frames {
            "?with_frames=true"
        } else {
            ""
        };
        let path = format!("/db/{}/projects/overview{filter}", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(description = "Targets in a database with coordinates, grade counts and last capture.")]
    async fn list_targets(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/targets/overview", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "A project's Target Scheduler settings, its targets and their exposure plans: priority, minimum altitude, moon avoidance, desired and accepted counts."
    )]
    async fn get_project_scheduler(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/scheduler",
            api::encode(&db.id),
            args.project_id
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "List the available light frame fields, aliases, units and types for list_images expressions."
    )]
    async fn query_fields(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        self.answer(
            &ctx,
            Method::GET,
            &format!("/db/{}/query/fields", api::encode(&db.id)),
            None,
        )
        .await
    }

    #[tool(
        description = "Use where with comparisons, and/or/not, in, like, between, missing(field), median and mad. Only true matches. Use query_fields for names. Images (light frames) with grade, filter, exposure and stored metrics. Filter by project, target, grade or filter name; keep only the metadata keys asked for; page with limit and offset."
    )]
    async fn list_images(
        &self,
        Parameters(args): Parameters<ImageListArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let limit = args
            .limit
            .unwrap_or(DEFAULT_IMAGE_LIMIT)
            .clamp(1, MAX_IMAGE_LIMIT);
        let path = api::with_query(
            &format!("/db/{}/images", api::encode(&db.id)),
            [
                ("project_id", args.project_id.map(|id| id.to_string())),
                ("target_id", args.target_id.map(|id| id.to_string())),
                ("fields", args.fields),
                ("where", args.expression),
                ("scope", args.scope),
                ("group", args.group),
                ("sort", args.sort),
                ("status", args.status),
                ("filter_name", args.filter_name),
                ("limit", Some(limit.to_string())),
                ("offset", args.offset.map(|offset| offset.to_string())),
            ],
        );
        let mut images = attempt!(self.get(&ctx, &path).await);
        if let Some(keys) = args.metadata_keys {
            for image in images.as_array_mut().into_iter().flatten() {
                if let Some(metadata) = image.get_mut("metadata").and_then(Value::as_object_mut) {
                    metadata.retain(|key, _| keys.iter().any(|wanted| wanted == key));
                }
            }
        }
        Ok(text_result(&images))
    }

    #[tool(description = "One image: grade, file location, header metadata and stored metrics.")]
    async fn get_image(
        &self,
        Parameters(args): Parameters<ImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/images/{}", api::encode(&db.id), args.image_id);
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Quality context for one image: its score, the issues found, and how it sits in its target and filter sequence. Uses stored evidence; it does not start a scan."
    )]
    async fn get_image_quality(
        &self,
        Parameters(args): Parameters<ImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/analysis/image/{}",
            api::encode(&db.id),
            args.image_id
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Score a sequence of frames relative to each other: per-image scores, suggested rejects and their reasons, for one target, one project, or the whole database. Suggestions are advice; grade_images applies them."
    )]
    async fn analyze_sequence(
        &self,
        Parameters(args): Parameters<SequenceArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = api::with_query(
            &format!("/db/{}/analysis/sequence", api::encode(&db.id)),
            [
                ("target_id", args.target_id.map(|id| id.to_string())),
                ("project_id", args.project_id.map(|id| id.to_string())),
                (
                    "all_projects",
                    args.all_projects.then(|| "true".to_string()),
                ),
                ("filter_name", args.filter_name),
            ],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(description = "Whole-database counts: images by grade, projects, targets, exposure.")]
    async fn get_statistics(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/stats/overall", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Sky coverage: every target's footprint and exposure by filter, for planning."
    )]
    async fn get_sky_coverage(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/sky/coverage", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "AstroBin acquisition CSV for a project or target: one row per night and filter, plus the filters that still need an AstroBin id."
    )]
    async fn astrobin_csv(
        &self,
        Parameters(args): Parameters<AstroBinArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let detail = args
            .detail
            .and_then(|detail| serde_json::to_value(detail).ok())
            .and_then(|detail| detail.as_str().map(str::to_owned));
        let path = api::with_query(
            &format!("/db/{}/astrobin-export", api::encode(&db.id)),
            [
                ("project_id", args.project_id.map(|id| id.to_string())),
                ("target_id", args.target_id.map(|id| id.to_string())),
                (
                    "include_pending",
                    args.include_pending.then(|| "true".to_string()),
                ),
                ("detail", detail),
            ],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    // ---------- Calibration ----------

    #[tool(
        description = "Which darks, flats and bias frames the calibration library can match to a project's lights, and which nights lack them. Rejected lights are left out unless include_rejected is set."
    )]
    async fn get_calibration_report(
        &self,
        Parameters(args): Parameters<CalibrationReportArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = api::with_query(
            &format!(
                "/db/{}/projects/{}/calibration-report",
                api::encode(&db.id),
                args.project_id
            ),
            [(
                "include_rejected",
                args.include_rejected.then(|| "true".to_string()),
            )],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Calibration library totals: how many frames and masters it holds, and for each rig its name, telescope and camera, how many bias, darks, dark-flats and flats, and its oldest and newest capture. Lists no single frames."
    )]
    async fn get_calibration_library(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/calibrations", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Why one light got the calibration masters it did: its header readings, then for bias, dark and flat every frame the library holds for its camera, grouped by night with each night's sensor temperatures: the frames a master would take, the ones that match but lose to another set, and the ones refused with the readings that disagree (rotation off, exposure, temperature, a validity mark, too far in time), or taken though suspect. `master` sums up what each master would be built from: frames, coldest and warmest reading, first and last night. For flats with measured grouping: the family they come from and how it was chosen (at the light's angle, an alike range, or by its pixels), how they were chosen around a measured change (`basis`: own side, another angle, corrected), nights mixed as alike, a person's side or group choices in force or orphaned, and the changes and groups a side could be chosen from (`choice_options`). Flats for other filters and frames from other cameras are only counted. `kinds` keeps only some kinds, such as [\"flat\"]."
    )]
    async fn explain_calibration(
        &self,
        Parameters(args): Parameters<ExplainArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        const KINDS: [&str; 4] = ["bias", "dark", "dark_flat", "flat"];
        if let Some(unknown) = args.kinds.iter().flatten().find(|kind| {
            !KINDS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(kind.trim()))
        }) {
            return Ok(failure(&format!(
                "No calibration kind {unknown:?}; kinds are {}",
                KINDS.join(", ")
            )));
        }
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/images/{}/calibration",
            api::encode(&db.id),
            args.image_id
        );
        let mut account = attempt!(self.get(&ctx, &path).await);
        if let Some(wanted) = args.kinds.filter(|kinds| !kinds.is_empty())
            && let Some(kinds) = account.get_mut("kinds").and_then(Value::as_array_mut)
        {
            kinds.retain(|kind| {
                kind["kind"]
                    .as_str()
                    .is_some_and(|kind| wanted.iter().any(|w| w.trim().eq_ignore_ascii_case(kind)))
            });
        }
        Ok(text_result(&account))
    }

    // ---------- Stacks ----------

    #[tool(
        description = "A project's latest stack previews, one per channel (target, filter and exposure): frames integrated and left out, total exposure, the masters each calibration session applied, how much more depth would help, and the job id and group index the other stack tools take."
    )]
    async fn list_stacks(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/stack-previews/latest",
            api::encode(&db.id),
            args.project_id
        );
        let latest: LatestStackPreviews = attempt!(serde_json::from_value(attempt!(
            self.get(&ctx, &path).await
        ))
        .map_err(|error| failure(&format!("Could not read the stacks: {error}"))));
        let stacks: Vec<_> = latest
            .groups
            .iter()
            .map(|entry| stacks::summarize(&entry.job_id, entry.created_unix_seconds, &entry.group))
            .collect();
        Ok(text_result(
            &json!({ "project_id": args.project_id, "stacks": stacks }),
        ))
    }

    #[tool(
        description = "One stack channel frame by frame, in capture order: each frame's sensor temperature, disposition and reason, where it registered (shift and rotation in reference pixels), weight, noise and normalization. Also, per night, whether the frames were dithered or walked steadily one way, which turns anything fixed to the sensor into streaks (walking noise). A stack fused from several telescopes lists each frame's telescope, and shifts are in that telescope's reference pixels."
    )]
    async fn get_stack(
        &self,
        Parameters(args): Parameters<StackArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let job = attempt!(
            self.stack_job(&ctx, &db.id, args.project_id, &args.job_id)
                .await
        );
        let Some(group) = job.groups.get(args.group_index) else {
            return Ok(failure(&format!(
                "This stack has {} channel(s); group_index {} is not one",
                job.groups.len(),
                args.group_index
            )));
        };
        let (captures, boundary) = match capture_times(&db, group).await {
            Ok(captures) => captures,
            Err(error) => return Ok(failure(&error_text(&error))),
        };
        let rows = stacks::frame_rows(group, &captures, |at| stacks::night_of(at, boundary));
        Ok(text_result(&json!({
            "stack": stacks::summarize(&job.job_id, job.created_unix_seconds, group),
            "drift_by_night": stacks::drift_by_night(&rows),
            "frames": rows,
        })))
    }

    #[tool(
        description = "Look at a stack: its preview image, as the app shows it or with the background stretched hard to show gradients, vignetting, streaks and calibration patterns. Crop to a region and choose the size. Returns a PNG image and a note of what part it shows."
    )]
    async fn get_stack_image(
        &self,
        Parameters(args): Parameters<StackImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        // The job is read first so a stack of another project is refused.
        attempt!(
            self.stack_job(&ctx, &db.id, args.project_id, &args.job_id)
                .await
        );
        let path = format!(
            "/db/{}/stack-previews/{}/{}/preview",
            api::encode(&db.id),
            api::encode(&args.job_id),
            args.group_index
        );
        self.image_answer(
            &ctx,
            &path,
            "stack",
            "This stack has no image yet: it is still building, was skipped, or failed",
            ImageView {
                crop: args.crop,
                max_size: args.max_size,
                stretch: args.stretch,
            },
        )
        .await
    }

    #[tool(
        description = "The calibration masters a stack applied, per session: each bias, dark and flat master, how many lights it calibrated, how many frames it was built from, the sensor temperatures and nights of those frames (`sources`), how outliers were rejected, and notes on sessions that had none. A master built from two frames, one shot far warmer than the lights, or a session with no flat explains many stack patterns."
    )]
    async fn get_stack_calibration(
        &self,
        Parameters(args): Parameters<StackArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let job = attempt!(
            self.stack_job(&ctx, &db.id, args.project_id, &args.job_id)
                .await
        );
        let path = api::with_query(
            &format!(
                "/db/{}/stack-previews/{}/{}/calibration-masters",
                api::encode(&db.id),
                api::encode(&job.job_id),
                args.group_index
            ),
            [("revision", Some(job.artifact_revision.clone()))],
        );
        let mut catalog = attempt!(self.get(&ctx, &path).await);
        // The links are for the app's inspector; an agent cannot follow them.
        strip_links(&mut catalog);
        Ok(text_result(&catalog))
    }

    // ---------- Jobs ----------

    #[tool(
        description = "Progress of every background job of a database: import, quality backfill, quality scan, WBPP run, calibration grading, flat measuring (rig, stage, retry), reading frame sites, the calibration duplicate check or repair (its plan counted; get_calibration_duplicates lists it), and reject removal (preview, remove, restore or empty trash; get_reject_removal has its preview and outcome). `paused` lists the jobs pause_job paused. A job's `waiting_for` names the person's work it steps aside for, as the job line shows it waiting. Poll this after starting one."
    )]
    async fn get_jobs(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let base = format!("/db/{}", api::encode(&db.id));
        let import = attempt!(self.get(&ctx, &format!("{base}/import")).await);
        let quality = attempt!(
            self.get(&ctx, &format!("{base}/analysis/quality-backfill"))
                .await
        );
        let wbpp = attempt!(self.get(&ctx, &format!("{base}/wbpp/runs/current")).await);
        // The calibration jobs are read as the job line reads them; one
        // the caller may not read says why rather than failing the rest.
        let mut duplicates = self
            .optional(&ctx, &format!("{base}/calibrations/duplicates"))
            .await;
        calibration::compact_duplicates(&mut duplicates, 0, 0);
        Ok(text_result(&json!({
            "import": import,
            "quality_backfill": quality,
            "quality_scan": self.optional(&ctx, &format!("{base}/analysis/quality-scan")).await,
            "wbpp_run": wbpp,
            "calibration_grading": self.optional(&ctx, &format!("{base}/calibrations/quality")).await,
            "flat_measure": self.optional(&ctx, &format!("{base}/calibrations/flat-measure")).await,
            "frame_sites": self.optional(&ctx, &format!("{base}/calibrations/frame-sites")).await,
            "calibration_duplicates": duplicates,
            "reject_removal": self.optional(&ctx, &format!("{base}/rejects/removal")).await,
            "paused": self.optional(&ctx, &format!("{base}/jobs/paused")).await,
        })))
    }

    #[tool(
        description = "Pause one of a database's automatic jobs: `quality` (the database-wide quality analysis, which also scans new frames), `pregeneration` (preview pre-generation), `flats` (flat measuring) or `sites` (reading frame sites). The running pass stops at its next step and keeps what it has done; new work waits. A pause lasts until resume_job or until the server restarts. A quality scan a person asks for still runs. Needs write access."
    )]
    async fn pause_job(
        &self,
        Parameters(args): Parameters<PauseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        self.pause_or_resume(&ctx, &args, "pause").await
    }

    #[tool(
        description = "Resume a job that pause_job paused; the work it held starts. Needs write access. Follow it with get_jobs."
    )]
    async fn resume_job(
        &self,
        Parameters(args): Parameters<PauseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        self.pause_or_resume(&ctx, &args, "resume").await
    }

    #[tool(
        description = "Work across every database: stack builds running and queued, scheduled stack refreshes and re-applies waiting while a person's work runs, WBPP runs, and the backup under way with how the last one went (the backup needs write access and database management; without them it says so)."
    )]
    async fn get_activity(&self, ctx: RequestContext<RoleServer>) -> ToolResult {
        let stacks = attempt!(self.get(&ctx, "/stack-activity").await);
        let wbpp = attempt!(self.get(&ctx, "/wbpp/activity").await);
        let backup = self.optional(&ctx, "/backups/status").await;
        Ok(text_result(
            &json!({ "stacks": stacks, "wbpp": wbpp, "backup": backup }),
        ))
    }

    #[tool(
        description = "Set grades on images (accepted, rejected or pending) with an optional reason. Needs write access. Returns the grades it replaced so the change can be undone."
    )]
    async fn grade_images(
        &self,
        Parameters(args): Parameters<GradeArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let updates: Vec<Value> = args
            .updates
            .into_iter()
            .map(|entry| {
                json!({ "image_id": entry.image_id, "status": entry.status, "reason": entry.reason })
            })
            .collect();
        let path = format!("/db/{}/images/grade", api::encode(&db.id));
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "updates": updates })),
        )
        .await
    }

    #[tool(
        description = "Start the background quality scan (stars, background, photometry, pointing) for a database. Needs write access. Follow it with get_jobs."
    )]
    async fn start_quality_backfill(
        &self,
        Parameters(args): Parameters<BackfillArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/analysis/quality-backfill", api::encode(&db.id));
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "force": args.force })),
        )
        .await
    }

    #[tool(
        description = "Scan the database's configured image folders and import new lights and calibration frames. Needs write access. Follow it with get_jobs."
    )]
    async fn start_import(
        &self,
        Parameters(args): Parameters<ImportArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/import", api::encode(&db.id));
        let body = json!({
            "dry_run": args.dry_run,
            "backfill": args.backfill,
            "scope": args.scope,
            "accept_other_rigs": args.accept_other_rigs,
            "image_dirs": args.image_dirs,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Run PixInsight WBPP on a project's or target's accepted lights with the server's default WBPP settings. Needs write access. Follow it with get_jobs."
    )]
    async fn start_wbpp_run(
        &self,
        Parameters(args): Parameters<WbppArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/wbpp/runs", api::encode(&db.id));
        let body = json!({
            "project_id": args.project_id,
            "target_id": args.target_id,
            "include_pending": args.include_pending,
            "filter_name": args.filter_name,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(description = "Stop the database's running WBPP run. Needs write access.")]
    async fn cancel_wbpp_run(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/wbpp/runs/current", api::encode(&db.id));
        self.answer(&ctx, Method::DELETE, &path, None).await
    }

    // ---------- Planning ----------

    #[tool(
        description = "Planning: every plan across rigs, with its target, rigs, goals and state. Each row's `project.id` is the plan_id the other planning tools take."
    )]
    async fn list_plans(&self, ctx: RequestContext<RoleServer>) -> ToolResult {
        self.answer(&ctx, Method::GET, "/director/v1/plans", None)
            .await
    }

    #[tool(
        description = "One plan: its target and framing, the rigs it uses, each rig's exposures per band (template, exposure, goal) and its settings."
    )]
    async fn get_plan(
        &self,
        Parameters(args): Parameters<PlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/projects/{}/plan", api::encode(&args.plan_id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "A plan's progress: per rig and objective, the frames accepted against the goal, taken, rejected, and whether each part is done, active, off or not yet activated."
    )]
    async fn get_plan_progress(
        &self,
        Parameters(args): Parameters<PlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/plan/progress",
            api::encode(&args.plan_id)
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "A plan's framing draft: centre, rotation, the mosaic's panels (each with its id, place and lock), and the rig whose field sizes them."
    )]
    async fn get_framing(
        &self,
        Parameters(args): Parameters<PlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/framing",
            api::encode(&args.plan_id)
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "A plan's activation: what was last written to the rigs' Target Scheduler databases, and whether the plan has changed since."
    )]
    async fn get_activation(
        &self,
        Parameters(args): Parameters<PlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let base = format!(
            "/director/v1/projects/{}/activation",
            api::encode(&args.plan_id)
        );
        let last = attempt!(self.get(&ctx, &base).await);
        let check = attempt!(self.get(&ctx, &format!("{base}/check")).await);
        Ok(text_result(&json!({ "last": last, "check": check })))
    }

    #[tool(
        description = "Rigs: each rig's profile (camera, scope, site, catalog) and its live status as last reported (phase, target, time), with the Sync plugin's latest action and what N.I.N.A.'s sequence is doing under `sync`. Each profile's `rig.id` is the rig id the other tools take."
    )]
    async fn list_rigs(&self, ctx: RequestContext<RoleServer>) -> ToolResult {
        let profiles = attempt!(self.get(&ctx, "/director/v1/rigs/profiles").await);
        let status = attempt!(self.get(&ctx, "/director/v1/rigs/status").await);
        Ok(text_result(
            &json!({ "profiles": profiles, "status": status }),
        ))
    }

    #[tool(
        description = "Remove one pairing of a rig's Sync or Director plugin, such as one left from pairing again that a `duplicate_pairing` problem in `get_live` lists. The plugin that used it can no longer call; pair it again to undo. Needs write access, and for a Sync pairing database management too."
    )]
    async fn remove_pairing(
        &self,
        Parameters(args): Parameters<RemovePairingArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let rig = api::encode(&args.rig);
        let client = api::encode(&args.client_id);
        let path = match args.plugin {
            PairingPluginArg::Director => format!("/director/v1/rigs/{rig}/clients/{client}"),
            PairingPluginArg::Sync => {
                let rigs = attempt!(self.get(&ctx, "/director/v1/rigs/status").await);
                let slug = rigs
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|row| row["rig"]["id"].as_str() == Some(args.rig.as_str()))
                    .and_then(|row| row["catalog_slug"].as_str().map(str::to_owned));
                let Some(slug) = slug else {
                    return Ok(failure(
                        "No database is bound to that rig, so it has no Sync pairing. Check `rig.id` in get_live.",
                    ));
                };
                format!("/databases/{}/clients/{client}", api::encode(&slug))
            }
        };
        self.answer(&ctx, Method::DELETE, &path, None).await
    }

    #[tool(
        description = "A rig's effective observing preferences, after global, site, rig and (with plan_id) project settings: altitude, Moon, twilight and the like, with where each value comes from."
    )]
    async fn get_rig_preferences(
        &self,
        Parameters(args): Parameters<RigArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = api::with_query(
            &format!("/director/v1/rigs/{}/preferences", api::encode(&args.rig)),
            [("project_id", args.plan_id)],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "The Target Scheduler limits a rig's settings would write to each project in its database, and which differ from what the database holds now. Reading it changes nothing."
    )]
    async fn get_rig_scheduling(
        &self,
        Parameters(args): Parameters<RigArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/rigs/{}/scheduling", api::encode(&args.rig));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Exposure templates: the shared library, or with database a rig catalog's own templates (filter, gain, offset, binning, default exposure, Moon settings)."
    )]
    async fn list_templates(
        &self,
        Parameters(args): Parameters<TemplateArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = match args.database {
            Some(name) => {
                let db = database!(self, &name);
                format!("/director/v1/catalogs/{}/templates", api::encode(&db.id))
            }
            None => "/director/v1/templates".to_string(),
        };
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Find a target by name or designation in the local catalogs (and with online, the Sesame resolver through its cache): names, coordinates, size and type. A comet's entry adds `tail_pa_degrees`, its estimated tail direction east of north, away from the Sun now."
    )]
    async fn search_sky(
        &self,
        Parameters(args): Parameters<SkySearchArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = api::with_query(
            "/director/v1/sky/search",
            [
                ("q", Some(args.query)),
                ("limit", args.limit.map(|limit| limit.to_string())),
                ("online", args.online.then(|| "true".to_string())),
            ],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    // ---------- Planning: changes ----------

    #[tool(
        description = "Create a plan (a planning project) with a name. Needs write access. Returns its id and revision; save_framing and save_plan fill it in."
    )]
    async fn create_plan(
        &self,
        Parameters(args): Parameters<CreatePlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({ "id": uuid::Uuid::new_v4(), "name": args.name });
        self.answer(&ctx, Method::POST, "/director/v1/projects", Some(body))
            .await
    }

    #[tool(description = "Rename a plan. Refuses if it was renamed since you read its revision.")]
    async fn rename_plan(
        &self,
        Parameters(args): Parameters<RenamePlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/projects/{}", api::encode(&args.plan_id));
        let body = json!({ "name": args.name, "expected_revision": args.expected_revision });
        self.answer(&ctx, Method::PATCH, &path, Some(body)).await
    }

    #[tool(
        description = "Save a plan: send the whole object get_plan returned under `plan`, changed (goals, rigs, exposures per band). Refuses a stale revision; read it again and redo the change. Saving changes nothing on the rigs until the plan is activated."
    )]
    async fn save_plan(
        &self,
        Parameters(args): Parameters<SavePlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/projects/{}/plan", api::encode(&args.plan_id));
        self.answer(&ctx, Method::PUT, &path, Some(args.plan)).await
    }

    #[tool(
        description = "Save a plan's framing: send the whole object get_framing returned under `draft`, changed (centre, rotation, `layout` panels with their places, turns (`angle_offset_degrees`) and locks, panel rigs). The server writes each locked panel's `measured` geometry from its frames on every save, whatever is sent. Refuses a stale revision, and a change that would move or turn a locked panel or move the centre, angle or panel size under one."
    )]
    async fn save_framing(
        &self,
        Parameters(args): Parameters<SaveFramingArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/framing",
            api::encode(&args.plan_id)
        );
        self.answer(&ctx, Method::PUT, &path, Some(args.framing))
            .await
    }

    #[tool(
        description = "Take a plan's values from what a rig's Target Scheduler database already holds for it (exposures, templates, goals). Refuses if the plan or framing changed since the revisions you give."
    )]
    async fn take_plan_from_target_scheduler(
        &self,
        Parameters(args): Parameters<TakeFromSchedulerArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/plan/take-target-scheduler",
            api::encode(&args.plan_id)
        );
        let body = json!({
            "rig_id": args.rig,
            "plan_revision": args.plan_revision,
            "framing_revision": args.framing_revision,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "When a plan's target is observable from each rig's site over the coming nights: hours above the altitude limit, Moon, twilight. A calculation; it changes nothing, but needs write access as in the app."
    )]
    async fn check_feasibility(
        &self,
        Parameters(args): Parameters<FeasibilityArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/feasibility",
            api::encode(&args.plan_id)
        );
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "nights": args.nights })),
        )
        .await
    }

    #[tool(
        description = "Night plans for each rig and night: dusk, dawn and dark hours, the dark hours clear by the site's and rig's marks and cloud and dew forecast (`available_dark_hours`; `availability` lists the marks), the Moon, how much of the work left fits, and with schedule set, what each rig's runtime (Target Scheduler or Director) would shoot when. A Director rig's nights list their overrides. `override_draft` and `ts_draft` plan with unsaved changes, and `explain` lists a night's candidates and scores. The server keeps these views current: `computed_at_ms` says when this one was computed, and `refreshing` that a newer one is being computed. Changes nothing."
    )]
    async fn get_night_plans(
        &self,
        Parameters(args): Parameters<NightPlansArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let nights = args.nights.unwrap_or(7);
        // The Moon's altitude curves are for drawing; agents get the rest.
        let mut body = json!({
            "nights": nights,
            "schedule_nights": if args.schedule { nights } else { 0 },
            "moon_altitudes": false,
        });
        if !args.rigs.is_empty() {
            body["rigs"] = json!(args.rigs);
        }
        if let Some(first_night) = args.first_night {
            body["first_night"] = json!(first_night);
        }
        for (key, value) in [
            ("explain", args.explain.map(Value::String)),
            ("runtime", args.runtime.map(Value::String)),
            ("fidelity", args.fidelity.map(Value::String)),
            ("refresh", args.refresh.then_some(Value::Bool(true))),
            ("override_draft", args.override_draft),
            ("ts_draft", args.ts_draft),
        ] {
            if let Some(value) = value {
                body[key] = value;
            }
        }
        self.answer(&ctx, Method::POST, "/director/v1/night-plans", Some(body))
            .await
    }

    #[tool(
        description = "Preview activating a plan: exactly what would be written to each rig's Target Scheduler database (projects, targets, exposure plans, templates, limits) and a `preview_digest`. Every target gets its panel's own rotation (the framing's angle, plus the panel's turn, plus north's lean at its center) whatever turns the rig's camera; reaching it is the rig's business. Writes nothing. apply_activation takes the digest."
    )]
    async fn preview_activation(
        &self,
        Parameters(args): Parameters<ActivationArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/activation/preview",
            api::encode(&args.plan_id)
        );
        let body = json!({ "collaboration": args.collaboration });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Activate a plan: write what preview_activation showed into the rigs' Target Scheduler databases. Needs the preview's `preview_digest`; if anything changed since, it refuses and you preview again. Needs write access and database management, as in the app."
    )]
    async fn apply_activation(
        &self,
        Parameters(args): Parameters<ApplyActivationArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/activation/apply",
            api::encode(&args.plan_id)
        );
        let body = json!({
            "preview_digest": args.preview_digest,
            "collaboration": args.collaboration,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Send an activated plan to rigs on other machines (remote rigs paired for sync). Reports each rig's outcome. Needs write access and database management."
    )]
    async fn push_activation(
        &self,
        Parameters(args): Parameters<PlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/projects/{}/activation/push",
            api::encode(&args.plan_id)
        );
        self.answer(&ctx, Method::POST, &path, Some(json!({})))
            .await
    }

    #[tool(
        description = "Write a rig's scheduling limits into every project of its Target Scheduler database, as get_rig_scheduling showed them. Needs that answer's `digest`; refuses if anything changed since. Needs write access and database management."
    )]
    async fn apply_rig_scheduling(
        &self,
        Parameters(args): Parameters<ApplySchedulingArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/rigs/{}/scheduling/apply",
            api::encode(&args.rig)
        );
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "digest": args.digest })),
        )
        .await
    }

    #[tool(
        description = "Add or change a template in the shared exposure template library. Refuses a stale revision."
    )]
    async fn save_template(
        &self,
        Parameters(args): Parameters<SaveTemplateArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/templates/{}", api::encode(&args.template_id));
        self.answer(&ctx, Method::PUT, &path, Some(args.template))
            .await
    }

    #[tool(description = "Remove a template from the shared exposure template library.")]
    async fn delete_template(
        &self,
        Parameters(args): Parameters<TemplateIdArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = api::with_query(
            &format!("/director/v1/templates/{}", api::encode(&args.template_id)),
            [("revision", Some(args.revision.to_string()))],
        );
        self.answer(&ctx, Method::DELETE, &path, None).await
    }

    #[tool(
        description = "Save observing preferences for a scope (global, a site, or a rig): altitude, Moon, twilight and the like, and in `scheduling` the Target Scheduler defaults (minimum altitude, dither interval, smart exposure order, flats handling and the rest). flats_handling is 0 for off; 1, 2, 3, 5, 7, 10 or 14 to take flats within that many days of a night's lights; 100 at target completion; 200 for immediate flats only. Send the whole settings object, changed. A rig's defaults reach its Target Scheduler projects through get_rig_scheduling and apply_rig_scheduling. In `timing` (global, site or rig, not a project), set how long the rig's steps take in night forecasts: download_seconds after each exposure, dither_seconds, target_change_seconds, filter_change_seconds, autofocus_seconds, and autofocus_every_minutes (0 leaves autofocus out). Needs write access."
    )]
    async fn save_preferences(
        &self,
        Parameters(args): Parameters<SavePreferencesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/preferences/{}/{}",
            api::encode(&args.scope),
            api::encode(&args.id)
        );
        self.answer(&ctx, Method::PUT, &path, Some(args.settings))
            .await
    }

    // ---------- Catalog: changes ----------

    #[tool(
        description = "Build stack previews for a project, or one target or filter of it: the server groups the frames by target, filter and exposure and stacks each channel. For a comet target (get_target_comet) each channel is stacked twice: on the stars, and on the comet, following its track from the minor-body catalog. Returns at once with the job in state preparing; get_stack follows it, and once prepared it is replaced, with replaced_by naming the build to follow (already queued, running or finished). Needs write access."
    )]
    async fn start_stack(
        &self,
        Parameters(args): Parameters<StartStackArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let base = format!("/db/{}", api::encode(&db.id));
        // The build takes the frames by id; page through the project's.
        let mut image_ids = Vec::new();
        for page in 0.. {
            let path = api::with_query(
                &format!("{base}/images"),
                [
                    ("project_id", Some(args.project_id.to_string())),
                    ("target_id", args.target_id.map(|id| id.to_string())),
                    ("filter_name", args.filter_name.clone()),
                    ("limit", Some(MAX_IMAGE_LIMIT.to_string())),
                    ("offset", Some((page * MAX_IMAGE_LIMIT).to_string())),
                ],
            );
            let images = attempt!(self.get(&ctx, &path).await);
            let rows = images.as_array().cloned().unwrap_or_default();
            image_ids.extend(rows.iter().filter_map(|image| image["id"].as_i64()));
            if rows.len() < MAX_IMAGE_LIMIT as usize {
                break;
            }
        }
        if image_ids.is_empty() {
            return Ok(failure("No frames match that project, target and filter"));
        }
        let body = json!({
            "image_ids": image_ids,
            "accepted_only": args.accepted_only,
            "calibration": args.calibration.unwrap_or_else(|| "auto".into()),
        });
        let path = format!("{base}/projects/{}/stack-previews", args.project_id);
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(description = "Stop a stack build that is queued or running.")]
    async fn cancel_stack(
        &self,
        Parameters(args): Parameters<StackArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/stack-previews/{}/cancel",
            api::encode(&db.id),
            args.project_id,
            api::encode(&args.job_id)
        );
        self.answer(&ctx, Method::POST, &path, Some(json!({})))
            .await
    }

    #[tool(
        description = "Change a project's Target Scheduler settings: send only the fields to change (priority, state, altitude limits, meridian window, flats handling, smart exposure order, …). An unknown field is refused by name and nothing changes. Needs write access."
    )]
    async fn update_project(
        &self,
        Parameters(args): Parameters<ProjectChangesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/projects/{}", api::encode(&db.id), args.project_id);
        self.answer(&ctx, Method::PUT, &path, Some(args.changes))
            .await
    }

    #[tool(
        description = "Change a target: send only the fields to change (active, coordinates in RA hours and Dec degrees, rotation, name, project). A new project moves the target with its frames, exposure plans and stack previews; a target with frames stays within its Target Scheduler profile. Needs write access."
    )]
    async fn update_target(
        &self,
        Parameters(args): Parameters<TargetChangesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/targets/{}", api::encode(&db.id), args.target_id);
        self.answer(&ctx, Method::PUT, &path, Some(args.changes))
            .await
    }

    #[tool(description = "Change an exposure plan's exposure, frames wanted and whether it is on.")]
    async fn update_exposure_plan(
        &self,
        Parameters(args): Parameters<ExposurePlanChangeArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/exposure-plans/{}",
            api::encode(&db.id),
            args.exposure_plan_id
        );
        let body =
            json!({ "exposure": args.exposure, "desired": args.desired, "enabled": args.enabled });
        self.answer(&ctx, Method::PUT, &path, Some(body)).await
    }

    #[tool(
        description = "Add an exposure plan to a target, with an existing exposure template or a new one."
    )]
    async fn create_exposure_plan(
        &self,
        Parameters(args): Parameters<NewExposurePlanArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/targets/{}/exposure-plans",
            api::encode(&db.id),
            args.target_id
        );
        self.answer(&ctx, Method::POST, &path, Some(args.plan))
            .await
    }

    #[tool(
        description = "Start a preview of removing rejects: the frames rejected at least min_age_days ago that would leave the catalog (their files to a trash folder, restorable), the ones that stay and why, and a `digest`. It is a job, since it reads every image folder: this returns its status, and get_reject_removal has the preview once `state` is `done`. Writes nothing. Needs write access, as in the app."
    )]
    async fn preview_reject_removal(
        &self,
        Parameters(args): Parameters<RejectRemovalArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/rejects/removal/preview", api::encode(&db.id));
        let body = json!({
            "min_age_days": args.min_age_days,
            "project_id": args.project_id,
            "target_id": args.target_id,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Start removing the rejects preview_reject_removal listed: out of the catalog, files into the trash folder, restorable until the trash is emptied. Needs the preview's `digest`. It is a job: this returns its status, and get_reject_removal has the outcome once `state` is `done`. When the rejects changed since the preview it removes nothing, sets `changed`, and leaves the new preview. Needs write access."
    )]
    async fn apply_reject_removal(
        &self,
        Parameters(args): Parameters<ApplyRejectRemovalArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/rejects/removal/apply", api::encode(&db.id));
        let mut body = json!({
            "min_age_days": args.min_age_days,
            "project_id": args.project_id,
            "target_id": args.target_id,
            "digest": args.digest,
        });
        if let Some(days) = args.retention_days {
            body["retention_days"] = json!(days);
        }
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Start bringing a batch of removed rejects back into the catalog, with their files, while the trash still holds them. It is a job: this returns its status, and get_reject_removal has the outcome once `state` is `done`."
    )]
    async fn restore_removed_rejects(
        &self,
        Parameters(args): Parameters<RemovedBatchArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/rejects/removed/restore", api::encode(&db.id));
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "batch_id": args.batch_id })),
        )
        .await
    }

    #[tool(
        description = "Where a database's reject removal job stands: `state` (idle, running, done, stopped, failed), what it does (`action`: preview, remove, restore, empty_trash) and how far (`stage`, `done` of `total`), the latest preview (`plan`, with its `digest`), whether a removal found the rejects changed (`changed`), and what the last remove, restore or empty trash did (`outcome`)."
    )]
    async fn get_reject_removal(
        &self,
        Parameters(args): Parameters<DatabaseArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/rejects/removal", api::encode(&db.id));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Preview a sync between two open databases: `pull` frames and structure from a telescope database, or push planning or grades to it. Shows every change and returns a preview id; writes nothing."
    )]
    async fn preview_sync(
        &self,
        Parameters(args): Parameters<SyncPreviewArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let peer = database!(self, &args.peer_database);
        let path = format!("/databases/{}/sync/preview", api::encode(&db.id));
        let body = json!({
            "peer_db_id": peer.id,
            "kind": args.kind,
            "project": args.project,
            "target": args.target,
            "with_image_data": args.with_image_data,
        });
        self.answer(&ctx, Method::POST, &path, Some(body)).await
    }

    #[tool(
        description = "Apply a sync preview, as the app's Apply does. Refuses if either database changed since the preview; refresh or preview again. Needs write access."
    )]
    async fn apply_sync(
        &self,
        Parameters(args): Parameters<SyncApplyArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/databases/{}/sync/previews/{}/apply",
            api::encode(&db.id),
            api::encode(&args.preview_id)
        );
        self.answer(&ctx, Method::POST, &path, Some(json!({})))
            .await
    }

    #[tool(
        description = "Mark calibration frames as serving only lights after them (`forward`, as after a cleaning), only before them (`backward`), or clear the mark (`both`). Changes which masters later stacks take."
    )]
    async fn set_calibration_validity(
        &self,
        Parameters(args): Parameters<ValidityArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!("/db/{}/calibrations/frames/validity", api::encode(&db.id));
        let body = json!({ "frame_uuids": args.frame_uuids, "direction": args.direction });
        self.answer(&ctx, Method::PUT, &path, Some(body)).await
    }

    #[tool(
        description = "Plate-solve one light from its pixels and keep the solution for overlays and astrometry grading. Takes seconds to a minute."
    )]
    async fn solve_astrometry(
        &self,
        Parameters(args): Parameters<ImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/images/{}/astrometry",
            api::encode(&db.id),
            args.image_id
        );
        self.answer(&ctx, Method::POST, &path, Some(json!({})))
            .await
    }

    #[tool(
        description = "Predict which satellites crossed one light during its exposure, and check each predicted track against the pixels. Fetches fresh orbital elements, as the app's button does; the predictions are predictions, the pixel check is evidence."
    )]
    async fn predict_satellites(
        &self,
        Parameters(args): Parameters<ImageArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/images/{}/satellites",
            api::encode(&db.id),
            args.image_id
        );
        self.answer(&ctx, Method::POST, &path, Some(json!({})))
            .await
    }

    #[tool(
        description = "Every light of a project, rejected ones aside, that the calibration library cannot calibrate properly: no matching flat, no bias or dark, or flats past the age limit, each where the library holds that kind for the camera. With each light's night, filter and reason, and a `digest`. Reads every light's header; writes nothing."
    )]
    async fn check_uncalibrated_lights(
        &self,
        Parameters(args): Parameters<ProjectArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/calibration-report/rejects",
            api::encode(&db.id),
            args.project_id
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Reject the lights check_uncalibrated_lights listed, with the reason, so Target Scheduler shoots them again. Needs its `digest`; refuses if the list changed since. Returns the grades it replaced. Needs write access."
    )]
    async fn reject_uncalibrated_lights(
        &self,
        Parameters(args): Parameters<RejectUncalibratedArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = database!(self, &args.database);
        let path = format!(
            "/db/{}/projects/{}/calibration-report/rejects",
            api::encode(&db.id),
            args.project_id
        );
        self.answer(
            &ctx,
            Method::POST,
            &path,
            Some(json!({ "digest": args.digest })),
        )
        .await
    }
}

#[tool_handler(router = Self::all_tools())]
impl ServerHandler for PsfGuardMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("psf-guard", psf_guard_core::VERSION))
            .with_instructions(
                "PSF Guard catalogs, grades and stacks astrophotography frames, and plans what \
                 rigs shoot next. Start with list_databases; catalog tools take a database id \
                 from it. Grades are accepted, rejected or pending. analyze_sequence and \
                 get_image_quality report evidence and suggestions; nothing changes until \
                 grade_images runs. Jobs (import, quality scan, WBPP, flat measuring, duplicate \
                 check, backup) return at once; poll get_jobs (one database) or get_activity \
                 (stacks, WBPP and backups across databases). For a stack, list_stacks gives each channel's job; \
                 get_stack gives its frames and per-night drift, get_stack_calibration the \
                 masters it applied, and get_stack_image the picture (stretch `background` shows \
                 patterns). explain_calibration says why one light got, or missed, each master. \
                 Flats: get_flat_groups shows each rig's flat families, groups, the changes \
                 between them and the dust they show; get_flat_group_use what each group \
                 feeds; get_calibration_frame one frame's dust. A person's choices \
                 (set_calibration_frame_choice, set_flat_group_override, set_light_flat_choice) \
                 change which flats lights take; read before you change. A duplicate repair \
                 takes the token of a check: check_calibration_duplicates, then \
                 get_calibration_duplicates, then repair_calibration_duplicates. Backups never \
                 include secrets through MCP. \
                 Nights: get_night_plans gives each rig's nights and, with schedule, what it \
                 would shoot; get_live what each rig reports now. Change a night with \
                 save_night_marks, save_night_overrides (a rig Director runs) or \
                 save_target_scheduler_changes (a rig Target Scheduler runs), each at the \
                 revision or values you read. \
                 A comet from its frames: create_database on the folder (or start_import with \
                 image_dirs into an open catalog), wait on get_jobs, then get_target_comet; \
                 set_target_comet when the target's name is not the comet's. start_stack builds \
                 each channel on the stars and on the comet (list_stacks marks `on_the_comet`), \
                 and start_color_picture joins them; get_color_picture_image shows it. To plan \
                 more nights, search_sky finds the comet and a plan named for it follows it. \
                 Planning: list_plans and list_rigs give the ids get_plan, get_plan_progress, \
                 get_framing, get_activation and the rig tools take. To change a plan, read it, \
                 change the object and save it whole (save_plan, save_framing); activation is \
                 preview_activation, then apply_activation with its digest, then \
                 push_activation for remote rigs. api_routes lists every \
                 route api_get can read when no tool fits. Every call runs as you: your role \
                 and the server's database-management setting decide what it may change. \
                 Catalog predictions and header values are not pixel evidence; say which one \
                 a conclusion rests on."
                    .to_string(),
            )
    }
}

fn failure(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.to_string())])
}

fn text_result(value: &Value) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(api::text(value))])
}

/// When each of a stack's frames was taken, and where the catalog's nights
/// split. Read after the job itself was read as the caller.
async fn capture_times(
    ctx: &Catalog,
    group: &StackGroupStatus,
) -> Result<(std::collections::HashMap<ImageId, stacks::Capture>, i64), AppError> {
    let ids: Vec<ImageId> = group
        .frames
        .iter()
        .map(|frame| ImageId::from(frame.image_id))
        .collect();
    ctx.read(move |conn| {
        let db = psf_stacking::db::Database::new(conn);
        let mut captures = std::collections::HashMap::new();
        for chunk in ids.chunks(500) {
            for image in psf_stacking::db::images::by_ids(&db, chunk).map_err(AppError::db)? {
                captures.insert(
                    image.id,
                    stacks::Capture {
                        at: image.acquired_date,
                        camera_temp_c: stacks::camera_temp(&image.metadata),
                    },
                );
            }
        }
        let boundary =
            psf_guard_catalog::sky_coverage::catalog_night_boundary(conn).unwrap_or(12 * 3600);
        Ok((captures, boundary))
    })
    .await
}

/// Drop the `*_url` fields, which only the app's own pages can follow.
fn strip_links(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.ends_with("_url"));
            map.values_mut().for_each(strip_links);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_links),
        _ => {}
    }
}

fn error_text(error: &AppError) -> String {
    match error {
        AppError::NotFound => "Resource not found".to_string(),
        AppError::NotFoundMessage(message)
        | AppError::BadRequest(message)
        | AppError::Conflict(message)
        | AppError::Forbidden(message)
        | AppError::Gone(message)
        | AppError::Busy(message)
        | AppError::InternalError(message) => message.clone(),
        AppError::DatabaseError(message) => format!("Database error: {message}"),
        AppError::NotImplemented => "Not implemented".to_string(),
    }
}
