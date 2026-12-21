//! What a server has installed for Seiza's models, and the download under
//! way, as Settings, the job line and stack previews read it.

use serde::{Deserialize, Serialize};

use crate::remote_work::noise_model::{self, Installed, Model};

/// What this server has installed for Seiza's models, and the download
/// under way: one part of `GET /api/tools/processing`.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(rename = "SeizaNoiseModel")]
pub struct SeizaInstall {
    /// ONNX Runtime, the noise model and the sharpen model on this server.
    pub installed: Installed,
    /// The ONNX Runtime path a person set, when one is set.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub onnxruntime: Option<String>,
    /// The ONNX Runtime release PSF Guard downloads for this server, or
    /// absent when it has none for this kind of computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub runtime_download: Option<String>,
    /// Whether ONNX Runtime is inside the macOS app this server runs from.
    /// The app then uses that library and no other.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub runtime_in_app: bool,
    /// The saved choice to run a model on the GPU and the Neural Engine at
    /// once. `installed.both_engines_available` is whether this server can.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<_>")]
    pub both_engines: bool,
    pub download: DownloadProgress,
}

impl SeizaInstall {
    /// Every viewer may see what is installed; folders and library paths
    /// on the server stay with the operator role.
    pub fn for_viewer(mut self) -> Self {
        self.installed.runtime_path = None;
        self.installed.folder = String::new();
        self.onnxruntime = None;
        // A problem other than "not installed" quotes a path or a loader's
        // error, and so does each backend's reason.
        let plain = |problem: &mut Option<String>, missing: &str, broken: &str| {
            if problem.as_deref().is_some_and(|text| text != missing) {
                *problem = Some(broken.to_string());
            }
        };
        plain(
            &mut self.installed.runtime_problem,
            noise_model::RUNTIME_MISSING,
            "ONNX Runtime on this server cannot be used",
        );
        plain(
            &mut self.installed.model_problem,
            noise_model::MODEL_MISSING,
            "The noise model on this server cannot be used",
        );
        plain(
            &mut self.installed.sharpen.problem,
            noise_model::SHARPEN_MODEL_MISSING,
            "The sharpen model on this server cannot be used",
        );
        self.installed.backends.clear();
        if self.download.error.is_some() {
            self.download.error = Some("The download failed".into());
            self.download.message = "The download failed".into();
        }
        self
    }
}

/// What a download fetches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "NoiseModelDownloadPart")]
#[serde(rename_all = "snake_case")]
pub enum DownloadPart {
    /// ONNX Runtime: Microsoft's release archive, from the first of
    /// `install::SOURCES` that serves it.
    Runtime,
    /// The latest noise model Seiza publishes.
    Model,
    /// The latest sharpen model Seiza publishes.
    SharpenModel,
}

impl DownloadPart {
    /// Every part, in the order a download fetches them.
    pub const ALL: [DownloadPart; 3] = [Self::Runtime, Self::Model, Self::SharpenModel];

    /// The model the part is, when it is one.
    pub fn model(self) -> Option<Model> {
        match self {
            Self::Runtime => None,
            Self::Model => Some(Model::Noise),
            Self::SharpenModel => Some(Model::Sharpen),
        }
    }
}

/// A download's state, for Settings and the job line.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(rename = "NoiseModelDownloadProgress")]
pub struct DownloadProgress {
    pub running: bool,
    /// The part being fetched now.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub part: Option<DownloadPart>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bytes_completed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub started_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub finished_at: Option<u64>,
}
