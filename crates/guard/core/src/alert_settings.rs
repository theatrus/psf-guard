//! What the alerts settings hold: where messages go and which alerts are
//! on. The registry stores them as `alerts`, and the server's alerts job
//! reads them.

use std::collections::BTreeSet;
use std::sync::{PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The fewest and most bad frames in a row a person can ask for.
pub const MIN_BAD_FRAMES: u32 = 2;
pub const MAX_BAD_FRAMES: u32 = 20;
const DEFAULT_BAD_FRAMES: u32 = 3;

/// The longest before dusk a person can ask for tonight's plan, in minutes.
pub const MAX_MINUTES_BEFORE_DUSK: u32 = 6 * 60;
const DEFAULT_MINUTES_BEFORE_DUSK: u32 = 60;

// ----------------------------------------------------------------------
// Settings
// ----------------------------------------------------------------------

/// The alerts settings: where messages go and which alerts are on. Stored
/// in the registry as `alerts`; absent means every alert is off.
#[derive(
    Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS,
)]
pub struct AlertSettings {
    #[serde(default)]
    pub destinations: Vec<Destination>,
    #[serde(default)]
    pub frames_turning_bad: FramesTurningBad,
    #[serde(default)]
    pub goal_reached: GoalReached,
    #[serde(default)]
    pub stacks_refreshed: StacksRefreshed,
    #[serde(default)]
    pub tonights_plan: TonightsPlan,
    /// The address a phone reaches this server at, such as
    /// `https://guard.example.net`. When set, messages link to the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_address: Option<String>,
}

/// One place messages go.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS)]
#[ts(rename = "AlertDestination")]
pub struct Destination {
    pub id: String,
    pub name: String,
    pub kind: DestinationKind,
    pub url: String,
    /// An access token, sent as `Authorization: Bearer` to ntfy and to a
    /// webhook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default = "on")]
    pub on: bool,
    /// A Chatstronomy destination's pairing with the Hub. Kept in the
    /// registry; never sent to the browser.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    #[ts(skip)]
    pub pairing: Option<Pairing>,
}

fn on() -> bool {
    true
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "AlertDestinationKind")]
pub enum DestinationKind {
    Ntfy,
    Discord,
    Slack,
    Webhook,
    /// The Chatstronomy Hub, which posts in a telescope's Discord channels.
    Chatstronomy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS)]
#[ts(rename = "AlertFramesTurningBad")]
pub struct FramesTurningBad {
    #[serde(default)]
    pub on: bool,
    /// How many of the newest frames of one filter must all be bad.
    #[serde(default = "default_bad_frames")]
    pub frames: u32,
}

impl Default for FramesTurningBad {
    fn default() -> Self {
        Self {
            on: false,
            frames: DEFAULT_BAD_FRAMES,
        }
    }
}

fn default_bad_frames() -> u32 {
    DEFAULT_BAD_FRAMES
}

#[derive(
    Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS,
)]
#[ts(rename = "AlertGoalReached")]
pub struct GoalReached {
    #[serde(default)]
    pub on: bool,
}

/// A message when a night's frames have been stacked: once automatic
/// refreshes finish and no frame has arrived for a while.
#[derive(
    Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS,
)]
#[ts(rename = "AlertStacksRefreshed")]
pub struct StacksRefreshed {
    #[serde(default)]
    pub on: bool,
    #[serde(default)]
    pub send: StacksMessages,
}

#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
    ts_rs::TS,
)]
#[serde(rename_all = "snake_case")]
#[ts(rename = "AlertStacksMessages")]
pub enum StacksMessages {
    /// One message for each target, with its picture.
    #[default]
    EachTarget,
    /// One message for each database, listing every target.
    Summary,
}

/// A message for each rig before dusk at its site: what the rig is planned
/// to shoot tonight.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema, ts_rs::TS)]
#[ts(rename = "AlertTonightsPlan")]
pub struct TonightsPlan {
    #[serde(default)]
    pub on: bool,
    /// How long before dusk at the rig's site the message is sent.
    #[serde(default = "default_minutes_before_dusk")]
    pub minutes_before_dusk: u32,
}

impl Default for TonightsPlan {
    fn default() -> Self {
        Self {
            on: false,
            minutes_before_dusk: DEFAULT_MINUTES_BEFORE_DUSK,
        }
    }
}

fn default_minutes_before_dusk() -> u32 {
    DEFAULT_MINUTES_BEFORE_DUSK
}

impl AlertSettings {
    /// Drop any pairing these settings carry, and keep each one `stored`
    /// has for the same destination, kind and Hub address. A destination
    /// moved to another Hub must pair again.
    pub fn keep_pairings(&mut self, stored: Option<&AlertSettings>) {
        for destination in &mut self.destinations {
            destination.pairing = stored
                .into_iter()
                .flat_map(|stored| &stored.destinations)
                .find(|old| {
                    old.id == destination.id
                        && old.kind == destination.kind
                        && old.url == destination.url
                })
                .and_then(|old| old.pairing.clone());
        }
    }

    /// Whether a destination of `kind` is on.
    pub fn sends_to(&self, kind: DestinationKind) -> bool {
        self.destinations
            .iter()
            .any(|destination| destination.on && destination.kind == kind)
    }

    /// Whether any alert can be sent: an alert is on and a destination is.
    pub fn any_on(&self) -> bool {
        self.catalog_alerts_on() || self.sends_tonights_plan()
    }

    /// Whether an alert that reads a database's frames, plans or stacks can
    /// be sent. Each database's alerts job runs only for these.
    pub fn catalog_alerts_on(&self) -> bool {
        (self.frames_turning_bad.on || self.goal_reached.on || self.stacks_refreshed.on)
            && self.destinations.iter().any(|destination| destination.on)
    }

    /// Whether tonight's plan can be sent: it is on and a destination is.
    pub fn sends_tonights_plan(&self) -> bool {
        self.tonights_plan.on && self.destinations.iter().any(|destination| destination.on)
    }

    /// The settings as saved: names and addresses trimmed, a blank server
    /// address removed, and the frame count kept in range. An error explains
    /// the first destination that cannot be used.
    pub fn checked(mut self) -> Result<Self, String> {
        self.frames_turning_bad.frames = self
            .frames_turning_bad
            .frames
            .clamp(MIN_BAD_FRAMES, MAX_BAD_FRAMES);
        self.tonights_plan.minutes_before_dusk = self
            .tonights_plan
            .minutes_before_dusk
            .min(MAX_MINUTES_BEFORE_DUSK);
        self.server_address = self
            .server_address
            .map(|address| address.trim().trim_end_matches('/').to_owned())
            .filter(|address| !address.is_empty());
        if let Some(address) = &self.server_address {
            web_address(address).map_err(|error| format!("Server address: {error}"))?;
        }
        let mut ids = BTreeSet::new();
        for destination in &mut self.destinations {
            destination.name = destination.name.trim().to_owned();
            destination.url = destination.url.trim().to_owned();
            destination.token = destination
                .token
                .take()
                .map(|token| token.trim().to_owned())
                .filter(|token| !token.is_empty() && destination.kind.takes_token());
            if destination.name.is_empty() {
                destination.name = destination.kind.label().to_owned();
            }
            if destination.id.trim().is_empty() || !ids.insert(destination.id.clone()) {
                return Err(format!(
                    "{}: each destination needs its own id",
                    destination.name
                ));
            }
            destination
                .check_url()
                .map_err(|error| format!("{}: {error}", destination.name))?;
        }
        Ok(self)
    }
}

impl DestinationKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ntfy => "ntfy",
            Self::Discord => "Discord",
            Self::Slack => "Slack",
            Self::Webhook => "Webhook",
            Self::Chatstronomy => "Chatstronomy",
        }
    }

    /// Whether an access token entered for this kind is sent. Discord and
    /// Slack webhook addresses are their own secret; Chatstronomy uses its
    /// pairing.
    fn takes_token(self) -> bool {
        matches!(self, Self::Ntfy | Self::Webhook)
    }
}

impl Destination {
    /// Whether the URL can take messages: an `http` or `https` address, and
    /// `https` for Discord and Slack, whose webhooks are only served so.
    pub fn check_url(&self) -> Result<url::Url, String> {
        let url = web_address(&self.url)?;
        if matches!(self.kind, DestinationKind::Discord | DestinationKind::Slack)
            && url.scheme() != "https"
        {
            return Err(format!(
                "a {} webhook address starts with https://",
                self.kind.label()
            ));
        }
        // A Hub on this computer, for trying one out, may use http://.
        if self.kind == DestinationKind::Chatstronomy
            && url.scheme() != "https"
            && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        {
            return Err("a Chatstronomy Hub address starts with https://".into());
        }
        Ok(url)
    }
}

fn web_address(text: &str) -> Result<url::Url, String> {
    let url = url::Url::parse(text).map_err(|_| "enter a full address, such as https://…")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("enter an address that starts with http:// or https://".into());
    }
    Ok(url)
}

/// A destination's pairing with a Hub.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Pairing {
    /// This PSF Guard's ID on the Hub, kept from pairing to pairing.
    pub installation_id: Uuid,
    /// The device credential the Hub returned.
    pub credential: String,
    pub device_id: i64,
}

// The credential stays out of logs.
impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing")
            .field("installation_id", &self.installation_id)
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

static CURRENT: RwLock<Option<AlertSettings>> = RwLock::new(None);

/// Use the registry's alerts settings. A block that cannot be used leaves
/// every alert off, with a warning.
pub fn configure(stored: Option<&AlertSettings>) {
    let usable = stored.and_then(|settings| {
        settings
            .clone()
            .checked()
            .inspect_err(|error| tracing::warn!("Alerts settings ignored ({error})"))
            .ok()
    });
    *CURRENT.write().unwrap_or_else(PoisonError::into_inner) = usable;
}

/// The alerts settings in force.
pub fn current() -> AlertSettings {
    CURRENT
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}
