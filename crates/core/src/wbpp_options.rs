//! The options of a stacking run outside PSF Guard that the registry stores
//! and the server queues: how the run treats its frames and what it
//! integrates. The export module writes the run's scripts from them.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Whether the generated script runs the pipeline or only loads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WbppRun {
    /// Load the frames and groups, then stop with the dialog open. WBPP's
    /// grouping and reference choices are worth a look before an hour of
    /// integration starts, so this is the default.
    #[default]
    LoadOnly,
    /// Run the whole pipeline headless and exit.
    Full,
}

/// Where the runner finds the frames.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum WbppFiles {
    /// Under the frame roots beside the script, which it scans with `dir=`.
    #[default]
    Placed,
    /// Where they already are: `run-wbpp.js` carries the list and hands it
    /// to WBPP from inside PixInsight, so no command line has to hold it.
    ///
    /// `local_root` is the folder the list is relative to, as this machine
    /// sees it; absent, the frames' common parent. `remote_root` is the same
    /// folder as the machine running PixInsight sees it, when that is
    /// another machine (a drive letter or share for a Linux server's mount);
    /// absent, the local root. A frame outside the local root is named by
    /// its full path.
    Referenced {
        local_root: Option<PathBuf>,
        remote_root: Option<String>,
    },
}

/// How hard WBPP works at local normalization, as its own Presets dialog
/// puts it. A headless run starts from WBPP's defaults, which are the
/// maximum, so this mostly buys time back on a run that can afford less.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum WbppQuality {
    /// Local normalization on, PSF type Auto, every star WBPP will take.
    #[default]
    Maximum,
    /// Local normalization on, Moffat 4, 500 stars.
    Good,
    /// Local normalization off.
    Fast,
}

/// Whether light groups integrate the fast, in-memory way. WBPP switches
/// any group of 150 frames or more to it on its own, which a person running
/// headless would never see happen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum WbppFastIntegration {
    /// Never: every group takes the full weighted integration.
    #[default]
    Off,
    /// Let WBPP switch large groups to it, as it does in the dialog.
    Auto,
    /// Every light group.
    On,
}

/// Drizzle integration of the light groups, with WBPP's default drop shrink
/// and kernel and its fast overlap tables.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
pub enum WbppDrizzle {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "2x")]
    Scale2,
    #[serde(rename = "3x")]
    Scale3,
}

impl WbppDrizzle {
    pub fn scale(self) -> Option<u8> {
        match self {
            WbppDrizzle::Off => None,
            WbppDrizzle::Scale2 => Some(2),
            WbppDrizzle::Scale3 => Some(3),
        }
    }
}

/// The pixel rejection algorithm for the light integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
pub enum WbppRejection {
    PercentileClip,
    WinsorizedSigma,
    LinearFit,
    Esd,
    Rcr,
    Auto,
}

impl WbppRejection {
    /// WBPP's index for the `rejection_N` parameter.
    pub fn index(self) -> u8 {
        match self {
            WbppRejection::PercentileClip => 0,
            WbppRejection::WinsorizedSigma => 1,
            WbppRejection::LinearFit => 2,
            WbppRejection::Esd => 3,
            WbppRejection::Rcr => 4,
            WbppRejection::Auto => 5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WbppRejection::PercentileClip => "percentile clipping",
            WbppRejection::WinsorizedSigma => "Winsorized sigma clipping",
            WbppRejection::LinearFit => "linear fit clipping",
            WbppRejection::Esd => "generalized ESD",
            WbppRejection::Rcr => "robust Chauvenet",
            WbppRejection::Auto => "automatic",
        }
    }
}

/// What a run asks of WBPP beyond the frames.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ts_rs::TS)]
pub struct WbppOptions {
    #[serde(default)]
    pub quality: WbppQuality,
    #[serde(default)]
    pub fast_integration: WbppFastIntegration,
    #[serde(default)]
    pub drizzle: WbppDrizzle,
    /// Crop the integrated masters to the area every frame covers. Absent
    /// leaves WBPP's default (on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub autocrop: Option<bool>,
    /// The light integration's rejection algorithm. Absent leaves WBPP's
    /// default (automatic).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rejection: Option<WbppRejection>,
}

/// A request to start an outside stacking run for a project, a target or
/// one filter.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(optional_fields)]
pub struct StartWbppRunRequest {
    #[serde(default)]
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    #[serde(default)]
    pub target_id: Option<psf_stacking::ids::TargetId>,
    /// Count ungraded lights too. Rejects never go in.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub include_pending: bool,
    /// Restrict to one filter name (exact, case-insensitive).
    #[serde(default)]
    pub filter_name: Option<String>,
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub options: WbppOptions,
    /// Further `name=value` automation parameters for the stacking run,
    /// passed as given.
    #[serde(default)]
    #[ts(optional, as = "Option<_>")]
    pub extra_params: Vec<String>,
    /// Display label for the progress line ("project Bubble").
    #[serde(default)]
    pub scope_label: Option<String>,
    /// Where this run's folder goes, overriding the settings for one run.
    #[serde(default)]
    pub work_root: Option<String>,
    /// Save the masters below the database's process directory when the run
    /// finishes, in this folder (`<process_dir>/<folder>/master/`).
    #[serde(default)]
    pub publish_folder: Option<String>,
}

/// One run waiting to start. The line stores it as the run's tracked
/// journal record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueuedRun {
    pub id: String,
    pub db_id: String,
    /// Display label ("project Bubble"), as the run will show it.
    pub scope: String,
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    pub target_id: Option<psf_stacking::ids::TargetId>,
    pub queued_at: i64,
    pub request: StartWbppRunRequest,
}

/// What a client sees of a queued run: its place in the whole line, since
/// runs from every database share it.
#[derive(Debug, Clone, Serialize, PartialEq, ts_rs::TS)]
#[ts(rename = "WbppQueuedRun")]
pub struct QueuedRunSummary {
    pub id: String,
    pub scope: String,
    pub project_id: Option<psf_stacking::ids::ProjectId>,
    pub target_id: Option<psf_stacking::ids::TargetId>,
    /// 1 is next.
    pub position: usize,
    pub queued_at: i64,
}

impl QueuedRun {
    pub fn summary(&self, position: usize) -> QueuedRunSummary {
        QueuedRunSummary {
            id: self.id.clone(),
            scope: self.scope.clone(),
            project_id: self.project_id,
            target_id: self.target_id,
            position,
            queued_at: self.queued_at,
        }
    }
}

/// The number of stars WBPP's own maximum-quality preset lets local
/// normalization use.
const LN_MAX_STARS: u32 = 24576;

/// WBPP's index of the light image type in `rejection_N`.
const LIGHT_TYPE_INDEX: u8 = 4;

impl WbppOptions {
    /// The `name=value` parameters WBPP's automation mode takes for these
    /// options, in the spelling of WBPP 3.x.
    pub fn automation_params(&self) -> Vec<String> {
        let mut params = Vec::new();
        match self.quality {
            WbppQuality::Maximum => params.extend([
                "localNormalization=true".to_string(),
                "localNormalizationPsfType=6".to_string(),
                format!("localNormalizationPsfMaxStars={LN_MAX_STARS}"),
            ]),
            WbppQuality::Good => params.extend([
                "localNormalization=true".to_string(),
                "localNormalizationPsfType=2".to_string(),
                "localNormalizationPsfMaxStars=500".to_string(),
            ]),
            WbppQuality::Fast => params.push("localNormalization=false".to_string()),
        }
        // Read on import, before any frame is added, so no group ever
        // crosses the threshold that switches it.
        if self.fast_integration == WbppFastIntegration::Off {
            params.push("autoIntegrationMode=false".to_string());
        }
        if let Some(autocrop) = self.autocrop {
            params.push(format!("autocrop={autocrop}"));
        }
        if let Some(rejection) = self.rejection {
            params.push(format!(
                "rejection_{LIGHT_TYPE_INDEX}={}",
                rejection.index()
            ));
        }
        params
    }

    /// The per-group drizzle setting as the script's JavaScript literal, or
    /// `null` for none.
    pub fn drizzle_literal(&self) -> String {
        match self.drizzle.scale() {
            Some(scale) => format!("{{ enabled: true, fast: true, scale: {scale} }}"),
            None => "null".to_string(),
        }
    }

    /// The per-group Fast Integration setting as a JavaScript literal:
    /// `true`, `false`, or `null` to leave WBPP to it.
    pub fn fast_integration_literal(&self) -> &'static str {
        match self.fast_integration {
            WbppFastIntegration::Off => "false",
            WbppFastIntegration::On => "true",
            WbppFastIntegration::Auto => "null",
        }
    }

    /// One line per option, for the script's header and the person.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = vec![
            match self.quality {
                WbppQuality::Maximum => {
                    "Quality: maximum (local normalization on, PSF Auto, every star)".to_string()
                }
                WbppQuality::Good => {
                    "Quality: good (local normalization on, Moffat 4, 500 stars)".to_string()
                }
                WbppQuality::Fast => "Quality: fast (local normalization off)".to_string(),
            },
            match self.fast_integration {
                WbppFastIntegration::Off => {
                    "Fast Integration: off for every light group".to_string()
                }
                WbppFastIntegration::Auto => {
                    "Fast Integration: WBPP decides (on for groups of 150 frames or more)"
                        .to_string()
                }
                WbppFastIntegration::On => "Fast Integration: on for every light group".to_string(),
            },
            match self.drizzle.scale() {
                Some(scale) => format!("Drizzle: {scale}x, WBPP's default drop shrink and kernel"),
                None => "Drizzle: off".to_string(),
            },
        ];
        if let Some(autocrop) = self.autocrop {
            lines.push(format!("Autocrop: {}", if autocrop { "on" } else { "off" }));
        }
        if let Some(rejection) = self.rejection {
            lines.push(format!("Light rejection: {}", rejection.label()));
        }
        lines
    }
}

/// The server's queue of outside stacking runs, as the job journal reads
/// and restores it.
pub trait WbppRuns: Send + Sync + 'static {
    /// Records that the server stopped while a run was running.
    fn record_wbpp_cut_off(
        self: &std::sync::Arc<Self>,
        db_id: &str,
        request: &StartWbppRunRequest,
        pid: Option<u32>,
    );
    /// Puts back the runs that waited when the server stopped.
    fn restore_wbpp_queue(self: &std::sync::Arc<Self>, runs: Vec<(String, StartWbppRunRequest)>);
    /// The runs waiting in line, for the job journal.
    fn wbpp_journal_entries(&self) -> Vec<QueuedRun>;
}
