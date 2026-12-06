//! Persistent registry of configured databases.
//!
//! This is the on-disk source of truth for "which N.I.N.A. databases does the
//! user have configured?" It is shared by both the Tauri app and the CLI
//! `server` command — both read from and write to the same JSON file at the
//! platform-standard config location (or a user-supplied path via `--config`).
//!
//! The file is versioned. v1 was single-DB (`{database_path, image_directories}`).
//! v2 (current) supports many DBs, each with its own slug, display name,
//! `.sqlite` path, and image directories. Loading a v1 file migrates it to v2
//! in place, preserving a `.bak` backup.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::server::slug::{compute_default_slug, validate_slug};

/// Current on-disk schema version.
pub const CURRENT_SCHEMA_VERSION: u32 = 2;

/// One configured database. The `id` is the canonical URL-safe slug used in
/// `/api/db/{id}/...` and cache directories.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DbEntry {
    pub id: String,
    pub name: String,
    pub db_path: String,
    /// External TS file retained after importing an owned working catalog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ts_sync: Option<crate::ts_sync::Settings>,
    #[serde(default)]
    pub image_dirs: Vec<String>,
    /// Per-DB overrides for the out-of-tree reject-archive feature (see
    /// `docs/design/reject-archive.md`). All fields optional; absent values fall
    /// back to the CLI flag, then the compiled-in defaults
    /// (`segment_name = "REJECT"`, `depth = 1`,
    /// `sidecar_exts = [".json", ".txt"]`).
    ///
    /// The block itself is also optional; absent in older configs means
    /// "no per-DB overrides — use CLI flags or defaults entirely."
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reject_archive: Option<RejectArchiveOverrides>,
    /// Opt-in receiver for images posted by a remote N.I.N.A. instance or
    /// another acquisition client. The token is stored only as a salted
    /// SHA-256 digest; plaintext exists only in the management request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_image_upload: Option<RemoteImageUploadConfig>,
    /// Server-side destination for UI-triggered exports. Because the
    /// operator names this directory here (or in Settings), the export
    /// action itself needs no database-management grant — the UI only ever
    /// asks to export into this pre-consented location. Absent means server
    /// export is off and the UI offers the archive download instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_dir: Option<String>,
    /// Where finished work for this rig lives, such as `_Process` beside its
    /// `_Source`: a WBPP run's masters can be saved below it, one folder per
    /// processing project. Absent means the save is not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_dir: Option<String>,
    /// The folder that holds this database's PSF Studio files: pictures,
    /// their history, files from an editor and exports. Absent means
    /// `studio-documents/<id>/` beside this registry. Settings changes it
    /// by moving the files (see `crate::studio_home`), so do not edit it
    /// by hand while the folder in use holds files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub studio_dir: Option<String>,
    /// Import new frames from the image folders on its own. Absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autoimport: Option<AutoImportSettings>,
    /// What every import from the image folders leaves out: exclude and
    /// include patterns, and the light filters. Absent means none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_rules: Option<crate::commands::import::scan_rules::ScanRules>,
    /// Run the background quality scan on frames that arrive by sync, peer
    /// pull, remote upload or auto-import. Off unless a person turns it on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub analyze_new_frames: bool,
    /// Pair calibrated and registered copies other software wrote with the
    /// light they came from, instead of cataloguing them as lights. On
    /// unless a person turns it off; see `docs/design/calibrated-subs.md`.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub pair_calibrated_copies: bool,
    /// Measure quality on a light's calibrated copy, where it has one,
    /// instead of its raw file. Off unless a person turns it on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub scan_calibrated_copies: bool,
    /// Absent in older registries: preserve all three legacy choices as
    /// explicit overrides. An empty block inherits the shared defaults.
    /// The legacy booleans above remain resolved snapshots for older readers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing_overrides: Option<ProcessingOverrides>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProcessingDefaults {
    pub analyze_new_frames: bool,
    pub pair_calibrated_copies: bool,
    pub scan_calibrated_copies: bool,
}

impl Default for ProcessingDefaults {
    fn default() -> Self {
        Self {
            analyze_new_frames: false,
            pair_calibrated_copies: true,
            scan_calibrated_copies: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProcessingOverrides {
    pub analyze_new_frames: Option<bool>,
    pub pair_calibrated_copies: Option<bool>,
    pub scan_calibrated_copies: Option<bool>,
}

impl DbEntry {
    pub fn processing_overrides(&self) -> ProcessingOverrides {
        self.processing_overrides.unwrap_or(ProcessingOverrides {
            analyze_new_frames: Some(self.analyze_new_frames),
            pair_calibrated_copies: Some(self.pair_calibrated_copies),
            scan_calibrated_copies: Some(self.scan_calibrated_copies),
        })
    }
    pub fn resolve_processing(&mut self, defaults: ProcessingDefaults) {
        let own = self.processing_overrides();
        self.analyze_new_frames = own
            .analyze_new_frames
            .unwrap_or(defaults.analyze_new_frames);
        self.pair_calibrated_copies = own
            .pair_calibrated_copies
            .unwrap_or(defaults.pair_calibrated_copies);
        self.scan_calibrated_copies = own
            .scan_calibrated_copies
            .unwrap_or(defaults.scan_calibrated_copies);
    }
}

fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

/// When and what an automatic import brings in. A run scans the database's
/// configured image folders, drops every file the catalog already has
/// without reading its header, and imports the rest the way the Import
/// button does, with the same matching rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoImportSettings {
    pub enabled: bool,
    /// Run once when the server or desktop app opens the database.
    pub on_open: bool,
    /// Run again this many minutes after the last run. `0` means only on
    /// open.
    pub interval_minutes: u32,
    /// Lights, calibration frames, or both.
    pub scope: crate::commands::import::ImportScope,
    /// Queue the background quality scan for the frames a run brings in.
    pub backfill: bool,
    /// Take lights from a rig the catalog has not recorded. Off by default,
    /// as for a manual import.
    pub accept_other_rigs: bool,
    /// What a run does with lights that match no target in the catalog.
    /// Ask first by default: a run attaches frames to the targets the
    /// catalog has and holds the rest for a person to review, because the
    /// scheduler database is often shared with N.I.N.A. and synced to the
    /// rig. An entry saved before this setting existed reads the same way.
    pub new_targets: crate::commands::import::NewTargets,
}

/// The longest schedule: once a week.
pub const MAX_AUTOIMPORT_INTERVAL_MINUTES: u32 = 7 * 24 * 60;

impl Default for AutoImportSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            on_open: true,
            interval_minutes: 0,
            scope: crate::commands::import::ImportScope::All,
            backfill: true,
            accept_other_rigs: false,
            new_targets: crate::commands::import::NewTargets::Ask,
        }
    }
}

impl AutoImportSettings {
    pub fn validate(&self) -> Result<()> {
        if self.interval_minutes > MAX_AUTOIMPORT_INTERVAL_MINUTES {
            anyhow::bail!(
                "automatic import interval cannot exceed {MAX_AUTOIMPORT_INTERVAL_MINUTES} minutes"
            );
        }
        if self.enabled && !self.on_open && self.interval_minutes == 0 {
            anyhow::bail!("automatic import needs a run on open, a schedule, or both");
        }
        Ok(())
    }
}

/// What [`RemoteImageUploadConfig::token_holder`] answers for the single
/// remote API key, which belongs to no paired client.
pub const LEGACY_KEY_HOLDER: &str = "remote-api-key";

/// One paired client credential. Each pairing mints its own, so revoking a
/// laptop does not sign out the observatory machine. Only the salted hash
/// is stored; the plaintext existed once, in the pairing response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteClient {
    pub client_uuid: String,
    /// Operator-facing label, from the client's pairing request.
    pub name: String,
    pub token_salt: String,
    pub token_sha256: String,
    pub paired_at: i64,
    /// What paired: the N.I.N.A. Sync plugin, or another PSF Guard. Absent
    /// in registries written before peers could pair, when only the plugin
    /// did.
    #[serde(default, skip_serializing_if = "RemoteClientKind::is_plugin")]
    pub kind: RemoteClientKind,
}

/// What a paired credential belongs to. Each kind has its own sync grant:
/// [`RemoteImageUploadConfig::sync_enabled`] for the plugin,
/// [`RemoteImageUploadConfig::peer_sync_enabled`] for another PSF Guard.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteClientKind {
    /// The N.I.N.A. Sync plugin.
    #[default]
    Plugin,
    /// Another PSF Guard server.
    Peer,
}

impl RemoteClientKind {
    fn is_plugin(&self) -> bool {
        *self == Self::Plugin
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteImageUploadPlacement {
    /// Keep every received frame directly below the selected image root.
    /// This is the compatibility default for registries written before
    /// target-aware placement existed.
    #[default]
    Flat,
    /// Group lights and flats by target, with the frame type and filter below
    /// it. Other calibration kinds use their own top-level frame-type folder.
    TargetTree,
}

pub const DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE: &str = "%TARGET%/%TYPE%/%FILTER%";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteImageUploadTemplateSource {
    #[default]
    Preset,
    Catalog,
}

/// A validated server-owned directory layout below the configured receive
/// root. The client still supplies only the image basename.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteImageUploadDirectoryLayout {
    /// Effective template rendered for new uploads.
    pub template: String,
    /// Operator-selected template retained when catalog detection succeeds, so
    /// an empty or ambiguous later scan does not silently change the fallback.
    #[serde(default = "default_remote_upload_directory_template")]
    pub fallback_template: String,
    #[serde(default)]
    pub source: RemoteImageUploadTemplateSource,
    /// Catalog files which supported a detected layout. Zero for a preset.
    #[serde(default)]
    pub samples: usize,
}

/// Whether a layout carries a calendar date below its `%TARGET%` level — a
/// per-night folder that detection failed to turn into a token.
pub fn template_carries_a_date(template: &str) -> bool {
    fn is_iso_date(value: &str) -> bool {
        value.len() == 10
            && value.as_bytes().get(4) == Some(&b'-')
            && value.as_bytes().get(7) == Some(&b'-')
            && chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok()
    }
    template
        .split('/')
        .skip_while(|component| !component.contains("%TARGET%"))
        .any(|component| {
            (0..component.len().saturating_sub(9))
                .any(|start| component.get(start..start + 10).is_some_and(is_iso_date))
        })
}

fn default_remote_upload_directory_template() -> String {
    DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE.to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RemoteImageUploadConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub image_dir: String,
    #[serde(default)]
    pub token_salt: String,
    #[serde(default)]
    pub token_sha256: String,
    /// Per-client credentials from pairing. The legacy single token above
    /// keeps working for installs configured before pairing existed.
    #[serde(default)]
    pub clients: Vec<RemoteClient>,
    /// Opt this database into the remote scheduler sync protocol
    /// (`/api/sync/v1`). Independent of `enabled`, which covers image upload
    /// only. Defaults to false, so a token configured for uploads before the
    /// sync protocol existed does not silently gain merge and apply rights.
    #[serde(default)]
    pub sync_enabled: bool,
    /// The same grant for another PSF Guard: a paired peer, or any client
    /// using the single remote API key. `None` in a registry written before
    /// the grants were split follows `sync_enabled`, as it did then; it is
    /// fixed to a value the first time either grant changes
    /// ([`Self::pin_peer_sync`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_sync_enabled: Option<bool>,
    /// Server-derived layout below `image_dir`. The client still supplies
    /// only a basename; it can never choose a directory or relative path.
    #[serde(default)]
    pub placement: RemoteImageUploadPlacement,
    /// Persisted preset or catalog-derived template for `TargetTree`.
    /// Missing in older registries means the original target/type/filter tree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_layout: Option<RemoteImageUploadDirectoryLayout>,
}

impl RemoteImageUploadConfig {
    pub const MIN_TOKEN_LENGTH: usize = 24;
    pub const MAX_TOKEN_LENGTH: usize = 256;

    pub fn directory_template(&self) -> &str {
        self.directory_layout
            .as_ref()
            .map(|layout| layout.template.as_str())
            .unwrap_or(DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE)
    }

    pub fn fallback_directory_template(&self) -> &str {
        self.directory_layout
            .as_ref()
            .map(|layout| layout.fallback_template.as_str())
            .unwrap_or(DEFAULT_REMOTE_UPLOAD_DIRECTORY_TEMPLATE)
    }

    pub fn set_token(&mut self, token: &str) -> Result<()> {
        if token.len() < Self::MIN_TOKEN_LENGTH || token.len() > Self::MAX_TOKEN_LENGTH {
            anyhow::bail!(
                "remote image upload token must be {}-{} characters",
                Self::MIN_TOKEN_LENGTH,
                Self::MAX_TOKEN_LENGTH
            );
        }
        if token.chars().any(char::is_control) {
            anyhow::bail!("remote image upload token cannot contain control characters");
        }
        self.token_salt = uuid::Uuid::new_v4().simple().to_string();
        self.token_sha256 = salted_token_sha256(&self.token_salt, token);
        Ok(())
    }

    /// Remove the single remote API key. Paired clients keep working.
    pub fn clear_token(&mut self) {
        self.token_salt.clear();
        self.token_sha256.clear();
    }

    /// Whether another PSF Guard, or a client using the remote API key, may
    /// sync with this database.
    pub fn peer_sync_allowed(&self) -> bool {
        self.peer_sync_enabled.unwrap_or(self.sync_enabled)
    }

    /// Fix the peer grant to what it is now. Call this before changing
    /// `sync_enabled`, so turning the plugin's grant on or off leaves the
    /// peers' grant as it was.
    pub fn pin_peer_sync(&mut self) {
        self.peer_sync_enabled = Some(self.peer_sync_allowed());
    }

    /// Whether the credential `holder` (from [`Self::token_holder`]) may
    /// sync: a paired Sync plugin under `sync_enabled`, a paired peer or the
    /// remote API key under the peer grant.
    /// The kind of the paired client `holder`, or `None` when no such
    /// client is paired (the remote API key's holder among them).
    pub fn client_kind(&self, holder: &str) -> Option<RemoteClientKind> {
        self.clients
            .iter()
            .find(|client| client.client_uuid == holder)
            .map(|client| client.kind)
    }

    /// Whether any client of `kind` is paired.
    pub fn has_client_of(&self, kind: RemoteClientKind) -> bool {
        self.clients.iter().any(|client| client.kind == kind)
    }

    pub fn sync_allowed_for(&self, holder: &str) -> bool {
        match self.client_kind(holder) {
            Some(RemoteClientKind::Plugin) => self.sync_enabled,
            Some(RemoteClientKind::Peer) => self.peer_sync_allowed(),
            None => holder == LEGACY_KEY_HOLDER && self.peer_sync_allowed(),
        }
    }

    /// Whether a Sync plugin can sync with this database. With a plugin
    /// paired, its grant decides: turning scheduler sync off must not leave
    /// the plugin counted through a key it does not use. With none paired,
    /// the remote API key under the peer grant counts, because a plugin
    /// older than pairing uses it.
    pub fn sync_plugin_can_reach(&self) -> bool {
        if self.has_client_of(RemoteClientKind::Plugin) {
            self.sync_enabled
        } else {
            self.peer_sync_allowed() && self.legacy_key_configured()
        }
    }

    pub fn token_is_configured(&self) -> bool {
        self.legacy_key_configured() || !self.clients.is_empty()
    }

    /// Whether the single remote API key is set, as a well-formed salted hash.
    pub fn legacy_key_configured(&self) -> bool {
        self.token_salt.len() == 32
            && self.token_salt.bytes().all(|byte| byte.is_ascii_hexdigit())
            && self.token_sha256.len() == 64
            && self
                .token_sha256
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit())
    }

    pub fn token_matches(&self, token: &str) -> bool {
        self.token_holder(token).is_some()
    }

    /// Which credential `token` belongs to: a paired client's ID, or
    /// [`LEGACY_KEY_HOLDER`] for the single remote API key. All comparisons
    /// run (no early exit on the legacy match shape) with constant-time
    /// equality per candidate.
    pub fn token_holder(&self, token: &str) -> Option<&str> {
        let legacy = {
            let candidate = salted_token_sha256(&self.token_salt, token);
            constant_time_eq(self.token_sha256.as_bytes(), candidate.as_bytes())
        };
        let client = self
            .clients
            .iter()
            .filter(|client| client.token_salt.len() == 32 && client.token_sha256.len() == 64)
            .fold(None, |matched, client| {
                let candidate = salted_token_sha256(&client.token_salt, token);
                let this = constant_time_eq(client.token_sha256.as_bytes(), candidate.as_bytes());
                matched.or(this.then_some(client.client_uuid.as_str()))
            });
        client.or(legacy.then_some(LEGACY_KEY_HOLDER))
    }

    /// Add a paired client credential, returning its id. Validates the token
    /// the same way `set_token` does; the legacy single token is untouched.
    pub fn add_client(
        &mut self,
        name: &str,
        token: &str,
        kind: RemoteClientKind,
    ) -> Result<String> {
        if token.len() < Self::MIN_TOKEN_LENGTH || token.len() > Self::MAX_TOKEN_LENGTH {
            anyhow::bail!(
                "client token must be {}-{} characters",
                Self::MIN_TOKEN_LENGTH,
                Self::MAX_TOKEN_LENGTH
            );
        }
        let client_uuid = uuid::Uuid::new_v4().to_string();
        let token_salt = uuid::Uuid::new_v4().simple().to_string();
        let token_sha256 = salted_token_sha256(&token_salt, token);
        self.clients.push(RemoteClient {
            client_uuid: client_uuid.clone(),
            name: name.trim().to_string(),
            token_salt,
            token_sha256,
            paired_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0),
            kind,
        });
        Ok(client_uuid)
    }

    /// Revoke one paired client. Returns whether anything was removed.
    pub fn revoke_client(&mut self, client_uuid: &str) -> bool {
        let before = self.clients.len();
        self.clients
            .retain(|client| client.client_uuid != client_uuid);
        self.clients.len() != before
    }

    /// Resolve the selected receive directory and prove that it is exactly
    /// one of this database's configured image roots.
    pub fn validated_image_dir(&self, image_dirs: &[String]) -> Result<PathBuf> {
        if !self.enabled {
            anyhow::bail!("remote image upload is disabled");
        }
        // No Sync key is needed: a Director pairing uploads too, and each
        // route checks its own credential on every request.
        if self.image_dir.trim().is_empty() {
            anyhow::bail!("remote image upload directory is not configured");
        }

        let selected = dunce::canonicalize(&self.image_dir).with_context(|| {
            format!("resolving remote image upload directory {}", self.image_dir)
        })?;
        if !selected.is_dir() {
            anyhow::bail!(
                "remote image upload directory is not a directory: {}",
                selected.display()
            );
        }

        let is_registered_root = image_dirs.iter().any(|root| {
            dunce::canonicalize(root)
                .map(|root| root == selected)
                .unwrap_or(false)
        });
        if !is_registered_root {
            anyhow::bail!("remote image upload directory must be one of the database's image_dirs");
        }
        Ok(selected)
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut difference = 0u8;
    for (&left, &right) in left.iter().zip(right) {
        difference |= left ^ right;
    }
    difference == 0
}

fn salted_token_sha256(salt: &str, token: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update([0]);
    hasher.update(token.as_bytes());
    sha256_digest_hex(hasher.finalize())
}

fn sha256_digest_hex(digest: impl AsRef<[u8]>) -> String {
    let digest = digest.as_ref();
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(encoded, "{byte:02x}").expect("writing to a String cannot fail");
    }
    encoded
}

/// Persisted per-DB override block for the reject archive. All fields are
/// optional so users can set just the knobs they care about (e.g. only the
/// segment name) without re-specifying every default.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct RejectArchiveOverrides {
    /// Folder name inserted into the archive path. Default `"REJECT"`.
    /// Validated (URL-safe-ish, no path separators) at command time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment_name: Option<String>,
    /// How many path segments below `image_dir` to descend before
    /// inserting `segment_name`. Default `1` (right under the project
    /// folder); set to `0` to drop everything into a single per-image-dir
    /// REJECT bucket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
    /// Extensions of sibling files that move alongside the primary frame.
    /// Defaults to `.json`, `.txt` (set via the resolver in the CLI command —
    /// this slot is only the override). A frame container is refused here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidecar_exts: Option<Vec<String>>,
}

/// A remote PSF Guard this instance can sync with.
///
/// Unlike an incoming key, which is stored as a digest because the server only
/// ever needs to *check* it, an outgoing key has to be presented on every
/// request — so it is kept in the clear. That makes the registry file a
/// credential store: it is the user's own config, but it should be readable
/// only by them. The API never returns the key to a browser.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PeerEntry {
    /// URL-safe slug used in `/api/peers/{id}`.
    pub id: String,
    pub name: String,
    /// Base URL, e.g. `https://telescope.example:3000`.
    pub base_url: String,
    #[serde(default)]
    pub token: String,
    /// Which of the peer's catalogs to use. Absent means "whichever its key
    /// opens", which is the only one it will accept anyway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
}

/// Persisted shape of the database registry on disk (v2+).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DbRegistry {
    pub schema_version: u32,
    #[serde(default)]
    pub databases: Vec<DbEntry>,
    #[serde(default)]
    pub processing_defaults: ProcessingDefaults,
    /// Hint for the UI: which DB was last interacted with. Optional; the
    /// merged-overview UI ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_db_id: Option<String>,
    /// Process-global Seiza catalog configuration shared by every database.
    /// Additive within registry v2: an absent block lets Seiza search its
    /// standard environment, executable-adjacent, and platform data paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astrometry: Option<crate::astrometry::AstrometryConfig>,
    /// Remote PSF Guard instances this one can sync with. Additive within
    /// registry v2; absent means none are configured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peers: Vec<PeerEntry>,
    /// Process-global calibration matching settings shared by every database,
    /// edited from the settings panel. Additive within registry v2; absent
    /// means the library defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration: Option<CalibrationSettings>,
    /// Process-global star detection for the quality scan: a default row
    /// and each rig's own, edited in Settings › Review. Additive within
    /// registry v2; absent means N.I.N.A.'s defaults for every rig.
    /// A block this build cannot read (a later release's, or a bad hand
    /// edit) is ignored with a warning rather than failing the registry.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "crate::star_detection::deserialize_lenient"
    )]
    pub star_detection: Option<StarDetectionSettings>,
    /// Process-global export defaults shared by every database, edited from
    /// the settings panel. Additive within registry v2; absent means the
    /// standard layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<ExportSettings>,
    /// Process-global automatic stack preview policy, edited from the
    /// settings panel. Additive within registry v2; absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stacking: Option<StackAutomationSettings>,
    /// Shares of the processor for interactive and background work, edited
    /// on the Stacking settings page. Absent uses the server config file's
    /// values. Additive within registry v2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workers: Option<WorkerSettings>,
    /// How full the cache's volume may get before PSF Guard culls image
    /// previews, edited in Settings. Additive within registry v2; absent
    /// uses the default limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageSettings>,
    /// Process-global AstroBin export settings, edited from the settings
    /// panel and the export dialog. Additive within registry v2; absent
    /// means no filter has an AstroBin id yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub astrobin: Option<AstroBinSettings>,
    /// Where PixInsight is on this machine, for in-app WBPP runs. Additive
    /// within registry v2; absent means the standard install path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixinsight: Option<PixInsightSettings>,
    /// The periodic backup, edited in Settings › Backups. Additive within
    /// registry v2; absent means off. A block this version cannot read
    /// reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub backups: Option<crate::backup::schedule::BackupSettings>,
    /// The server's scoring defaults, edited in Settings › Review: what every
    /// view's scoring starts from and automatic stack builds use. Absent
    /// until first saved, which means the built-in values. A block this
    /// version cannot read reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub scoring: Option<crate::server::stack_preview::StackScoringSettings>,
    /// The workers that may join this server, and the folder their task
    /// files go through, edited in Settings › Workers. Additive within
    /// registry v2; absent means no worker may join. A block this version
    /// cannot read reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub remote_workers: Option<RemoteWorkerSettings>,
    /// The path of an ONNX Runtime a person installed for the noise model
    /// and the sharpen model, edited in Settings › Stacking. Additive within registry
    /// v2; absent uses the ONNX Runtime PSF Guard downloaded. A block this
    /// version cannot read reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub noise_model: Option<crate::server::noise_model::NoiseModelSettings>,
    /// Where offline sky maps are kept. A value this version cannot read
    /// reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub sky_maps: Option<crate::server::sky_map_admin::SkyMapsSettings>,
    /// Night alerts: where messages go and which alerts are on, edited in
    /// Settings › Alerts. Absent means every alert is off. A block this
    /// version cannot read reads as absent.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub alerts: Option<crate::server::alerts::AlertSettings>,
}

/// Who may join this server as a worker, and where task files go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteWorkerSettings {
    /// One token per worker; the secret is stored only as its hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<WorkerTokenRecord>,
    /// The folder task files go through, as an absolute path. Absent puts
    /// it in the cache folder. A worker in shared mode must see this folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange_folder: Option<String>,
    /// Where processing steps run, whatever provider runs them. The key
    /// is from when RC-Astro's tools were the only providers.
    #[serde(default)]
    pub rc_astro: WorkPlacement,
    /// Where stack builds' channels are stacked. This server unless chosen
    /// otherwise.
    #[serde(default = "WorkPlacement::this_server")]
    pub stack: WorkPlacement,
}

impl Default for RemoteWorkerSettings {
    fn default() -> Self {
        Self {
            tokens: Vec::new(),
            exchange_folder: None,
            rc_astro: WorkPlacement::default(),
            stack: WorkPlacement::this_server(),
        }
    }
}

/// Where one kind of work runs: on workers, on this server, or on workers
/// with this server as the fallback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkPlacement {
    /// A connected worker that takes the work runs it; this server runs it
    /// while none is connected.
    #[default]
    WorkersFirst,
    /// Only workers run it; this server never does.
    WorkersOnly,
    /// Only this server runs it.
    ThisServer,
}

impl WorkPlacement {
    /// Only this server: where stack builds run unless chosen otherwise.
    pub fn this_server() -> Self {
        WorkPlacement::ThisServer
    }

    /// Where a kind of work runs before anyone chooses: stack builds on
    /// this server, everything else on workers first.
    pub fn default_for(kind: crate::remote_work::protocol::TaskKind) -> Self {
        match kind {
            crate::remote_work::protocol::TaskKind::StackChannel => Self::this_server(),
            crate::remote_work::protocol::TaskKind::RcAstroStep
            | crate::remote_work::protocol::TaskKind::ProcessingStep => Self::default(),
        }
    }

    /// Whether a worker may run the work: this server's own, or another
    /// machine's.
    pub fn allows(self, this_server: bool) -> bool {
        match self {
            WorkPlacement::WorkersFirst => true,
            WorkPlacement::WorkersOnly => !this_server,
            WorkPlacement::ThisServer => this_server,
        }
    }
}

/// A worker token: its name and the SHA-256 of its secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerTokenRecord {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created_at: i64,
}

/// What the AstroBin CSV export needs from the person: which equipment
/// database id each of their filter names stands for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AstroBinSettings {
    /// Filter name, as the catalog spells it, to AstroBin filter id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub filter_ids: std::collections::BTreeMap<String, u32>,
}

/// Where generated files go and how full their volumes may get.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSettings {
    /// Highest share of the cache volume, in percent, that may be used
    /// before image previews are culled; 100 turns culling off. Absent uses
    /// the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_volume_percent: Option<u8>,
    /// Limits for the stack and calibration master volumes, when they
    /// differ from the cache's. Absent uses `max_volume_percent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_max_volume_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_max_volume_percent: Option<u8>,
    /// Folders a person chose, as absolute paths. The server config file or
    /// command line wins over these; absent stacks and masters go in the
    /// cache, and an absent cache uses the server's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calibration_dir: Option<String>,
    /// Moves Settings asked for and the next start carries out: one per
    /// folder, from the folder in use when it was saved. A move that fails
    /// stays here and is tried again.
    #[serde(
        default,
        deserialize_with = "lenient_moves",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub moves: Vec<StorageMove>,
}

impl StorageSettings {
    /// Whether nothing differs from the defaults, so the block can go.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// A choice a newer build may write with a value this one does not know.
/// It reads as unset, so one new option never stops the registry loading;
/// the next save drops it, as an older build drops any field it lacks.
fn lenient<'de, D, T>(deserializer: D) -> std::result::Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let Some(value) = Option::<serde_json::Value>::deserialize(deserializer)? else {
        return Ok(None);
    };
    match serde_json::from_value(value.clone()) {
        Ok(parsed) => Ok(Some(parsed)),
        Err(error) => {
            tracing::warn!(
                "Registry setting {value} is unknown to this version ({error}); using the default"
            );
            Ok(None)
        }
    }
}

/// Folder moves this version cannot read are left out; the rest still run.
fn lenient_moves<'de, D>(deserializer: D) -> std::result::Result<Vec<StorageMove>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(values
        .into_iter()
        .filter_map(|value| match serde_json::from_value(value.clone()) {
            Ok(planned) => Some(planned),
            Err(error) => {
                tracing::warn!("Skipping folder move {value} this version cannot read ({error})");
                None
            }
        })
        .collect())
}

/// A folder move waiting for the next start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageMove {
    pub kind: crate::server::storage::StorageKind,
    /// Absolute.
    pub from: String,
    /// Absolute.
    pub to: String,
}

/// The processor shares a person chose, over the server config file's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct WorkerSettings {
    /// Fraction of logical cores for work a person waits on: stack builds
    /// they start, quality scans, previews. Absent keeps the config's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive_ratio: Option<f64>,
    /// Fraction for work nobody waits on: automatic stack refreshes,
    /// preview pre-generation, quality backfill. Absent keeps the config's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_ratio: Option<f64>,
    /// Processing memory budget; absent uses the server config file's limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_budget_fraction: Option<f64>,
}

impl WorkerSettings {
    /// `base` with these shares over it, each clamped to 5–100%.
    pub fn apply(
        &self,
        base: crate::concurrency::WorkerPolicy,
    ) -> crate::concurrency::WorkerPolicy {
        let mut policy = base;
        if let Some(ratio) = self.interactive_ratio {
            policy = policy.with_interactive_ratio(ratio.clamp(0.05, 1.0));
        }
        if let Some(ratio) = self.background_ratio {
            policy = policy.with_background_ratio(ratio.clamp(0.05, 1.0));
        }
        if let Some(fraction) = self.memory_budget_fraction.filter(|v| v.is_finite()) {
            policy.memory_budget_fraction = fraction.clamp(0.05, 1.0);
        }
        policy
    }
}

/// Whether, and how soon, remembered stack previews rebuild on their own
/// when frames arrive or grades change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StackAutomationSettings {
    /// Absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automatic_previews: Option<bool>,
    /// Minutes an arrival or sync settles before the refresh; absent uses
    /// the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrival_delay_minutes: Option<u32>,
    /// Minutes a grade change settles before the refresh; absent uses the
    /// default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade_delay_minutes: Option<u32>,
    /// How stack previews integrate their frames; absent uses Seiza's
    /// recommended method.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub method: Option<crate::server::stack_preview::StackMethod>,
    /// Which of a stack's passes run on the GPU; absent runs every pass
    /// there, Seiza's default.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub gpu: Option<crate::server::stack_preview::StackGpu>,
    /// Automatic refreshes also stack channels with no stack yet; absent
    /// means only the channels already stacked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_new_channels: Option<bool>,
    /// How far back a new channel's frames may reach, in days; 0 takes any
    /// age. Absent uses the default week.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_channel_window_days: Option<u32>,
    /// Run a channel's processing again when its stack refreshes; absent
    /// means on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reapply_processing: Option<bool>,
}

impl StackAutomationSettings {
    pub fn policy(&self) -> crate::server::stack_preview::automatic::AutomationPolicy {
        let defaults = crate::server::stack_preview::automatic::AutomationPolicy::default();
        crate::server::stack_preview::automatic::AutomationPolicy {
            enabled: self.automatic_previews.unwrap_or(defaults.enabled),
            arrival_delay_minutes: self
                .arrival_delay_minutes
                .unwrap_or(defaults.arrival_delay_minutes),
            grade_delay_minutes: self
                .grade_delay_minutes
                .unwrap_or(defaults.grade_delay_minutes),
            build_new_channels: self
                .build_new_channels
                .unwrap_or(defaults.build_new_channels),
            // Clamped, so a hand-edited value cannot block every save.
            new_channel_window_days: self
                .new_channel_window_days
                .unwrap_or(defaults.new_channel_window_days)
                .min(crate::server::stack_preview::automatic::MAX_NEW_CHANNEL_WINDOW_DAYS),
            reapply_processing: self
                .reapply_processing
                .unwrap_or(defaults.reapply_processing),
        }
    }
}

/// How far apart two readings may sit and still calibrate each other.
///
/// Lives beside [`DbRegistry::astrometry`] rather than in the server TOML for
/// the same reason: it is a property of the person's rig, not of one
/// deployment, and the settings panel — served identically in browser and
/// desktop modes — is where they will reach for it when a flat is refused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CalibrationSettings {
    /// The tunable checks, key to value, for every rig without a value of
    /// its own: `rotation_tolerance_deg`, `dark_reach_days`,
    /// `check_no_flat`, `grade_flat_dim` and the rest of
    /// [`crate::calibration::rules::fields`]. Kept flat beside the other
    /// keys, so the keys older builds know (`rotation_tolerance_deg`,
    /// `external_masters`, `dark_reach_days`, `complete_dark_frames`,
    /// `dark_choice`, `flat_max_age_days`) stay where they read them. An
    /// absent key uses the default; a value this build cannot read is kept
    /// and reads as absent.
    #[serde(flatten)]
    pub rules: crate::calibration::RuleValues,
    /// Mask stars in raw flats before integration. Absent means disabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flat_star_masking: Option<bool>,
    /// Stacks leave out lights that cannot be calibrated. Absent means off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_uncalibrated: Option<bool>,
    /// Each rig's own values, by the calibration library's rig UUID (see
    /// [`crate::calibration::rules::light_rig_uuid`]). A rig's value beats
    /// the global one, which beats the default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rigs: BTreeMap<String, RigCalibrationSettings>,
    /// Each rig's overscan geometry, by rig UUID. Kept apart from
    /// [`Self::rigs`] because it is not a tunable check that inherits: it
    /// describes the camera's readout, and applies to every frame from that
    /// camera at that size and binning (see [`crate::calibration::overscan`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overscan: BTreeMap<String, crate::calibration::overscan::RigOverscan>,
}

/// How the quality scan detects stars, by rig: see [`crate::star_detection`].
pub use crate::star_detection::{RigStarDetectionEntry, StarDetectionSettings};

/// One rig's own calibration values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RigCalibrationSettings {
    /// What the rig was called when its values were saved, to name it when
    /// no open catalog holds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Key to value, as [`CalibrationSettings::rules`]; absent inherits.
    #[serde(flatten)]
    pub rules: crate::calibration::RuleValues,
}

/// What the export dialog starts from. The dialog still offers every layout
/// on each export; this only seeds the choice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ExportSettings {
    /// Layout new exports start from. Absent means the standard
    /// grouped-by-target tree.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub default_layout: Option<crate::commands::export::ExportLayout>,
    /// The WBPP settings an export or an in-app run starts from. Absent
    /// means the defaults.
    #[serde(
        default,
        deserialize_with = "lenient",
        skip_serializing_if = "Option::is_none"
    )]
    pub wbpp: Option<crate::commands::export::wbpp::WbppOptions>,
}

/// Cleanup of PSF Guard's WBPP work folders. Zero master days keeps masters forever.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WbppStoragePolicy {
    pub max_volume_percent: u8,
    pub intermediate_days: u32,
    pub master_days: u32,
}

impl Default for WbppStoragePolicy {
    fn default() -> Self {
        Self {
            max_volume_percent: 90,
            intermediate_days: 7,
            master_days: 90,
        }
    }
}

impl WbppStoragePolicy {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_volume_percent > 100 {
            return Err("WBPP volume usage limit must be between 0 and 100 percent".into());
        }
        if self.intermediate_days > 36500 || self.master_days > 36500 {
            return Err("WBPP retention must be between 0 and 36500 days".into());
        }
        if self.master_days != 0
            && (self.intermediate_days > 0 && self.master_days < self.intermediate_days)
        {
            return Err("WBPP masters must be kept at least as long as intermediate files".into());
        }
        Ok(())
    }
}

/// Where PixInsight is, for running WBPP from inside PSF Guard.
///
/// Lives in the registry beside the other process-global preferences: it is
/// a property of the machine the server runs on, and the settings panel is
/// where a person looks when a run says PixInsight was not found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PixInsightSettings {
    /// The PixInsight executable (`PixInsight.sh` on Linux). Absent means
    /// look in each platform's standard place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<String>,
    /// Where WBPP runs put their script and output, since a run writes
    /// gigabytes and the cache may sit on a small disk. Absent means the
    /// database's export directory when it has one, else the stack folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_dir: Option<String>,
    #[serde(default)]
    pub storage: WbppStoragePolicy,
}

impl Default for DbRegistry {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            databases: Vec::new(),
            processing_defaults: ProcessingDefaults::default(),
            active_db_id: None,
            astrometry: None,
            peers: Vec::new(),
            calibration: None,
            star_detection: None,
            export: None,
            stacking: None,
            workers: None,
            storage: None,
            astrobin: None,
            pixinsight: None,
            backups: None,
            scoring: None,
            remote_workers: None,
            noise_model: None,
            sky_maps: None,
            alerts: None,
        }
    }
}

/// v1 (legacy) on-disk shape: single database, single set of image dirs.
#[derive(Debug, Clone, Deserialize)]
struct LegacyConfigV1 {
    #[serde(default)]
    database_path: Option<String>,
    #[serde(default)]
    image_directories: Vec<String>,
}

impl DbRegistry {
    /// Default path on this platform where the registry is persisted.
    pub fn default_path() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .ok_or_else(|| anyhow::anyhow!("Could not determine config directory"))?
            .join("psf-guard");
        std::fs::create_dir_all(&dir).context("creating config directory")?;
        Ok(dir.join("config.json"))
    }

    /// Load from the given file. Returns `Default::default()` if the file
    /// doesn't exist yet. If the file is v1, migrates in place and writes back
    /// a v2 file (preserving the original as `<file>.bak`).
    pub fn load_or_init(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }

        let raw = std::fs::read_to_string(path)
            .with_context(|| format!("reading config at {}", path.display()))?;

        // Try to parse as v2 (or anything with schema_version).
        match serde_json::from_str::<DbRegistry>(&raw) {
            Ok(mut reg) if reg.schema_version >= 1 => {
                // Dedup any duplicate slugs introduced by hand-editing.
                reg.dedup_and_validate()?;
                for entry in &mut reg.databases {
                    entry.resolve_processing(reg.processing_defaults);
                }
                if reg.retire_dated_catalog_layouts() {
                    // Persist the repair now: this loader serves read paths
                    // that never save, and a file left as it was would warn
                    // on every load and resume filing under one night for any
                    // other reader.
                    if let Err(error) = reg.save(path) {
                        tracing::warn!(
                            "Could not persist the repaired remote upload layout to {}: {error:#}",
                            path.display()
                        );
                    }
                }
                Ok(reg)
            }
            _ => {
                // Fall through to v1 migration.
                let v1: LegacyConfigV1 = serde_json::from_str(&raw)
                    .with_context(|| "config is neither v2 nor a recognizable v1 shape")?;
                let migrated = Self::migrate_from_v1(v1, path)?;
                Ok(migrated)
            }
        }
    }

    /// 0.9.2 could detect a catalog layout with a literal date in it
    /// (`…/NIGHT_2025-12-14/…`) and every upload since has been filed under
    /// that one night. Detection no longer produces such a layout, but a
    /// stored one is only replaced by a rescan, so a catalog match that
    /// carries a date below the target is returned to its fallback here, at
    /// load, and logged. The next save persists the repair.
    fn retire_dated_catalog_layouts(&mut self) -> bool {
        let mut changed = false;
        for entry in &mut self.databases {
            let Some(config) = entry.remote_image_upload.as_mut() else {
                continue;
            };
            let Some(layout) = config.directory_layout.as_ref() else {
                continue;
            };
            if layout.source != RemoteImageUploadTemplateSource::Catalog
                || !template_carries_a_date(&layout.template)
            {
                continue;
            }
            let fallback = layout.fallback_template.clone();
            tracing::warn!(
                database = %entry.id,
                template = %layout.template,
                "Retired a remote upload layout that fixes one date; using {fallback} until the next catalog rescan"
            );
            config.directory_layout = Some(RemoteImageUploadDirectoryLayout {
                template: fallback.clone(),
                fallback_template: fallback,
                source: RemoteImageUploadTemplateSource::Preset,
                samples: 0,
            });
            changed = true;
        }
        changed
    }

    fn migrate_from_v1(v1: LegacyConfigV1, path: &Path) -> Result<Self> {
        let bak = path.with_extension("json.bak");
        std::fs::copy(path, &bak)
            .with_context(|| format!("backing up v1 config to {}", bak.display()))?;
        tracing::info!(
            "Migrated legacy single-DB config; backup written to {}",
            bak.display()
        );

        let mut reg = DbRegistry::default();
        if let Some(db_path) = v1.database_path.filter(|s| !s.trim().is_empty()) {
            let slug = compute_default_slug(&db_path);
            let name = PathBuf::from(&db_path)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Database".to_string());
            reg.active_db_id = Some(slug.clone());
            reg.databases.push(DbEntry {
                ts_sync: None,
                id: slug,
                name,
                db_path,
                image_dirs: v1.image_directories,
                reject_archive: None,
                remote_image_upload: None,
                export_dir: None,
                process_dir: None,
                studio_dir: None,
                autoimport: None,
                scan_rules: None,
                analyze_new_frames: false,
                pair_calibrated_copies: true,
                scan_calibrated_copies: false,
                processing_overrides: None,
            });
        }
        reg.save(path)?;
        Ok(reg)
    }

    /// Persist to disk atomically (temp file + rename).
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).context("creating config directory")?;
        }
        let tmp = path.with_extension("json.tmp");
        let body = serde_json::to_string_pretty(self).context("serializing registry")?;
        std::fs::write(&tmp, body).with_context(|| format!("writing {}", tmp.display()))?;
        std::fs::rename(&tmp, path)
            .with_context(|| format!("renaming temp to {}", path.display()))?;
        Ok(())
    }

    /// Find an entry by slug.
    pub fn find(&self, id: &str) -> Option<&DbEntry> {
        self.databases.iter().find(|d| d.id == id)
    }

    /// Find an entry whose `db_path` canonicalizes to the same file as the
    /// supplied path. Falls back to a literal string match if neither path
    /// can be canonicalized.
    pub fn find_by_path(&self, db_path: &str) -> Option<&DbEntry> {
        let canon_target = std::fs::canonicalize(db_path).ok();
        for entry in &self.databases {
            if entry.db_path == db_path {
                return Some(entry);
            }
            if let Some(target) = &canon_target
                && let Ok(canon_entry) = std::fs::canonicalize(&entry.db_path)
                && canon_entry == *target
            {
                return Some(entry);
            }
        }
        None
    }

    /// Add a new entry. The caller may supply a desired slug; if absent or
    /// already taken, a deterministic default is computed from the path and
    /// disambiguated with a `-N` suffix.
    pub fn add(
        &mut self,
        name: String,
        db_path: String,
        image_dirs: Vec<String>,
        desired_slug: Option<String>,
    ) -> Result<&DbEntry> {
        let slug = match desired_slug {
            Some(s) => {
                validate_slug(&s).map_err(|msg| anyhow::anyhow!(msg))?;
                self.unique_slug(s)
            }
            None => self.unique_slug(compute_default_slug(&db_path)),
        };
        self.databases.push(DbEntry {
            ts_sync: None,
            id: slug,
            name,
            db_path,
            image_dirs,
            reject_archive: None,
            remote_image_upload: None,
            export_dir: None,
            process_dir: None,
            studio_dir: None,
            autoimport: None,
            scan_rules: None,
            analyze_new_frames: self.processing_defaults.analyze_new_frames,
            pair_calibrated_copies: self.processing_defaults.pair_calibrated_copies,
            scan_calibrated_copies: self.processing_defaults.scan_calibrated_copies,
            processing_overrides: Some(ProcessingOverrides::default()),
        });
        Ok(self.databases.last().unwrap())
    }

    /// Update an existing entry. Slug rename validates the new slug.
    /// Returns whether the slug itself changed (so callers can rename cache dirs).
    pub fn update(
        &mut self,
        id: &str,
        new_name: Option<String>,
        new_slug: Option<String>,
        new_db_path: Option<String>,
        new_image_dirs: Option<Vec<String>>,
    ) -> Result<bool> {
        // Validate the requested slug change up-front (and avoid renaming to a
        // slug that collides with a different entry).
        let renamed = if let Some(slug) = &new_slug {
            validate_slug(slug).map_err(|msg| anyhow::anyhow!(msg))?;
            if slug != id {
                if self.databases.iter().any(|d| d.id == *slug) {
                    return Err(anyhow::anyhow!(
                        "slug '{}' is already used by another database",
                        slug
                    ));
                }
                if self.active_db_id.as_deref() == Some(id) {
                    self.active_db_id = Some(slug.clone());
                }
                true
            } else {
                false
            }
        } else {
            false
        };

        let entry = self
            .databases
            .iter_mut()
            .find(|d| d.id == id)
            .ok_or_else(|| anyhow::anyhow!("no database with slug '{}'", id))?;

        if let Some(slug) = new_slug {
            entry.id = slug;
        }
        if let Some(name) = new_name {
            entry.name = name;
        }
        if let Some(db_path) = new_db_path {
            entry.db_path = db_path;
        }
        if let Some(image_dirs) = new_image_dirs {
            entry.image_dirs = image_dirs;
        }
        Ok(renamed)
    }

    /// Remove an entry by slug. Returns Ok(true) if anything was removed.
    pub fn remove(&mut self, id: &str) -> Result<bool> {
        let before = self.databases.len();
        self.databases.retain(|d| d.id != id);
        if self.active_db_id.as_deref() == Some(id) {
            self.active_db_id = None;
        }
        Ok(self.databases.len() < before)
    }

    /// Return a slug not currently in use. Tries the supplied seed first,
    /// then appends `-2`, `-3`, ... as needed.
    pub fn unique_slug(&self, seed: String) -> String {
        if !self.databases.iter().any(|d| d.id == seed) {
            return seed;
        }
        for i in 2..u32::MAX {
            let candidate = format!("{}-{}", seed, i);
            if !self.databases.iter().any(|d| d.id == candidate) {
                return candidate;
            }
        }
        // Astronomically unlikely.
        format!("{}-x", seed)
    }

    fn dedup_and_validate(&mut self) -> Result<()> {
        let mut seen = std::collections::HashSet::new();
        let mut dedup = Vec::with_capacity(self.databases.len());
        for entry in self.databases.drain(..) {
            if entry.id.is_empty() || validate_slug(&entry.id).is_err() {
                tracing::warn!(
                    "Skipping config entry with invalid slug '{}' (db={})",
                    entry.id,
                    entry.db_path
                );
                continue;
            }
            if !seen.insert(entry.id.clone()) {
                tracing::warn!("Dropping duplicate config entry with slug '{}'", entry.id);
                continue;
            }
            dedup.push(entry);
        }
        self.databases = dedup;
        if let Some(active) = &self.active_db_id
            && !self.databases.iter().any(|d| d.id == *active)
        {
            self.active_db_id = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
    }

    #[test]
    fn old_missing_processing_fields_stay_explicit_and_new_entries_inherit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.json");
        std::fs::write(&path, r#"{"schema_version":2,"databases":[{"id":"old","name":"Old","db_path":"old.sqlite"}],"processing_defaults":{"analyze_new_frames":true,"pair_calibrated_copies":false,"scan_calibrated_copies":true}}"#).unwrap();
        let mut registry = DbRegistry::load_or_init(&path).unwrap();
        let old = registry.find("old").unwrap();
        assert!(!old.analyze_new_frames);
        assert!(old.pair_calibrated_copies);
        assert!(!old.scan_calibrated_copies);
        let new = registry
            .add(
                "New".into(),
                "new.sqlite".into(),
                vec![],
                Some("new".into()),
            )
            .unwrap();
        assert!(new.analyze_new_frames);
        assert!(!new.pair_calibrated_copies);
        assert!(new.scan_calibrated_copies);
        assert_eq!(new.processing_overrides(), ProcessingOverrides::default());
        registry.save(&path).unwrap();
        assert_eq!(
            DbRegistry::load_or_init(&path).unwrap().databases,
            registry.databases
        );
    }

    #[test]
    fn paired_clients_and_the_legacy_key_authenticate_independently() {
        let mut config = RemoteImageUploadConfig::default();
        config.set_token("legacy-manual-key-0123456789").unwrap();
        let laptop = config
            .add_client(
                "Laptop",
                "psfrc_laptop_credential_0123456789",
                RemoteClientKind::Plugin,
            )
            .unwrap();
        let observatory = config
            .add_client(
                "Observatory",
                "psfrc_observatory_credential_0123456789",
                RemoteClientKind::Plugin,
            )
            .unwrap();

        assert!(config.token_is_configured());
        assert!(config.token_matches("legacy-manual-key-0123456789"));
        assert!(config.token_matches("psfrc_laptop_credential_0123456789"));
        assert!(config.token_matches("psfrc_observatory_credential_0123456789"));
        assert!(!config.token_matches("psfrc_never_issued_0123456789"));
        // Each token belongs to its own credential.
        assert_eq!(
            config.token_holder("psfrc_laptop_credential_0123456789"),
            Some(laptop.as_str())
        );
        assert_eq!(
            config.token_holder("psfrc_observatory_credential_0123456789"),
            Some(observatory.as_str())
        );
        assert_eq!(
            config.token_holder("legacy-manual-key-0123456789"),
            Some(LEGACY_KEY_HOLDER)
        );
        assert_eq!(config.token_holder("psfrc_never_issued_0123456789"), None);

        // Revoking one client leaves the other and the legacy key alone.
        assert!(config.revoke_client(&laptop));
        assert!(!config.revoke_client(&laptop));
        assert!(!config.token_matches("psfrc_laptop_credential_0123456789"));
        assert!(config.token_matches("psfrc_observatory_credential_0123456789"));
        assert!(config.token_matches("legacy-manual-key-0123456789"));
    }

    #[test]
    fn each_kind_of_credential_syncs_under_its_own_grant() {
        let mut config = RemoteImageUploadConfig::default();
        config.set_token("legacy-manual-key-0123456789").unwrap();
        let plugin = config
            .add_client(
                "N.I.N.A.",
                "psfrc_plugin_credential_0123456789",
                RemoteClientKind::Plugin,
            )
            .unwrap();
        let peer = config
            .add_client(
                "home-server",
                "psfrc_peer_credential_0123456789",
                RemoteClientKind::Peer,
            )
            .unwrap();

        // Before the grants were split there was one switch for all three.
        assert!(!config.sync_allowed_for(&plugin));
        assert!(!config.sync_allowed_for(&peer));
        assert!(!config.sync_allowed_for(LEGACY_KEY_HOLDER));
        config.sync_enabled = true;
        assert!(config.sync_allowed_for(&plugin));
        assert!(config.sync_allowed_for(&peer));
        assert!(config.sync_allowed_for(LEGACY_KEY_HOLDER));

        // Once fixed, the peers' grant no longer follows the plugins'.
        config.pin_peer_sync();
        config.sync_enabled = false;
        assert!(!config.sync_allowed_for(&plugin));
        assert!(config.sync_allowed_for(&peer));
        assert!(config.sync_allowed_for(LEGACY_KEY_HOLDER));
        assert!(
            !config.sync_plugin_can_reach(),
            "the paired plugin's grant is off; the key is not its credential"
        );

        config.peer_sync_enabled = Some(false);
        config.sync_enabled = true;
        assert!(config.sync_allowed_for(&plugin));
        assert!(!config.sync_allowed_for(&peer));
        assert!(!config.sync_allowed_for(LEGACY_KEY_HOLDER));
        assert!(!config.sync_allowed_for("never-paired"));

        // With no plugin paired, the key may be an older plugin's.
        config.revoke_client(&plugin);
        config.peer_sync_enabled = Some(true);
        assert!(config.sync_plugin_can_reach());
        // A paired peer is not a Sync plugin.
        config.clear_token();
        assert!(!config.sync_plugin_can_reach());
        assert!(config.token_matches("psfrc_peer_credential_0123456789"));
        assert!(!config.token_matches("legacy-manual-key-0123456789"));
    }

    #[test]
    fn a_registry_from_before_peers_paired_reads_its_clients_as_plugins() {
        let config: RemoteImageUploadConfig = serde_json::from_value(serde_json::json!({
            "sync_enabled": true,
            "clients": [{
                "client_uuid": "c", "name": "N.I.N.A.", "paired_at": 1,
                "token_salt": "0123456789abcdef0123456789abcdef",
                "token_sha256": "0".repeat(64),
            }],
        }))
        .unwrap();
        assert_eq!(config.clients[0].kind, RemoteClientKind::Plugin);
        assert_eq!(config.peer_sync_enabled, None);
        assert!(config.peer_sync_allowed());
        // A plugin client is written as before, with no `kind`.
        let written = serde_json::to_value(&config).unwrap();
        assert!(written["clients"][0].get("kind").is_none());
        assert!(written.get("peer_sync_enabled").is_none());
    }

    #[test]
    fn clients_alone_configure_the_token_check() {
        // A catalog that was only ever paired (no manual key) still counts
        // as configured, or capabilities would hide it from its own client.
        let mut config = RemoteImageUploadConfig::default();
        config
            .add_client(
                "Only client",
                "psfrc_only_credential_0123456789",
                RemoteClientKind::Plugin,
            )
            .unwrap();
        assert!(config.token_is_configured());
        assert!(config.token_matches("psfrc_only_credential_0123456789"));
    }

    #[test]
    fn loads_empty_when_file_missing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let reg = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reg.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(reg.databases.is_empty());
    }

    #[test]
    fn migrates_v1_to_v2_preserving_data_and_writes_bak() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        // Create a dummy DB file so the migration can canonicalize its path.
        let db_path = dir.path().join("legacy.sqlite");
        std::fs::write(&db_path, b"").unwrap();
        let img_dir = dir.path().join("imgs");
        std::fs::create_dir(&img_dir).unwrap();

        let v1 = serde_json::json!({
            "database_path": db_path.to_string_lossy(),
            "image_directories": [img_dir.to_string_lossy()],
        });
        write(&path, &v1.to_string());

        let reg = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reg.schema_version, 2);
        assert_eq!(reg.databases.len(), 1);
        let entry = &reg.databases[0];
        assert!(entry.id.starts_with("db-"));
        assert_eq!(entry.db_path, db_path.to_string_lossy());
        assert_eq!(entry.image_dirs.len(), 1);
        // Active hint defaults to the migrated entry.
        assert_eq!(reg.active_db_id.as_deref(), Some(entry.id.as_str()));
        // Backup file written.
        assert!(path.with_extension("json.bak").exists());
        // Round-trip: re-read should now look like v2.
        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.databases.len(), 1);
    }

    #[test]
    fn round_trips_v2_unchanged() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut reg = DbRegistry::default();
        reg.add(
            "Imaging Rig".into(),
            "/tmp/imaging.sqlite".into(),
            vec!["/tmp/imgs".into()],
            Some("imaging-rig".into()),
        )
        .unwrap();
        reg.save(&path).unwrap();
        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.databases, reg.databases);
    }

    #[test]
    fn a_stored_catalog_layout_with_a_fixed_date_is_retired_on_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut reg = DbRegistry::default();
        reg.databases.push(DbEntry {
            ts_sync: None,
            id: "remote".into(),
            name: "Remote".into(),
            db_path: "/tmp/remote.sqlite".into(),
            image_dirs: vec!["/images".into()],
            reject_archive: None,
            remote_image_upload: Some(RemoteImageUploadConfig {
                placement: RemoteImageUploadPlacement::TargetTree,
                directory_layout: Some(RemoteImageUploadDirectoryLayout {
                    template: "ZWO ASI2600MM Pro/%TARGET%/NIGHT_2025-12-14/%FILTER%/%TYPE%".into(),
                    fallback_template: "%CAMERA%/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%".into(),
                    source: RemoteImageUploadTemplateSource::Catalog,
                    samples: 157,
                }),
                ..Default::default()
            }),
            export_dir: None,
            process_dir: None,
            studio_dir: None,
            autoimport: None,
            scan_rules: None,
            analyze_new_frames: false,
            pair_calibrated_copies: true,
            scan_calibrated_copies: false,
            processing_overrides: None,
        });
        reg.save(&path).unwrap();

        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        let layout = reloaded.databases[0]
            .remote_image_upload
            .as_ref()
            .unwrap()
            .directory_layout
            .clone()
            .unwrap();
        assert_eq!(
            layout.template,
            "%CAMERA%/%TARGET%/NIGHT_%NIGHT%/%FILTER%/%TYPE%"
        );
        assert_eq!(layout.source, RemoteImageUploadTemplateSource::Preset);
        // Persisted, so the file itself no longer carries the fixed date.
        let on_disk = std::fs::read_to_string(&path).unwrap();
        assert!(!on_disk.contains("NIGHT_2025-12-14"), "{on_disk}");

        assert!(template_carries_a_date("%TARGET%/NIGHT_2025-12-14/%TYPE%"));
        assert!(!template_carries_a_date(
            "Trip_2025-08-01/%TARGET%/%NIGHT%/%TYPE%"
        ));
        assert!(!template_carries_a_date("%TARGET%/%NIGHT%/%TYPE%"));
    }

    #[test]
    fn choices_a_newer_build_wrote_read_as_unset_and_the_registry_still_loads() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let raw = serde_json::json!({
            "schema_version": 2,
            "databases": [],
            "calibration": {
                "dark_choice": "by_gain",
                "external_masters": "fallback",
                "complete_dark_frames": 20
            },
            "stacking": { "method": { "normalization": "per_star" }, "build_new_channels": true },
            "export": { "default_layout": "by_moon_phase" },
            "storage": {
                "cache_dir": "/cache",
                "moves": [
                    { "kind": "previews", "from": "/a", "to": "/b" },
                    { "kind": "stacks", "from": "/c", "to": "/d" }
                ]
            }
        });
        std::fs::write(&path, raw.to_string()).unwrap();

        let reg = DbRegistry::load_or_init(&path).unwrap();
        let calibration = reg.calibration.unwrap();
        // The values are kept as written; the choice this build cannot read
        // resolves to the default.
        assert_eq!(
            calibration.rules.get("dark_choice"),
            Some(&serde_json::json!("by_gain"))
        );
        let book = crate::calibration::RuleBook::new(calibration.rules.clone(), Default::default());
        let rules = book.global();
        assert_eq!(rules.dark_choice, crate::calibration::DarkChoice::Complete);
        assert_eq!(
            rules.external_masters,
            crate::calibration::ExternalMasterPolicy::Fallback
        );
        assert_eq!(rules.complete_dark_frames, 20);
        let stacking = reg.stacking.unwrap();
        assert_eq!(stacking.method, None);
        assert_eq!(stacking.build_new_channels, Some(true));
        assert_eq!(reg.export.unwrap().default_layout, None);
        let storage = reg.storage.unwrap();
        assert_eq!(storage.cache_dir.as_deref(), Some("/cache"));
        assert_eq!(storage.moves.len(), 1);
        assert_eq!(storage.moves[0].to, "/d");
    }

    #[test]
    fn round_trips_calibration_settings_and_absence_stays_absent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let values = |pairs: &[(&str, serde_json::Value)]| -> crate::calibration::RuleValues {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect()
        };
        let reg = DbRegistry {
            calibration: Some(CalibrationSettings {
                rules: values(&[
                    ("rotation_tolerance_deg", serde_json::json!(3.5)),
                    ("external_masters", serde_json::json!("fallback")),
                    ("dark_reach_days", serde_json::json!(90.0)),
                    ("complete_dark_frames", serde_json::json!(20)),
                    ("dark_choice", serde_json::json!("nearest")),
                    ("flat_max_age_days", serde_json::json!(0.0)),
                    ("check_no_flat", serde_json::json!("advisory")),
                ]),
                flat_star_masking: Some(true),
                exclude_uncalibrated: Some(true),
                rigs: BTreeMap::from([(
                    "5a1e0000-0000-5000-8000-000000000001".to_string(),
                    RigCalibrationSettings {
                        name: Some("SpaceCat61 · ASI2600MM Pro".into()),
                        rules: values(&[(
                            "grade_flat_illumination",
                            serde_json::json!({"suspect": 0.05, "poor": 0.1}),
                        )]),
                    },
                )]),
                overscan: BTreeMap::from([(
                    "5a1e0000-0000-5000-8000-000000000002".to_string(),
                    crate::calibration::overscan::RigOverscan {
                        name: Some("RASA · QHY600M".into()),
                        camera: Some("QHY600M".into()),
                        width: 9600,
                        height: 6422,
                        binning_x: 1,
                        binning_y: 1,
                        image: crate::calibration::overscan::SensorRegion {
                            x: 24,
                            y: 0,
                            width: 9576,
                            height: 6388,
                        },
                        bias: vec![crate::calibration::overscan::SensorRegion {
                            x: 0,
                            y: 0,
                            width: 20,
                            height: 6388,
                        }],
                        level: crate::calibration::overscan::OverscanLevel::Row,
                        hide_in_viewer: true,
                    },
                )]),
            }),
            ..Default::default()
        };
        reg.save(&path).unwrap();

        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.calibration, reg.calibration);
        let serialized = std::fs::read_to_string(&path).unwrap();
        assert!(serialized.contains("\"calibration\""));
        assert!(serialized.contains("rotation_tolerance_deg"));
        assert!(serialized.contains("\"external_masters\": \"fallback\""));
        assert!(serialized.contains("\"flat_star_masking\": true"));
        assert!(serialized.contains("\"rigs\""));

        // The keys an older build reads stay where it reads them.
        #[derive(Deserialize)]
        struct OlderCalibration {
            rotation_tolerance_deg: Option<f64>,
            dark_reach_days: Option<f64>,
            complete_dark_frames: Option<usize>,
            flat_max_age_days: Option<f64>,
            flat_star_masking: Option<bool>,
        }
        let raw: serde_json::Value = serde_json::from_str(&serialized).unwrap();
        let older: OlderCalibration = serde_json::from_value(raw["calibration"].clone()).unwrap();
        assert_eq!(older.rotation_tolerance_deg, Some(3.5));
        assert_eq!(older.dark_reach_days, Some(90.0));
        assert_eq!(older.complete_dark_frames, Some(20));
        assert_eq!(older.flat_max_age_days, Some(0.0));
        assert_eq!(older.flat_star_masking, Some(true));

        // A registry that never configured it keeps a clean file: additive
        // within v2, and an older build reading this file sees nothing new.
        let bare = DbRegistry::default();
        bare.save(&path).unwrap();
        let serialized = std::fs::read_to_string(&path).unwrap();
        assert!(!serialized.contains("calibration"));
    }

    #[test]
    fn legacy_calibration_settings_leave_flat_star_masking_disabled() {
        let settings: CalibrationSettings =
            serde_json::from_str(r#"{"rotation_tolerance_deg":3.5,"external_masters":"fallback"}"#)
                .unwrap();
        assert_eq!(settings.flat_star_masking, None);
        assert_eq!(
            settings.rules.get("rotation_tolerance_deg"),
            Some(&serde_json::json!(3.5))
        );
        assert!(settings.rigs.is_empty());
    }

    #[test]
    fn round_trips_export_settings_and_absence_stays_absent() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let reg = DbRegistry {
            export: Some(ExportSettings {
                default_layout: Some(crate::commands::export::ExportLayout::Wbpp),
                wbpp: None,
            }),
            ..Default::default()
        };
        reg.save(&path).unwrap();

        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.export, reg.export);
        let serialized = std::fs::read_to_string(&path).unwrap();
        assert!(serialized.contains("\"export\""));
        assert!(serialized.contains("wbpp"));

        let bare = DbRegistry::default();
        bare.save(&path).unwrap();
        let serialized = std::fs::read_to_string(&path).unwrap();
        assert!(!serialized.contains("\"export\""));
    }

    #[test]
    fn round_trips_process_global_astrometry_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let reg = DbRegistry {
            astrometry: Some(crate::astrometry::AstrometryConfig {
                data_dir: Some("/catalogs/seiza".to_string()),
                objects: None,
                stars: Some("stars-lite-tycho2.bin".to_string()),
                satellite_elements: Some("active-satellites.json".to_string()),
                ..Default::default()
            }),
            ..Default::default()
        };
        reg.save(&path).unwrap();

        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.astrometry, reg.astrometry);
        let serialized = std::fs::read_to_string(path).unwrap();
        assert!(serialized.contains("\"astrometry\""));
        assert!(serialized.contains("stars-lite-tycho2.bin"));
        assert!(serialized.contains("active-satellites.json"));
    }

    #[test]
    fn loads_v2_config_without_reject_archive_block() {
        // Configs written before A2 don't have the `reject_archive` key.
        // Older configs must keep loading; the field defaults to None.
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let body = serde_json::json!({
            "schema_version": 2,
            "databases": [
                {"id": "a", "name": "A", "db_path": "/tmp/a.sqlite", "image_dirs": []}
            ],
        });
        write(&path, &body.to_string());
        let reg = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reg.databases.len(), 1);
        assert!(reg.databases[0].reject_archive.is_none());
    }

    #[test]
    fn round_trips_reject_archive_overrides() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut reg = DbRegistry::default();
        reg.add(
            "Imaging Rig".into(),
            "/tmp/imaging.sqlite".into(),
            vec!["/tmp/imgs".into()],
            Some("imaging-rig".into()),
        )
        .unwrap();
        reg.databases[0].reject_archive = Some(RejectArchiveOverrides {
            segment_name: Some("BAD".into()),
            depth: Some(2),
            sidecar_exts: Some(vec![".wcs".into(), ".json".into()]),
        });
        reg.save(&path).unwrap();
        let reloaded = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reloaded.databases, reg.databases);

        // The serialized JSON should NOT include the block when it's None,
        // so older psf-guards skip it cleanly (forward-compat sanity).
        let mut bare = DbRegistry::default();
        bare.add("X".into(), "/tmp/x.sqlite".into(), vec![], Some("x".into()))
            .unwrap();
        let json = serde_json::to_string(&bare).unwrap();
        assert!(
            !json.contains("reject_archive"),
            "default config should not write the key: {json}"
        );
    }

    #[test]
    fn remote_upload_round_trip_stores_only_a_token_digest() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let images = dir.path().join("images");
        std::fs::create_dir(&images).unwrap();
        let token = "a-long-random-upload-token-123456";
        let mut config = RemoteImageUploadConfig {
            enabled: true,
            image_dir: images.to_string_lossy().into_owned(),
            placement: RemoteImageUploadPlacement::TargetTree,
            ..Default::default()
        };
        config.set_token(token).unwrap();
        assert!(config.token_matches(token));
        assert!(!config.token_matches("a-different-long-upload-token"));
        assert_eq!(
            config
                .validated_image_dir(&[images.to_string_lossy().into_owned()])
                .unwrap(),
            dunce::canonicalize(&images).unwrap()
        );
        // The folder needs no Sync key: a Director pairing uploads too.
        let keyless = RemoteImageUploadConfig {
            enabled: true,
            image_dir: images.to_string_lossy().into_owned(),
            ..Default::default()
        };
        assert!(keyless
            .validated_image_dir(&[images.to_string_lossy().into_owned()])
            .is_ok());

        let mut registry = DbRegistry::default();
        registry
            .add(
                "Remote".into(),
                "/tmp/remote.sqlite".into(),
                vec![images.to_string_lossy().into_owned()],
                Some("remote".into()),
            )
            .unwrap();
        registry.databases[0].remote_image_upload = Some(config);
        registry.save(&path).unwrap();

        let serialized = std::fs::read_to_string(&path).unwrap();
        assert!(!serialized.contains(token));
        assert!(serialized.contains("token_sha256"));
        let loaded = DbRegistry::load_or_init(&path).unwrap();
        assert!(loaded.databases[0]
            .remote_image_upload
            .as_ref()
            .unwrap()
            .token_matches(token));
        assert_eq!(
            loaded.databases[0]
                .remote_image_upload
                .as_ref()
                .unwrap()
                .placement,
            RemoteImageUploadPlacement::TargetTree
        );
    }

    #[test]
    fn remote_upload_without_placement_keeps_the_flat_compatibility_layout() {
        let config: RemoteImageUploadConfig = serde_json::from_value(serde_json::json!({
            "enabled": false,
            "image_dir": ""
        }))
        .unwrap();
        assert_eq!(config.placement, RemoteImageUploadPlacement::Flat);
    }

    #[test]
    fn unique_slug_disambiguates_on_collision() {
        let mut reg = DbRegistry::default();
        reg.add(
            "A".into(),
            "/tmp/a.sqlite".into(),
            vec![],
            Some("imaging-rig".into()),
        )
        .unwrap();
        let id2 = reg.unique_slug("imaging-rig".into());
        assert_eq!(id2, "imaging-rig-2");
    }

    #[test]
    fn update_renames_slug_and_rejects_collisions() {
        let mut reg = DbRegistry::default();
        reg.add("A".into(), "/tmp/a.sqlite".into(), vec![], Some("a".into()))
            .unwrap();
        reg.add("B".into(), "/tmp/b.sqlite".into(), vec![], Some("b".into()))
            .unwrap();
        // Rename b -> c
        let renamed = reg.update("b", None, Some("c".into()), None, None).unwrap();
        assert!(renamed);
        assert!(reg.find("c").is_some());
        assert!(reg.find("b").is_none());
        // Collision: c -> a should fail
        assert!(reg.update("c", None, Some("a".into()), None, None).is_err());
    }

    #[test]
    fn remove_clears_active_hint() {
        let mut reg = DbRegistry::default();
        reg.add("A".into(), "/tmp/a.sqlite".into(), vec![], Some("a".into()))
            .unwrap();
        reg.active_db_id = Some("a".into());
        assert!(reg.remove("a").unwrap());
        assert!(reg.active_db_id.is_none());
    }

    #[test]
    fn star_detection_a_later_release_wrote_never_costs_the_databases() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let database = serde_json::json!(
            {"id": "askar", "name": "Askar", "db_path": "/data/askar.sqlite", "image_dirs": []}
        );
        // A field this build does not know: kept out, the rest read.
        let unknown_field = serde_json::json!({
            "schema_version": 2,
            "databases": [database.clone()],
            "star_detection": {
                "default": {"detector": "nina", "sensitivity": "normal", "future_knob": 3},
                "profiles": {
                    "46d7a6e3-3ae8-48a9-8d29-598e3647f131": {
                        "records": [{
                            "id": "r1",
                            "source": "import",
                            "received_at": "2026-11-02T00:00:00Z",
                            "hocus_focus_version": "v4",
                            "settings": {"star_detector": "hocus_focus", "new_setting": true},
                        }],
                    },
                },
            },
        });
        write(&path, &unknown_field.to_string());
        let reg = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reg.databases.len(), 1);
        let star_detection = reg.star_detection.unwrap();
        assert_eq!(
            star_detection.default.detector,
            crate::star_detection::DetectorChoice::Nina
        );
        assert_eq!(star_detection.profiles.len(), 1);

        // A value this build cannot read: the block reads as unset, the
        // databases stay.
        for star_detection in [
            serde_json::json!({"default": {"sensitivity": "extreme"}}),
            serde_json::json!({"default": {"detector": "sextractor"}}),
            serde_json::json!({"profiles": {"p": {"records": [{"source": "plugin:mobile"}]}}}),
            serde_json::json!("not an object"),
        ] {
            let raw = serde_json::json!({
                "schema_version": 2,
                "databases": [database.clone()],
                "star_detection": star_detection,
            });
            write(&path, &raw.to_string());
            let reg = DbRegistry::load_or_init(&path).unwrap();
            assert_eq!(reg.databases.len(), 1, "{star_detection}");
            assert_eq!(reg.databases[0].id, "askar");
            assert!(reg.star_detection.is_none(), "{star_detection}");
        }
    }

    #[test]
    fn dedup_drops_duplicate_slugs_on_load() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.json");
        let body = serde_json::json!({
            "schema_version": 2,
            "databases": [
                {"id": "a", "name": "A", "db_path": "/tmp/a.sqlite", "image_dirs": []},
                {"id": "a", "name": "A2", "db_path": "/tmp/a2.sqlite", "image_dirs": []},
            ],
        });
        write(&path, &body.to_string());
        let reg = DbRegistry::load_or_init(&path).unwrap();
        assert_eq!(reg.databases.len(), 1);
        assert_eq!(reg.databases[0].name, "A");
    }
}
