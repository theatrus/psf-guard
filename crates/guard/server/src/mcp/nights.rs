//! Tools for what a person does on Planning › Nights and Rigs › Live: mark
//! nights available or not, override what a Director rig shoots on one
//! night, change Target Scheduler's projects and targets, read and refresh
//! a site's forecast, and read each rig's live status.
//!
//! Each tool sends its request through the API as the caller, so the
//! read-only role and each route's checks apply as they do in the app.

use axum::http::Method;
use rmcp::{
    handler::server::wrapper::Parameters, service::RequestContext, tool, tool_router, RoleServer,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{api, failure, text_result, Caller, PsfGuardMcp, ToolResult};

/// What a night mark applies to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkScopeArg {
    /// Every rig at the site.
    Site,
    /// One rig.
    Rig,
}

impl MarkScopeArg {
    fn name(self) -> &'static str {
        match self {
            Self::Site => "site",
            Self::Rig => "rig",
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NightMarksArgs {
    /// `site` or `rig`.
    pub scope: MarkScopeArg,
    /// The site's id (a rig profile's `site.id` in `list_rigs`) or the
    /// rig's id.
    pub id: String,
    /// The first night, as the evening's date (`YYYY-MM-DD`).
    pub from: String,
    /// The last night (`YYYY-MM-DD`).
    pub to: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveNightMarksArgs {
    /// `site` or `rig`.
    pub scope: MarkScopeArg,
    /// The site's or the rig's id.
    pub id: String,
    /// The `revision` `get_night_marks` returned; a change since then
    /// refuses.
    pub expected_revision: u64,
    /// Up to 62 nights. Each is `{"date": "YYYY-MM-DD", "state":
    /// "available" | "unavailable" | "limited", "windows": [...], "note":
    /// "..."}`. `windows` is for `limited`: `{"start_ms", "end_ms"}` UTC
    /// instants inside that night's noon-to-noon span. `note` is optional.
    pub marks: Vec<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClearNightMarksArgs {
    /// `site` or `rig`.
    pub scope: MarkScopeArg,
    /// The site's or the rig's id.
    pub id: String,
    /// The `revision` `get_night_marks` returned.
    pub expected_revision: u64,
    /// The nights to return to the default (`YYYY-MM-DD`).
    pub dates: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NightOverridesArgs {
    /// The rig's id (`rig.id` from `list_rigs`).
    pub rig: String,
    /// One night (`YYYY-MM-DD`): its entries and the `revision` a save
    /// needs. Without it, give `from` and `to`.
    pub date: Option<String>,
    /// The first night of a range (`YYYY-MM-DD`).
    pub from: Option<String>,
    /// The last night of a range (`YYYY-MM-DD`).
    pub to: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveNightOverridesArgs {
    /// The rig's id (`rig.id` from `list_rigs`).
    pub rig: String,
    /// The night (`YYYY-MM-DD`).
    pub date: String,
    /// The night's `revision` from `get_night_overrides` (0 while it has
    /// no overrides).
    pub expected_revision: u64,
    /// The night's whole list, up to 32 entries: `{"kind": "pin",
    /// "subject": ..., "window": {"start_ms", "end_ms"}}`, `{"kind":
    /// "exclude", "subject": ..., "window": ...}` (no `window` for the
    /// whole night), `{"kind": "hold", "from_ms": ...}` (no `from_ms` for
    /// the whole night) and `{"kind": "order", "plans": [...]}`. A
    /// `subject` is `{"kind": "plan", "plan_id"}`, `{"kind": "target",
    /// "target_guid"}` or `{"kind": "exposure_plan",
    /// "exposureplan_guid"}`; `get_night_plans` with `schedule` lists the
    /// GUIDs under `goals`.
    pub entries: Vec<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClearNightOverridesArgs {
    /// The rig's id (`rig.id` from `list_rigs`).
    pub rig: String,
    /// The night (`YYYY-MM-DD`).
    pub date: String,
    /// The night's `revision` from `get_night_overrides`.
    pub expected_revision: u64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TargetSchedulerChangesArgs {
    /// The rig's id (`rig.id` from `list_rigs`).
    pub rig: String,
    /// Projects to change, from the rig's `ts_projects` in
    /// `get_night_plans`: each `{"project_id", "priority": "low" | "normal"
    /// | "high", "state": "draft" | "active" | "inactive" | "closed",
    /// "was": {"priority", "state"}}`. `priority` and `state` are optional;
    /// `was` holds both as you read them.
    #[serde(default)]
    pub projects: Vec<Value>,
    /// Targets to change: each `{"target_id", "active", "was_active"}`.
    #[serde(default)]
    pub targets: Vec<Value>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SiteArgs {
    /// The site's id: a rig profile's `site.id` in `list_rigs`.
    pub site: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LiveArgs {
    /// Also plan tonight for each rig: its clear dark hours and what its
    /// runtime would shoot. On by default.
    pub tonight: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PluginHistoryArgs {
    /// Database id (slug) or name: a rig's `catalog_slug` in `get_live`.
    pub database: String,
    /// Actions to list, newest first (default 30, at most 200).
    pub limit: Option<u32>,
}

/// The path of one scope's night marks.
fn marks_path(scope: MarkScopeArg, id: &str) -> String {
    format!(
        "/director/v1/night-availability/{}/{}",
        scope.name(),
        api::encode(id)
    )
}

/// The path of one rig's overrides for one night.
fn overrides_path(rig: &str, date: &str) -> String {
    format!(
        "/director/v1/rigs/{}/night-overrides/{}",
        api::encode(rig),
        api::encode(date)
    )
}

#[tool_router(router = night_tools, vis = "pub(super)")]
impl PsfGuardMcp {
    #[tool(
        description = "Night marks for a site or a rig over a range of nights: which nights a person marked available, unavailable or limited to some hours, with notes, and the `revision` a change needs. Marks a forecast makes are in get_night_plans, under each night's `availability`. Changes nothing."
    )]
    async fn get_night_marks(
        &self,
        Parameters(args): Parameters<NightMarksArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = api::with_query(
            "/director/v1/night-availability",
            [
                ("scope", Some(args.scope.name().to_string())),
                ("id", Some(args.id)),
                ("from", Some(args.from)),
                ("to", Some(args.to)),
            ],
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Mark nights for a site or a rig: `available`, `unavailable`, or `limited` to the hours in `windows`. Replaces the marks of the nights given, up to 62, in one change; other nights keep theirs. Night plans count a rig's clear hours by these marks. Refuses a stale `expected_revision`: read the marks again. Needs write access."
    )]
    async fn save_night_marks(
        &self,
        Parameters(args): Parameters<SaveNightMarksArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({ "expected_revision": args.expected_revision, "marks": args.marks });
        self.answer(
            &ctx,
            Method::PUT,
            &marks_path(args.scope, &args.id),
            Some(body),
        )
        .await
    }

    #[tool(
        description = "Remove a site's or a rig's marks from the nights given, which returns them to the default. Refuses a stale `expected_revision`. Needs write access."
    )]
    async fn clear_night_marks(
        &self,
        Parameters(args): Parameters<ClearNightMarksArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({ "expected_revision": args.expected_revision, "dates": args.dates });
        self.answer(
            &ctx,
            Method::DELETE,
            &marks_path(args.scope, &args.id),
            Some(body),
        )
        .await
    }

    #[tool(
        description = "A rig's night overrides: with `date`, that night's entries (pins, exclusions, a hold, an order) and the `revision` a save needs; with `from` and `to`, each night in the range that has overrides. Also the rig's `runtime`: only a rig Director runs takes overrides. Changes nothing."
    )]
    async fn get_night_overrides(
        &self,
        Parameters(args): Parameters<NightOverridesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = match (&args.date, &args.from, &args.to) {
            (Some(date), _, _) => overrides_path(&args.rig, date),
            (None, Some(from), Some(to)) => api::with_query(
                &format!(
                    "/director/v1/rigs/{}/night-overrides",
                    api::encode(&args.rig)
                ),
                [("from", Some(from.clone())), ("to", Some(to.clone()))],
            ),
            _ => return Ok(failure("Give `date` for one night, or `from` and `to`")),
        };
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Save one night's overrides for a rig Director runs: pin a plan, target or exposure plan to a window, exclude one, hold the rig, or set the order of plans. Send the night's whole list; it replaces what is stored. To see what the rig would shoot first, call get_night_plans with the same list as `override_draft`. Refuses a stale `expected_revision`, a rig Target Scheduler runs, a night that has ended, and a list the night cannot follow. Needs write access."
    )]
    async fn save_night_overrides(
        &self,
        Parameters(args): Parameters<SaveNightOverridesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({ "expected_revision": args.expected_revision, "entries": args.entries });
        self.answer(
            &ctx,
            Method::PUT,
            &overrides_path(&args.rig, &args.date),
            Some(body),
        )
        .await
    }

    #[tool(
        description = "Remove one night's overrides, so the rig follows its own program that night. Works on any rig. Refuses a stale `expected_revision`. Needs write access."
    )]
    async fn clear_night_overrides(
        &self,
        Parameters(args): Parameters<ClearNightOverridesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let body = json!({ "expected_revision": args.expected_revision });
        self.answer(
            &ctx,
            Method::DELETE,
            &overrides_path(&args.rig, &args.date),
            Some(body),
        )
        .await
    }

    #[tool(
        description = "Change projects and targets in the database of a rig Target Scheduler runs: a project's priority or state, and whether a target is active. Writes the changed columns to the rig's database and, for a catalog kept in step with Target Scheduler, to Target Scheduler's file, all or nothing. Each row carries the values as you read them (`was`, `was_active`); a row that changed since refuses. To see what the rig would shoot first, call get_night_plans with the same changes, without `was`, as `ts_draft`. Refuses a rig Director drives. Needs write access."
    )]
    async fn save_target_scheduler_changes(
        &self,
        Parameters(args): Parameters<TargetSchedulerChangesArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        if args.projects.is_empty() && args.targets.is_empty() {
            return Ok(failure("Give at least one project or target to change"));
        }
        let path = format!(
            "/director/v1/rigs/{}/target-scheduler",
            api::encode(&args.rig)
        );
        let body = json!({ "projects": args.projects, "targets": args.targets });
        self.answer(&ctx, Method::PUT, &path, Some(body)).await
    }

    #[tool(
        description = "A site's forecast: its settings (provider, cloud threshold, dew limit), the stored hours of cloud cover, temperature, dew point and humidity, whether night plans use it now (`fresh`), the last request's status and when the next refresh is due. Changes nothing."
    )]
    async fn get_site_forecast(
        &self,
        Parameters(args): Parameters<SiteArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!("/director/v1/sites/{}/forecast", api::encode(&args.site));
        self.answer(&ctx, Method::GET, &path, None).await
    }

    #[tool(
        description = "Request a site's forecast from its provider now and return it as get_site_forecast does. The server refreshes forecasts itself; use this after changing a site or when a forecast is stale. Refuses within 2 minutes of the last forecast, before the provider allows another request, or when forecasts are off; the error says how long to wait. Needs write access."
    )]
    async fn refresh_site_forecast(
        &self,
        Parameters(args): Parameters<SiteArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let path = format!(
            "/director/v1/sites/{}/forecast/refresh",
            api::encode(&args.site)
        );
        self.answer(&ctx, Method::POST, &path, None).await
    }

    #[tool(
        description = "What Rigs › Live shows. `rigs`: each rig's connection (`connectivity`), what it reports doing now (`status`), when its plugins last pulled the program, checked in and reported (`contacts`), the Sync plugin's sequence and problems (`sync`), completed operations, weather, and its catalog. `tonight`: each rig's clear dark hours tonight and what its runtime would shoot, from the night plans the server keeps (`refreshing` says a newer view is being computed). Times are when the server received each report; a stale report is not the present. Changes nothing."
    )]
    async fn get_live(
        &self,
        Parameters(args): Parameters<LiveArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let rigs = match self.get(&ctx, "/director/v1/rigs/status").await {
            Ok(rigs) => rigs,
            Err(error) => return Ok(error),
        };
        let mut live = json!({ "rigs": rigs });
        if args.tonight.unwrap_or(true) {
            let body = json!({ "nights": 1, "schedule_nights": 1, "moon_altitudes": false });
            // The rigs' status still answers when tonight cannot be planned.
            let planned = api::send(
                &self.state,
                &Caller::of(&ctx),
                Method::POST,
                "/director/v1/night-plans",
                Some(&body),
            )
            .await
            .and_then(api::data);
            live["tonight"] = planned.unwrap_or_else(|error| json!({ "unavailable": error }));
        }
        Ok(text_result(&live))
    }

    #[tool(
        description = "The plugins' recent actions on one rig's database, newest first: what the Sync and Director plugins asked for, when, and whether it worked. Rigs › Live shows this under History. Changes nothing."
    )]
    async fn get_plugin_history(
        &self,
        Parameters(args): Parameters<PluginHistoryArgs>,
        ctx: RequestContext<RoleServer>,
    ) -> ToolResult {
        let db = match self.database(&args.database) {
            Ok(db) => db,
            Err(error) => return Ok(error),
        };
        let path = format!(
            "/db/{}/plugin-history?limit={}",
            api::encode(&db.id),
            args.limit.unwrap_or(30).clamp(1, 200)
        );
        self.answer(&ctx, Method::GET, &path, None).await
    }
}
