//! One row of the header's job list: its fields, the view it links to, and
//! the text helpers the row builders share.

use psf_guard_core::job_line::catalog::PausableJob;
use psf_guard_core::job_text::joined;
use psf_stacking::ids::{DatabaseId, ProjectId, StackTarget, TargetId};
use serde::Serialize;
use serde_json::Value;

use super::state::{DatabaseState, ProjectOf};
use crate::previews::PreviewKind;

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    /// Stopped until a person acts, such as a transfer to review.
    Attention,
    /// At work now.
    Running,
    /// In a line a person can reorder.
    Queued,
    /// Paused for other work, or waiting for a retry.
    Waiting,
    /// Paused by a person until Resume or the next start.
    Paused,
}

impl RowStatus {
    pub(super) fn order(self) -> u32 {
        match self {
            Self::Attention => 0,
            Self::Running => 1,
            Self::Queued => 2,
            Self::Waiting => 3,
            Self::Paused => 4,
        }
    }
}

/// What kind of work a row lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    Refresh,
    Quality,
    Flats,
    Sites,
    Duplicates,
    Rejects,
    TargetPositions,
    Stack,
    Processing,
    Wbpp,
    Transfer,
    Backup,
    Catalog,
    Grading,
    Health,
    Headers,
    FlatUse,
    Upkeep,
    Preview,
    Import,
    Export,
    ArtifactSearch,
    PlanningPush,
    Pregeneration,
    WbppCleanup,
    StudioFiles,
    Fusion,
    FinishedPicture,
}

/// The two lines a person can reorder. Each runs one job at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum RowQueue {
    Stack,
    Wbpp,
}

impl RowQueue {
    pub(super) fn order(self) -> u64 {
        match self {
            Self::Stack => 0,
            Self::Wbpp => 1,
        }
    }
}

/// The route a row's Stop or move buttons call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[ts(rename = "JobControl")]
pub enum RowControl {
    Stack {
        job_id: String,
    },
    Duplicates {
        db_id: DatabaseId,
    },
    Rejects {
        db_id: DatabaseId,
    },
    TargetPositions {
        db_id: DatabaseId,
    },
    Backup,
    TsSync {
        job_id: String,
    },
    WbppRunning {
        db_id: DatabaseId,
    },
    WbppQueued {
        db_id: DatabaseId,
        queue_id: String,
    },
    Preview {
        preview: PreviewKind,
        key: String,
    },
    Import {
        db_id: DatabaseId,
    },
    Export {
        db_id: DatabaseId,
    },
    CatalogInstall,
    NoiseModelDownload,
    SkyMapInstall,
    LicenseCheck {
        key: String,
    },
    StudioHome {
        db_id: DatabaseId,
    },
    Fusion {
        project_id: psf_guard_fusion::model::FusedProjectId,
    },
    FinishedPicture {
        picture_id: psf_guard_finished_pictures::model::FinishedPictureId,
    },
}

/// The job a row's Pause or Resume button calls
/// (`POST /api/db/{db_id}/jobs/{job}/pause` or `/resume`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "JobPause")]
pub struct RowPause {
    pub db_id: DatabaseId,
    pub job: PausableJob,
    /// Whether a person paused the job: the row offers Resume.
    pub paused: bool,
}

/// A view in the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum LinkView {
    Grid,
    Sequence,
    Stacks,
    Calibration,
    /// A fused project, which belongs to no database.
    Fused,
}

/// The view that shows what a job works on. The client builds the URL:
/// `/{view}?db=…&project=…&target=…`, then `params` in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "JobLink")]
pub struct RowLink {
    pub view: LinkView,
    /// Absent for a view of several databases.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub db: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub project: Option<ProjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<i32>,
    /// More query parameters, as name and value pairs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<_>")]
    pub params: Vec<(String, String)>,
}

impl RowLink {
    pub(super) fn view(view: LinkView, db: &DatabaseId) -> Self {
        Self {
            view,
            db: Some(db.to_string()),
            project: None,
            target: None,
            params: Vec::new(),
        }
    }

    /// The page of a fused project.
    pub(super) fn fused(project: psf_guard_fusion::model::FusedProjectId) -> Self {
        Self {
            view: LinkView::Fused,
            db: None,
            project: None,
            target: None,
            params: Vec::new(),
        }
        .param("id", project.to_string())
    }

    pub(super) fn param(mut self, name: &str, value: impl Into<String>) -> Self {
        self.params.push((name.to_string(), value.into()));
        self
    }
}

/// One job in the header's list.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
pub struct JobRow {
    pub key: String,
    pub kind: RowKind,
    /// What is happening: "Stacking", "Analyzing quality".
    pub title: String,
    /// What it happens to: a database, or a target and channel.
    pub scope: String,
    /// The progress in words: "1/3 frames", a stage, a file.
    pub detail: String,
    pub status: RowStatus,
    /// Automatic or database-wide work, which runs after a person's work.
    pub background: bool,
    /// Work the server started rather than a person.
    pub automatic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub waiting_for: Option<String>,
    /// 0–100, or `null` when the job reports no progress. Waiting work
    /// keeps the progress it had reached.
    pub percent: Option<f64>,
    /// The work queued behind the current step, when the detail does not
    /// include it: "1 more rig to check", "3 channels to stack".
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remaining: Option<String>,
    /// The full path or file, for a tooltip.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub queue: Option<RowQueue>,
    /// Place among the queued jobs of its line, 0 next.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub position: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub control: Option<RowControl>,
    /// Whether Stop can end the job while it runs.
    pub stoppable: bool,
    /// Pause or Resume, for automatic work a person can pause.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pause: Option<RowPause>,
    /// Text for the row's corner in place of the status, such as
    /// "Retry scheduled".
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub state_label: Option<String>,
    /// The transfer job, as the transfers route lists it, for its controls.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "TransferJob")]
    pub transfer: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub link: Option<RowLink>,
    /// When a running processing run started, Unix seconds. The client
    /// adds the local time to the detail.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<i64>,
}

impl JobRow {
    pub(super) fn new(
        key: impl Into<String>,
        kind: RowKind,
        title: impl Into<String>,
        scope: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            kind,
            title: title.into(),
            scope: scope.into(),
            detail: String::new(),
            status: RowStatus::Running,
            background: false,
            automatic: false,
            waiting_for: None,
            percent: None,
            remaining: None,
            hint: None,
            queue: None,
            position: None,
            control: None,
            stoppable: false,
            pause: None,
            state_label: None,
            transfer: None,
            link: None,
            started_at: None,
        }
    }

    /// Mark the row as automatic work in the automatic tier.
    pub(super) fn automatic(mut self, automatic: bool) -> Self {
        self.automatic = automatic;
        self.background = automatic;
        self
    }

    /// Give the row Pause for `job` in the database `db`, or Resume while a
    /// person has paused it. A paused row shows `progress`, the progress the
    /// job had reached.
    pub(super) fn pausable(mut self, db: &DatabaseState, job: PausableJob, progress: &str) -> Self {
        let paused = db.paused.contains(&job);
        self.pause = Some(RowPause {
            db_id: db.id.clone(),
            job,
            paused,
        });
        if paused {
            self.status = RowStatus::Paused;
            self.detail = joined(["Paused", progress]);
            self.waiting_for = None;
            self.remaining = None;
            // A person's scan may run beside a paused analysis.
            self.hint = None;
            if progress.is_empty() {
                self.percent = None;
            }
        }
        self
    }
}

/// `Waiting for a stack build · 2/8 targets`: what the job waits for, then
/// the progress it had reached.
pub(super) fn waiting_detail(waiting_for: Option<&str>, progress: &str) -> String {
    let waiting = match waiting_for {
        Some(what) if !what.is_empty() => format!("Waiting for {what}"),
        _ => "Waiting to start".to_string(),
    };
    joined([waiting.as_str(), progress])
}

/// The last part of a path: the folder or file name.
pub(super) fn last_part(path: &str) -> &str {
    path.split(['/', '\\'])
        .rfind(|part| !part.is_empty())
        .unwrap_or(path)
}

/// A view at one target. When the target's project is unknown, the link
/// opens the database's images instead.
pub(super) fn target_link(
    view: LinkView,
    db: &DatabaseId,
    target: Option<TargetId>,
    project: Option<ProjectId>,
    project_of: ProjectOf,
) -> RowLink {
    let project = project.or_else(|| target.and_then(|target| project_of(db, target)));
    match project {
        Some(project) => RowLink {
            project: Some(project),
            target: target.map(|target| target.get()),
            ..RowLink::view(view, db)
        },
        None => RowLink::view(LinkView::Grid, db),
    }
}

pub(super) fn stacks_link(
    db: &DatabaseId,
    project: ProjectId,
    target: Option<StackTarget>,
) -> RowLink {
    RowLink {
        project: Some(project),
        target: target.map(|target| target.get()),
        ..RowLink::view(LinkView::Stacks, db)
    }
}
