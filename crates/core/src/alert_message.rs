//! One alert message and what happened when it was sent.

use psf_stacking::ids::{StackTarget, TargetId};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;

/// What an alert's memory entry is, so an alert no destination took can be
/// forgotten.
#[derive(Debug, Clone, PartialEq)]
pub enum AlertKey {
    /// A target and filter's bad frames: `target:filter`.
    BadFrames(String),
    /// A target's goal.
    Goal(TargetId),
    /// The targets a stacks-refreshed message announced.
    Stacks(Vec<StackTarget>),
    /// A rig's plan for tonight. Its memory is the timer's own.
    TonightsPlan,
    Test,
}

/// One message to send.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alert {
    #[serde(skip)]
    pub key: AlertKey,
    /// The N.I.N.A. profile of the rig the alert is about: Chatstronomy
    /// posts in the channels of the telescope paired from it.
    #[serde(skip)]
    pub profile_id: Option<String>,
    /// A cached preview of the newest bad frame, for Chatstronomy.
    #[serde(skip)]
    pub preview: Option<PathBuf>,
    /// `frames_turning_bad`, `goal_reached`, `stacks_refreshed`,
    /// `tonights_plan` or `test`.
    pub event: &'static str,
    pub title: String,
    pub message: String,
    pub database: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// When PSF Guard noticed, in RFC 3339.
    pub at: String,
}

/// What happened when a message went to one destination.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema, ts_rs::TS)]
#[ts(rename = "AlertDelivery")]
pub struct Delivery {
    /// The destination's name.
    pub destination: String,
    pub sent: bool,
    /// The HTTP status the destination answered with, when it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub status: Option<u16>,
    /// Why the message was not sent. Never the body of the destination's
    /// reply, which may echo its address.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

pub fn partial_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".partial");
    path.with_file_name(name)
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or_default()
}

pub fn rfc3339(unix: i64) -> String {
    chrono::DateTime::from_timestamp(unix, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}
