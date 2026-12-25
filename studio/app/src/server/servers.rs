//! The PSF Guard servers Studio is connected to, and how it talks to them.
//!
//! Studio keeps a list of servers in its settings folder: each server's
//! address, the account it connected as, and whether that account may save
//! documents. The list holds no secrets. A server with sign-in gives Studio a
//! token. Studio keeps one token per address in the OS credential store.
//!
//! Every call here blocks, so Studio makes them on threads of their own.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The service name for Studio's saved tokens.
#[cfg(any(target_os = "macos", windows))]
const KEYCHAIN_SERVICE: &str = "PSF Studio";
/// How long a request for JSON may take before Studio gives up on it.
const REQUEST_SECONDS: u64 = 30;
/// How long a file transfer may take to connect, and how long it may wait
/// for the server to read or send its next bytes. A transfer has no limit
/// on its whole length, since an export may be several gigabytes.
const TRANSFER_CONNECT_SECONDS: u64 = 30;
const TRANSFER_STALL_SECONDS: u64 = 120;

/// A server Studio connected to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ServerRecord {
    /// The server's origin: scheme, host and port, with no path.
    pub address: String,
    /// Whether the server signs people in. A server without sign-in needs
    /// no token.
    pub signs_in: bool,
    /// The account Studio connected as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Whether that account may save documents to the server.
    #[serde(default)]
    pub saves_documents: bool,
    /// When the token expires, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// The list of servers, as Studio keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerList {
    #[serde(default)]
    pub servers: Vec<ServerRecord>,
}

/// Studio's settings folder.
pub fn settings_folder() -> PathBuf {
    std::env::var_os("PSF_STUDIO_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("psf-studio")
        })
}

impl ServerList {
    pub fn path() -> PathBuf {
        settings_folder().join("servers.json")
    }

    /// The list in `path`; an empty list when there is none or it cannot be
    /// read.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Writes the list beside `path` and renames it over, so a crash never
    /// leaves half a list.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        let temporary = path.with_extension("json.saving");
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, path))
            .map_err(|error| error.to_string())
    }

    pub fn find(&self, address: &str) -> Option<&ServerRecord> {
        self.servers.iter().find(|server| server.address == address)
    }

    /// Adds a server, or replaces the one at its address.
    pub fn keep(&mut self, record: ServerRecord) {
        match self
            .servers
            .iter_mut()
            .find(|server| server.address == record.address)
        {
            Some(known) => *known = record,
            None => self.servers.push(record),
        }
    }

    pub fn remove(&mut self, address: &str) {
        self.servers.retain(|server| server.address != address);
    }
}

/// A server's address as a person typed it, as an origin: `localhost:3000`
/// reads `http://localhost:3000`, `guard.example.com` reads
/// `https://guard.example.com`. A path is dropped.
pub fn normal_address(text: &str) -> Result<String, String> {
    let text = text.trim();
    // Slashes after the scheme's are dropped, not those of `http://`.
    let text = match text.split_once("://") {
        Some((scheme, rest)) if !rest.is_empty() => {
            &text[..scheme.len() + 3 + rest.trim_end_matches('/').len()]
        }
        Some(_) => text,
        None => text.trim_end_matches('/'),
    };
    if text.is_empty() {
        return Err("Enter the server's address, such as http://localhost:3000".to_string());
    }
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => {
            let host = text.split(['/', ':']).next().unwrap_or_default();
            let local = host == "localhost"
                || host.ends_with(".local")
                || host.parse::<std::net::IpAddr>().is_ok();
            (if local { "http" } else { "https" }.to_string(), text)
        }
    };
    if scheme != "http" && scheme != "https" {
        return Err(format!("PSF Guard servers use http or https, not {scheme}"));
    }
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return Err("The address has no server name".to_string());
    }
    Ok(format!("{scheme}://{}", authority.to_ascii_lowercase()))
}

/// Whether a token to this address travels unencrypted over the network:
/// plain HTTP to another computer.
pub fn sends_in_the_clear(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("http://") else {
        return false;
    };
    let host = rest.rsplit_once(':').map_or(rest, |(host, _)| host);
    !(host == "localhost" || host == "127.0.0.1" || host == "[::1]")
}

/// Whether a server's address is this computer's own: `localhost`,
/// `127.0.0.1` or `[::1]`, with any port.
pub fn on_this_computer(address: &str) -> bool {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = match rest.rsplit_once(':') {
        Some((host, port))
            if !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            host
        }
        _ => rest,
    };
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// This computer's name, for the label of the token a server mints.
#[cfg(target_os = "macos")]
pub fn computer_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "a Mac".to_string())
}

#[cfg(windows)]
pub fn computer_name() -> String {
    std::env::var("COMPUTERNAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "a Windows PC".into())
}

#[cfg(target_os = "linux")]
pub fn computer_name() -> String {
    // The kernel's name for the computer, which every Linux system has;
    // not every distribution writes /etc/hostname.
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
        .ok()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "a Linux computer".into())
}

/// This computer's name, read once and sent with each save.
pub fn this_computer() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(computer_name)
}

/// The token Studio keeps for a server, if any.
pub fn kept_token(address: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, address)
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
    }
    #[cfg(windows)]
    {
        windows_credentials::read(address)
    }
    #[cfg(target_os = "linux")]
    {
        linux_tokens::read(address)
    }
}

/// Saves a server token in the OS credential store.
pub fn keep_token(address: &str, token: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            address,
            token.as_bytes(),
        )
        .map_err(|error| format!("The token could not be kept in the Keychain: {error}"))
    }
    #[cfg(windows)]
    {
        windows_credentials::write(address, token).map_err(|error| {
            format!("Could not save the token in Windows Credential Manager: {error}")
        })
    }
    #[cfg(target_os = "linux")]
    {
        linux_tokens::write(address, token)
            .map_err(|error| format!("The token could not be kept: {error}"))
    }
}

/// Removes a server token from the OS credential store, if present.
pub fn forget_token(address: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, address);
    }
    #[cfg(windows)]
    windows_credentials::delete(address);
    #[cfg(target_os = "linux")]
    linux_tokens::delete(address);
}

/// Server tokens on Linux, in `tokens.json` in Studio's settings folder,
/// which only this user can read: there is no credential store every
/// Linux desktop has.
#[cfg(target_os = "linux")]
mod linux_tokens {
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    fn path() -> PathBuf {
        super::settings_folder().join("tokens.json")
    }

    fn all(path: &Path) -> BTreeMap<String, String> {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(path: &Path, tokens: &BTreeMap<String, String>) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // One partial file for each process, so two Studios saving at once
        // each write a whole file.
        let partial = path.with_extension(format!("json.{}.partial", std::process::id()));
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&partial)?;
        file.write_all(serde_json::to_string_pretty(tokens)?.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&partial, path)
    }

    fn read_in(path: &Path, address: &str) -> Option<String> {
        all(path).remove(address)
    }

    fn write_in(path: &Path, address: &str, token: &str) -> std::io::Result<()> {
        let mut tokens = all(path);
        tokens.insert(address.to_string(), token.to_string());
        save(path, &tokens)
    }

    fn delete_in(path: &Path, address: &str) {
        let mut tokens = all(path);
        if tokens.remove(address).is_some() {
            let _ = save(path, &tokens);
        }
    }

    pub fn read(address: &str) -> Option<String> {
        read_in(&path(), address)
    }

    pub fn write(address: &str, token: &str) -> std::io::Result<()> {
        write_in(&path(), address, token)
    }

    pub fn delete(address: &str) {
        delete_in(&path(), address)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::fs::PermissionsExt;

        #[test]
        fn tokens_are_kept_for_this_user_alone_and_forgotten() {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("settings/tokens.json");
            assert_eq!(read_in(&path, "http://a"), None);
            write_in(&path, "http://a", "one").unwrap();
            write_in(&path, "http://b", "two").unwrap();
            assert_eq!(read_in(&path, "http://a").as_deref(), Some("one"));
            assert_eq!(read_in(&path, "http://b").as_deref(), Some("two"));
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
            delete_in(&path, "http://a");
            assert_eq!(read_in(&path, "http://a"), None);
            assert_eq!(read_in(&path, "http://b").as_deref(), Some("two"));
            // No partial file is left behind.
            let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(names, ["tokens.json"]);
        }
    }
}

#[cfg(windows)]
mod windows_credentials {
    use super::KEYCHAIN_SERVICE;
    use std::{io, ptr};
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE,
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    fn target(address: &str) -> Vec<u16> {
        format!("{KEYCHAIN_SERVICE}/{address}")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    pub(super) fn read(address: &str) -> Option<String> {
        let target = target(address);
        let mut credential = ptr::null_mut();
        // SAFETY: the target is NUL-terminated and the result is copied before CredFree.
        unsafe {
            if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) == 0 {
                return None;
            }
            let entry = &*credential;
            let token = if entry.CredentialBlobSize == 0 {
                None
            } else {
                let bytes = std::slice::from_raw_parts(
                    entry.CredentialBlob,
                    entry.CredentialBlobSize as usize,
                );
                std::str::from_utf8(bytes).ok().map(str::to_owned)
            };
            CredFree(credential.cast());
            token
        }
    }

    pub(super) fn write(address: &str, token: &str) -> io::Result<()> {
        let mut target = target(address);
        if token.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "token is too long",
            ));
        }
        let mut bytes = token.as_bytes().to_vec();
        let entry = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            CredentialBlobSize: bytes.len() as u32,
            CredentialBlob: bytes.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: the target and the blob remain alive for the call, and the blob size matches.
        if unsafe { CredWriteW(&entry, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn delete(address: &str) {
        let target = target(address);
        // SAFETY: the target is a live NUL-terminated string.
        unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn credential_target_is_scoped_to_studio_and_server() {
            let key = target("https://localhost:7211");
            assert_eq!(key.last(), Some(&0));
            assert_eq!(
                String::from_utf16(&key[..key.len() - 1]).unwrap(),
                "PSF Studio/https://localhost:7211"
            );
        }

        #[test]
        #[ignore = "requires the Windows user credential vault"]
        fn token_round_trips_through_windows_credential_manager() {
            struct TemporaryCredential(String);
            impl Drop for TemporaryCredential {
                fn drop(&mut self) {
                    delete(&self.0);
                }
            }

            let key = TemporaryCredential(format!("https://{}.localhost", uuid::Uuid::new_v4()));
            write(&key.0, "test-token").unwrap();
            assert_eq!(read(&key.0).as_deref(), Some("test-token"));
            delete(&key.0);
            assert!(read(&key.0).is_none());
        }
    }
}

/// Why a request to a server did not succeed.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// The server did not answer.
    Unreachable(String),
    /// The token was revoked or has expired, or a token is needed: 401.
    SignedOut,
    /// The account may not do this: 403, with the server's reason.
    Refused(String),
    /// Anything else, with the server's reason.
    Failed(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(reason) => write!(formatter, "The server did not answer: {reason}"),
            Self::SignedOut => formatter.write_str("Studio is signed out of this server"),
            Self::Refused(reason) | Self::Failed(reason) => formatter.write_str(reason),
        }
    }
}

/// A connection to one server, with its token when it signs people in.
#[derive(Clone)]
pub struct Client {
    /// For requests that send and read JSON: each has `REQUEST_SECONDS`.
    agent: ureq::Agent,
    /// For files and documents, which may be large: see
    /// `TRANSFER_STALL_SECONDS`.
    transfer: ureq::Agent,
    pub address: String,
    token: Option<String>,
}

/// How long a client's requests may take.
#[derive(Clone, Copy, Debug)]
struct Limits {
    request: Duration,
    connect: Duration,
    stall: Duration,
}

impl Limits {
    const NORMAL: Self = Self {
        request: Duration::from_secs(REQUEST_SECONDS),
        connect: Duration::from_secs(TRANSFER_CONNECT_SECONDS),
        stall: Duration::from_secs(TRANSFER_STALL_SECONDS),
    };
}

/// What `/api/auth/status` answers.
#[derive(Clone, Debug, Deserialize)]
pub struct AuthStatus {
    pub authentication_required: bool,
}

/// A connect waiting for a person to approve its code.
#[derive(Clone, Debug, Deserialize)]
pub struct ConnectStarted {
    pub connect_id: String,
    pub user_code: String,
    /// The approval page, from the server's root.
    pub approve_path: String,
    pub poll_seconds: u64,
}

/// What trading a connect id or a ticket answers.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct TokenAnswer {
    /// `waiting`, `denied`, `expired` or `approved`.
    pub status: String,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub saves_documents: Option<bool>,
    #[serde(default)]
    pub expires_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Database {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Project {
    pub id: i32,
    pub display_name: String,
    #[serde(default)]
    pub latest_image_date: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Target {
    pub id: i32,
    pub name: String,
    #[serde(default)]
    pub accepted_count: i32,
}

/// The database id a server keeps its fused projects' stacks and pictures
/// under. Its projects and targets are read from the fused projects' own
/// list, since no database has them.
const FUSED_PROJECTS: &str = "fusion";

/// A project fused from several databases, as the server lists it.
#[derive(Clone, Debug, Deserialize)]
struct FusedProject {
    number: i32,
    name: String,
    targets: Vec<FusedTarget>,
}

#[derive(Clone, Debug, Deserialize)]
struct FusedTarget {
    number: i32,
    name: String,
}

/// One channel stack of a target, as the color stack list gives it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ChannelStack {
    pub filter_name: String,
    #[serde(default)]
    pub accepted_frames: usize,
    #[serde(default)]
    pub total_exposure_seconds: Option<f64>,
    #[serde(default)]
    pub job_id: String,
    #[serde(default)]
    pub group_index: usize,
    #[serde(default)]
    pub artifact_revision: String,
    /// The frame the stack was registered to.
    #[serde(default)]
    pub reference_image_id: Option<i32>,
    /// WBPP made the stack; PSF Guard read it in.
    #[serde(default)]
    pub wbpp: bool,
    #[serde(default)]
    pub sky_orientation: Option<SkyOrientation>,
}

/// The size a stack is drawn at.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct SkyOrientation {
    pub output_width: usize,
    pub output_height: usize,
}

/// A stack a document was made from, as its record keeps it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StackFingerprint {
    pub filter_name: String,
    pub job_id: String,
    pub group_index: usize,
    pub artifact_revision: String,
    #[serde(default)]
    pub reference_image_id: Option<i32>,
    #[serde(default)]
    pub width: Option<usize>,
    #[serde(default)]
    pub height: Option<usize>,
}

/// How a target's stacks now differ from those a document was made from.
#[derive(Clone, Debug, PartialEq)]
pub enum StacksChanged {
    /// The same stacks, or the document records none.
    No,
    /// Built again, registered to the same frame at the same size: masks,
    /// heals and the crop still fall where they did.
    Rebuilt,
    /// Registered to another frame, or another size.
    Reframed,
}

/// Compares the stacks a document was made from with a target's stacks now.
/// A size or a frame that either side does not know is taken as the same,
/// and so is a side with no stacks: there is nothing to compare.
pub fn stacks_changed(recorded: &[StackFingerprint], now: &[ChannelStack]) -> StacksChanged {
    if recorded.is_empty() || now.is_empty() {
        return StacksChanged::No;
    }
    let same = |old: &StackFingerprint, new: &ChannelStack| {
        old.job_id == new.job_id
            && old.group_index == new.group_index
            && old.artifact_revision == new.artifact_revision
    };
    // The same when every stack the document was made from is still
    // current and the target has no stack of a filter the document has
    // none of. A target may list several stacks of one filter, of which
    // the document was made from one.
    if recorded
        .iter()
        .all(|old| now.iter().any(|new| same(old, new)))
        && now.iter().all(|new| {
            recorded
                .iter()
                .any(|old| old.filter_name == new.filter_name)
        })
    {
        return StacksChanged::No;
    }
    let differs =
        |old: Option<usize>, new: Option<usize>| matches!((old, new), (Some(a), Some(b)) if a != b);
    let reframed =
        recorded.iter().any(|old| {
            now.iter().any(|new| {
            matches!((old.reference_image_id, new.reference_image_id), (Some(a), Some(b)) if a != b)
                || differs(old.width, new.sky_orientation.as_ref().map(|sky| sky.output_width))
                || differs(old.height, new.sky_orientation.as_ref().map(|sky| sky.output_height))
        })
        });
    if reframed {
        StacksChanged::Reframed
    } else {
        StacksChanged::Rebuilt
    }
}

/// A target with its channel stacks.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StackedTarget {
    pub target_id: i32,
    #[serde(default)]
    pub target_name: String,
    #[serde(default)]
    pub source_candidates: Vec<ChannelStack>,
    /// The target's stacks made on a comet, which the server lists apart.
    #[serde(default)]
    pub comet_candidates: Vec<ChannelStack>,
}

impl Client {
    pub fn new(address: &str, token: Option<String>) -> Self {
        Self::with_limits(address, token, Limits::NORMAL)
    }

    fn with_limits(address: &str, token: Option<String>, limits: Limits) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(limits.request))
            .http_status_as_error(false)
            .build()
            .into();
        let transfer = ureq::Agent::config_builder()
            .timeout_resolve(Some(limits.connect))
            .timeout_connect(Some(limits.connect))
            .timeout_per_read(Some(limits.stall))
            .timeout_per_write(Some(limits.stall))
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            transfer,
            address: address.to_string(),
            token,
        }
    }

    /// The token the client sends, if any.
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// The `data` of a reply, or why there is none.
    fn answer<T: DeserializeOwned>(
        response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<T, Failure> {
        let mut response = response.map_err(|error| Failure::Unreachable(error.to_string()))?;
        let status = response.status().as_u16();
        let body: Value = response.body_mut().read_json().unwrap_or(Value::Null);
        let reason = || {
            body["error"]
                .as_str()
                .map_or_else(|| format!("The server answered {status}"), str::to_string)
        };
        match status {
            200..=299 => serde_json::from_value(body["data"].clone()).map_err(|error| {
                Failure::Failed(format!("The server's reply was not understood: {error}"))
            }),
            401 => Err(Failure::SignedOut),
            403 => Err(Failure::Refused(reason())),
            _ => Err(Failure::Failed(reason())),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api{path}", self.address)
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Failure> {
        let mut request = self.agent.get(self.url(path));
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        Self::answer(request.call())
    }

    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T, Failure> {
        let mut request = self.agent.post(self.url(path));
        if let Some(token) = &self.token {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        Self::answer(request.send_json(body))
    }

    pub fn auth_status(&self) -> Result<AuthStatus, Failure> {
        self.get("/auth/status")
    }

    pub fn start_connect(&self, client_name: &str) -> Result<ConnectStarted, Failure> {
        self.post(
            "/auth/studio/connect",
            json!({ "client_name": client_name }),
        )
    }

    pub fn trade_connect(&self, connect_id: &str) -> Result<TokenAnswer, Failure> {
        self.post("/auth/studio/token", json!({ "connect_id": connect_id }))
    }

    pub fn trade_ticket(&self, ticket: &str, client_name: &str) -> Result<TokenAnswer, Failure> {
        self.post(
            "/auth/studio/token",
            json!({ "ticket": ticket, "client_name": client_name }),
        )
    }

    /// Revokes this client's own token.
    pub fn disconnect(&self) -> Result<(), Failure> {
        self.post::<Value>("/auth/studio/disconnect", Value::Null)
            .map(|_| ())
    }

    /// The server's databases, and after them its fused projects when it
    /// has any. A server without fused projects, or one too old for them,
    /// lists its databases only.
    pub fn databases(&self) -> Result<Vec<Database>, Failure> {
        let mut databases: Vec<Database> = self.get("/databases")?;
        if self.fused_projects().is_ok_and(|fused| !fused.is_empty()) {
            databases.push(Database {
                id: FUSED_PROJECTS.to_string(),
                name: "Fused projects".to_string(),
            });
        }
        Ok(databases)
    }

    fn fused_projects(&self) -> Result<Vec<FusedProject>, Failure> {
        #[derive(Deserialize)]
        struct Summary {
            project: FusedProject,
        }
        Ok(self
            .get::<Vec<Summary>>("/fusion/projects")?
            .into_iter()
            .map(|summary| summary.project)
            .collect())
    }

    pub fn projects(&self, database: &str) -> Result<Vec<Project>, Failure> {
        if database == FUSED_PROJECTS {
            return Ok(self
                .fused_projects()?
                .into_iter()
                .map(|project| Project {
                    id: project.number,
                    display_name: project.name,
                    latest_image_date: None,
                })
                .collect());
        }
        self.get(&format!("/db/{}/projects", path_part(database)))
    }

    pub fn targets(&self, database: &str, project: i32) -> Result<Vec<Target>, Failure> {
        if database == FUSED_PROJECTS {
            return Ok(self
                .fused_projects()?
                .into_iter()
                .find(|fused| fused.number == project)
                .map(|fused| fused.targets)
                .unwrap_or_default()
                .into_iter()
                .map(|target| Target {
                    id: target.number,
                    name: target.name,
                    accepted_count: 0,
                })
                .collect());
        }
        self.get(&format!(
            "/db/{}/projects/{project}/targets",
            path_part(database)
        ))
    }

    /// A project's targets that have channel stacks, with those stacks.
    pub fn stacked_targets(
        &self,
        database: &str,
        project: i32,
    ) -> Result<Vec<StackedTarget>, Failure> {
        #[derive(Deserialize)]
        struct Catalog {
            #[serde(default)]
            targets: Vec<StackedTarget>,
        }
        self.get::<Catalog>(&format!(
            "/db/{}/projects/{project}/stack-previews/color",
            path_part(database)
        ))
        .map(|catalog| catalog.targets)
    }
}

/// One file of a channel stack on a server: the database, the build job
/// and its group, the file's kind, and the stack's revision.
#[derive(Clone, Copy)]
pub struct StackFile<'a> {
    pub database: &'a str,
    pub job: &'a str,
    pub group: u64,
    pub file: &'a str,
    pub revision: &'a str,
}

impl Client {
    /// A project's list of color stacks as the server sends it: each
    /// target with its current channel stacks.
    pub fn color_stacks(&self, database: &str, project: i32) -> Result<Value, Failure> {
        self.get(&format!(
            "/db/{}/projects/{project}/stack-previews/color",
            path_part(database)
        ))
    }

    /// A channel stack's coverage and rejection maps. `None` when the
    /// server keeps none for the stack: it was built before the server
    /// kept them.
    pub fn stack_maps(
        &self,
        database: &str,
        job: &str,
        group: u64,
    ) -> Result<Option<psf_stacking::stacking::maps::StackMaps>, Failure> {
        #[derive(serde::Deserialize)]
        struct Answer {
            maps: Option<psf_stacking::stacking::maps::StackMaps>,
        }
        let answer: Answer = self.get(&format!(
            "/db/{}/stack-previews/{}/{group}/maps",
            path_part(database),
            path_part(job)
        ))?;
        Ok(answer.maps)
    }

    /// Downloads one file of a channel stack to `path`, through a
    /// temporary file beside it: the stack file's `file` is `fits` for the
    /// stack or `clipped` for its clipping map. `progress` is given the bytes
    /// written and the file's size when the server says it, and answers
    /// whether to go on. Returns the bytes written, or `None` when the
    /// server has no such file.
    pub fn download_stack_file(
        &self,
        stack: StackFile<'_>,
        path: &Path,
        progress: &dyn Fn(u64, Option<u64>) -> bool,
    ) -> Result<Option<u64>, Failure> {
        let StackFile {
            database,
            job,
            group,
            file,
            revision,
        } = stack;
        use std::io::{Read, Write};
        let url = self.url(&format!(
            "/db/{}/stack-previews/{}/{group}/{}?v={}",
            path_part(database),
            path_part(job),
            path_part(file),
            path_part(revision)
        ));
        let mut response = self
            .with_token(self.transfer.get(url))
            .call()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(Failure::SignedOut),
            404 => return Ok(None),
            status => {
                return Err(Failure::Failed(format!(
                    "The server answered {status} for a stack"
                )))
            }
        }
        let total = response
            .headers()
            .get("content-length")
            .and_then(|length| length.to_str().ok())
            .and_then(|length| length.parse::<u64>().ok());
        let temporary = path.with_extension("downloading");
        let written = (|| -> std::io::Result<Option<u64>> {
            let mut output = std::fs::File::create(&temporary)?;
            let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
            let mut buffer = vec![0_u8; 1 << 20];
            let mut bytes = 0_u64;
            loop {
                let read = reader.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                output.write_all(&buffer[..read])?;
                bytes += read as u64;
                if !progress(bytes, total) {
                    return Ok(None);
                }
            }
            output.sync_all()?;
            std::fs::rename(&temporary, path)?;
            Ok(Some(bytes))
        })();
        match written {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            Ok(None) => {
                let _ = std::fs::remove_file(&temporary);
                Err(Failure::Failed("stopped".to_string()))
            }
            Err(error) => {
                let _ = std::fs::remove_file(&temporary);
                Err(Failure::Failed(format!(
                    "The stack was not downloaded: {error}"
                )))
            }
        }
    }

    /// The filters set for the rig that took a frame. An older server has
    /// no such answer.
    pub fn rig_filters(
        &self,
        database: &str,
        image: i64,
    ) -> Result<psf_studio_core::filter_sets::FilterSets, Failure> {
        let rig: Value = self.get(&format!("/db/{}/images/{image}/rig", path_part(database)))?;
        Ok(serde_json::from_value(rig["filters"].clone()).unwrap_or_default())
    }

    /// The plate solve of a frame's pixels, which the server makes when it
    /// has none: a WCS from the file's header may describe other pixels.
    /// `None` when the server cannot solve the frame.
    pub fn frame_solve(&self, database: &str, image: i64) -> Result<Option<Value>, Failure> {
        let path = format!("/db/{}/images/{image}/astrometry", path_part(database));
        let known: Value = self.get(&path)?;
        let solved = !known["solution"].is_null() && known["mode"] != "embedded_wcs";
        let analysis = if solved {
            known
        } else {
            // A solve can take longer than a request's limit.
            Self::answer(
                self.with_token(self.transfer.post(self.url(&path)))
                    .send_empty(),
            )?
        };
        // The camera rides with the solve: color calibration finds the
        // sensor from it. An empty one says the frame names none.
        let mut solution = analysis["solution"].clone();
        if solution.is_object()
            && let Some(camera) = analysis["camera"].as_str()
        {
            solution["camera"] = camera.into();
        }
        Ok(Some(solution).filter(|solution| !solution.is_null()))
    }
}

/// A list the server gave, or an empty one with the reason when the
/// request failed for any reason but sign-in or reach. A failure of one
/// list, such as a project's channel stacks, then leaves the lists beside
/// it to show; a sign-out or an unreachable server still fails them all.
pub fn listed_or_empty<T>(
    listed: Result<Vec<T>, Failure>,
) -> Result<(Vec<T>, Option<String>), Failure> {
    match listed {
        Ok(list) => Ok((list, None)),
        Err(failure @ (Failure::SignedOut | Failure::Unreachable(_))) => Err(failure),
        Err(other) => Ok((Vec::new(), Some(other.to_string()))),
    }
}

/// A Studio document on a server, as its list shows it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DocumentSummary {
    pub id: String,
    pub name: String,
    pub revision: u32,
    pub saved_at: i64,
    pub saved_by: String,
    /// The computer the newest revision was saved from.
    #[serde(default)]
    pub saved_from: Option<String>,
}

/// A file a revision uses.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct FileUse {
    pub role: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct RevisionEntry {
    pub revision: u32,
    #[serde(default)]
    pub saved_at: i64,
    #[serde(default)]
    pub saved_by: String,
    #[serde(default)]
    pub saved_from: Option<String>,
    #[serde(default)]
    pub files: Vec<FileUse>,
}

/// A document's record on a server.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct DocumentRecord {
    pub id: String,
    pub name: String,
    pub revisions: Vec<RevisionEntry>,
    /// The stacks the document was made from.
    #[serde(default)]
    pub stacks: Vec<StackFingerprint>,
}

impl DocumentRecord {
    pub fn current(&self) -> Option<&RevisionEntry> {
        self.revisions.last()
    }
}

/// Why a save did not reach the server.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveFailure {
    /// Another computer saved first: the server's current revision.
    Conflict(DocumentRecord),
    Failed(Failure),
}

/// The largest document Studio reads from a server.
const MAX_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;

impl Client {
    fn documents_url(&self, database: &str) -> String {
        format!("/db/{}/studio-documents", path_part(database))
    }

    fn with_token<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(token) => request.header("Authorization", format!("Bearer {token}")),
            None => request,
        }
    }

    /// The documents of a target, most recently saved first.
    pub fn documents(
        &self,
        database: &str,
        project: i32,
        target: i32,
    ) -> Result<Vec<DocumentSummary>, Failure> {
        self.get(&format!(
            "{}?project={project}&target={target}",
            self.documents_url(database)
        ))
    }

    pub fn document_record(&self, database: &str, id: &str) -> Result<DocumentRecord, Failure> {
        self.get(&format!(
            "{}/{}",
            self.documents_url(database),
            path_part(id)
        ))
    }

    /// A revision's document, as text.
    pub fn revision_text(
        &self,
        database: &str,
        id: &str,
        revision: u32,
    ) -> Result<String, Failure> {
        let url = self.url(&format!(
            "{}/{}/revisions/{revision}",
            self.documents_url(database),
            path_part(id)
        ));
        let mut response = self
            .with_token(self.transfer.get(url))
            .call()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        match response.status().as_u16() {
            200 => response
                .body_mut()
                .with_config()
                .limit(MAX_DOCUMENT_BYTES)
                .read_to_string()
                .map_err(|error| Failure::Failed(error.to_string())),
            401 => Err(Failure::SignedOut),
            status => Err(Failure::Failed(format!("The server answered {status}"))),
        }
    }

    fn file_url(&self, database: &str, sha256: &str) -> String {
        self.url(&format!("{}/files/{sha256}", self.documents_url(database)))
    }

    /// Uploads a file unless the server has it already.
    pub fn upload_file(&self, database: &str, sha256: &str, path: &Path) -> Result<(), Failure> {
        let url = self.file_url(database, sha256);
        let known = self
            .with_token(self.transfer.head(&url))
            .call()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        if known.status().as_u16() == 200 {
            return Ok(());
        }
        let file = std::fs::File::open(path).map_err(|error| {
            Failure::Failed(format!("{} could not be read: {error}", path.display()))
        })?;
        Self::answer::<Value>(self.with_token(self.transfer.put(&url)).send(&file)).map(|_| ())
    }

    /// Downloads a file to `path`, through a temporary file beside it.
    pub fn download_file(&self, database: &str, sha256: &str, path: &Path) -> Result<(), Failure> {
        let mut response = self
            .with_token(self.transfer.get(self.file_url(database, sha256)))
            .call()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(Failure::SignedOut),
            status => {
                return Err(Failure::Failed(format!(
                    "The server answered {status} for a file"
                )))
            }
        }
        let temporary = path.with_extension("downloading");
        let written = (|| {
            let mut file = std::fs::File::create(&temporary)?;
            let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
            std::io::copy(&mut reader, &mut file)?;
            file.sync_all()?;
            std::fs::rename(&temporary, path)
        })();
        written.map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            Failure::Failed(format!("The file was not downloaded: {error}"))
        })
    }

    /// Saves a new document. A create sent again with the same `id`, after
    /// its reply was lost, answers the document it made; it is a conflict
    /// when another computer saved the document since.
    pub fn create_document(
        &self,
        database: &str,
        body: Value,
    ) -> Result<DocumentRecord, SaveFailure> {
        let response = self
            .with_token(self.agent.post(self.url(&self.documents_url(database))))
            .send_json(body);
        Self::saved(response)
    }

    /// Saves a revision, or answers the server's current one when another
    /// computer saved first.
    pub fn save_document(
        &self,
        database: &str,
        id: &str,
        body: Value,
    ) -> Result<DocumentRecord, SaveFailure> {
        let url = self.url(&format!(
            "{}/{}",
            self.documents_url(database),
            path_part(id)
        ));
        let response = self.with_token(self.agent.put(url)).send_json(body);
        Self::saved(response)
    }

    /// The record a save answered, or the server's record when another
    /// computer saved first: 409.
    fn saved(
        response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<DocumentRecord, SaveFailure> {
        let mut response = response
            .map_err(|error| SaveFailure::Failed(Failure::Unreachable(error.to_string())))?;
        if response.status().as_u16() == 409 {
            let body: Value = response.body_mut().read_json().unwrap_or(Value::Null);
            return match serde_json::from_value(body["data"].clone()) {
                Ok(record) => Err(SaveFailure::Conflict(record)),
                Err(error) => Err(SaveFailure::Failed(Failure::Failed(error.to_string()))),
            };
        }
        Self::answer(Ok(response)).map_err(SaveFailure::Failed)
    }

    pub fn add_export(&self, database: &str, id: &str, body: Value) -> Result<(), Failure> {
        self.post::<Value>(
            &format!("{}/{}/exports", self.documents_url(database), path_part(id)),
            body,
        )
        .map(|_| ())
    }
}

/// One catalog or model file a server has, as
/// `/api/astrometry/catalogs/files` lists it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct ServedFile {
    /// What the file is asked for by: `gaia_photometry`, or a model's
    /// kind, `/` and the file's path under the server's models folder.
    pub key: String,
    /// `catalog`, `noise_model` or `sharpen_model`.
    pub kind: String,
    /// The file's name on the server's disk. A model's file keeps its path
    /// under the models folder, with `/` between its parts.
    pub name: String,
    pub bytes: u64,
    /// When the file last changed, in Unix seconds.
    #[serde(default)]
    pub modified: u64,
}

/// The catalog and model files a server has, and where they are on the
/// server's own disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ServedFiles {
    /// The folder the catalogs are in, when one folder holds them all.
    #[serde(default)]
    pub catalog_folder: Option<PathBuf>,
    /// The folder of the noise model, the sharpen model and ONNX Runtime.
    #[serde(default)]
    pub noise_model_folder: Option<PathBuf>,
    #[serde(default)]
    pub files: Vec<ServedFile>,
}

/// The first byte a `Content-Range` header says a reply begins at:
/// `bytes 400-999/1000` begins at 400.
fn content_range_start(header: &str) -> Option<u64> {
    header
        .trim()
        .strip_prefix("bytes ")?
        .split('-')
        .next()?
        .trim()
        .parse()
        .ok()
}

impl Client {
    /// The catalog and model files the server has. A server from before
    /// this list existed answers with a failure.
    pub fn served_files(&self) -> Result<ServedFiles, Failure> {
        self.get("/astrometry/catalogs/files")
    }

    /// Downloads one listed file to `path`, through `partial`.
    ///
    /// When `partial` already holds the start of the file, from a download
    /// that broke off, the server is asked for the rest, and the download
    /// goes on from there if the server answers with that range. A server
    /// that answers with the whole file starts the download again.
    /// `progress` is given the bytes of the file on disk and answers
    /// whether to go on. Returns whether the file was downloaded: `false`
    /// when `progress` stopped it, which leaves `partial` as it is for the
    /// caller to remove or keep. A failure keeps `partial`, so the next
    /// call goes on from it.
    pub fn download_served_file(
        &self,
        file: &ServedFile,
        partial: &Path,
        path: &Path,
        progress: &dyn Fn(u64) -> bool,
    ) -> Result<bool, Failure> {
        use std::io::{Read, Write};
        let key: Vec<String> = file.key.split('/').map(path_part).collect();
        let url = self.url(&format!("/astrometry/catalogs/files/{}", key.join("/")));
        let have = std::fs::metadata(partial)
            .map(|partial| partial.len())
            .ok()
            .filter(|have| *have > 0 && *have < file.bytes)
            .unwrap_or(0);
        let mut request = self.with_token(self.transfer.get(url));
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let mut response = request
            .call()
            .map_err(|error| Failure::Unreachable(error.to_string()))?;
        let start = match response.status().as_u16() {
            200 => 0,
            206 => {
                let start = response
                    .headers()
                    .get("content-range")
                    .and_then(|range| range.to_str().ok())
                    .and_then(content_range_start);
                if start != Some(have) {
                    return Err(Failure::Failed(format!(
                        "The server sent a part of {} that was not asked for",
                        file.name
                    )));
                }
                have
            }
            401 => return Err(Failure::SignedOut),
            403 => {
                return Err(Failure::Refused(format!(
                    "The server refused to send {}",
                    file.name
                )))
            }
            404 => {
                return Err(Failure::Failed(format!(
                    "The server no longer has {}",
                    file.name
                )))
            }
            status => {
                // 416: a range the server cannot serve means the partial
                // file is of another file, so the next download starts
                // again. Any other status, such as 500 or 503 while the
                // server restarts, keeps the partial file to resume from.
                if status == 416 {
                    let _ = std::fs::remove_file(partial);
                }
                return Err(Failure::Failed(format!(
                    "The server answered {status} for {}",
                    file.name
                )));
            }
        };
        let not_written = |error: std::io::Error| {
            Failure::Failed(format!(
                "{} could not be written: {error}",
                partial.display()
            ))
        };
        if let Some(folder) = partial.parent() {
            std::fs::create_dir_all(folder).map_err(not_written)?;
        }
        let mut output = if start == 0 {
            std::fs::File::create(partial)
        } else {
            std::fs::File::options().append(true).open(partial)
        }
        .map_err(not_written)?;
        let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut buffer = vec![0_u8; 1 << 20];
        let mut bytes = start;
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|error| Failure::Unreachable(error.to_string()))?;
            if read == 0 {
                break;
            }
            output.write_all(&buffer[..read]).map_err(not_written)?;
            bytes += read as u64;
            if !progress(bytes) {
                return Ok(false);
            }
        }
        output.sync_all().map_err(not_written)?;
        drop(output);
        if bytes < file.bytes {
            // The connection closed early: the next call asks for the rest.
            return Err(Failure::Unreachable(format!(
                "the server sent {bytes} of the {} bytes of {}",
                file.bytes, file.name
            )));
        }
        if bytes > file.bytes {
            // The file changed on the server since it was listed.
            let _ = std::fs::remove_file(partial);
            return Err(Failure::Failed(format!(
                "{} changed on the server while it was downloaded",
                file.name
            )));
        }
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(not_written)?;
        }
        std::fs::rename(partial, path).map_err(|error| {
            Failure::Failed(format!("{} could not be written: {error}", path.display()))
        })?;
        Ok(true)
    }
}

/// The Stacks page in PSF Guard for one target, where **Build stacks**
/// makes its channel stacks.
pub fn stacks_page_url(server: &str, database: &str, project: i32, target: i32) -> String {
    format!(
        "{}/#/stacks?db={}&project={project}&target={target}",
        server.trim_end_matches('/'),
        path_part(database)
    )
}

/// A name as one part of a URL path: everything but letters, digits and
/// `-_.~` escaped.
fn path_part(text: &str) -> String {
    text.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_list_of_stacks_reads_as_empty_unless_signed_out_or_unreachable() {
        assert_eq!(listed_or_empty(Ok(vec![1, 2])), Ok((vec![1, 2], None)));
        assert_eq!(
            listed_or_empty::<i32>(Err(Failure::Failed("no such database".to_string()))),
            Ok((Vec::new(), Some("no such database".to_string())))
        );
        assert_eq!(
            listed_or_empty::<i32>(Err(Failure::Refused("read-only".to_string()))),
            Ok((Vec::new(), Some("read-only".to_string())))
        );
        assert_eq!(
            listed_or_empty::<i32>(Err(Failure::SignedOut)),
            Err(Failure::SignedOut)
        );
        assert_eq!(
            listed_or_empty::<i32>(Err(Failure::Unreachable("timed out".to_string()))),
            Err(Failure::Unreachable("timed out".to_string()))
        );
    }

    #[test]
    fn the_stacks_page_opens_on_the_target() {
        assert_eq!(
            stacks_page_url("http://127.0.0.1:13178/", "db 1", 2, 7),
            "http://127.0.0.1:13178/#/stacks?db=db%201&project=2&target=7"
        );
    }

    #[test]
    fn an_address_is_read_as_an_origin() {
        assert_eq!(
            normal_address("localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        assert_eq!(
            normal_address("192.168.1.5:3000/").unwrap(),
            "http://192.168.1.5:3000"
        );
        assert_eq!(
            normal_address("observatory.local").unwrap(),
            "http://observatory.local"
        );
        assert_eq!(
            normal_address(" Guard.Example.com/#/stacks ").unwrap(),
            "https://guard.example.com"
        );
        assert_eq!(
            normal_address("HTTP://Guard.example.com:8080/x").unwrap(),
            "http://guard.example.com:8080"
        );
        assert!(normal_address("").is_err());
        assert!(normal_address("ftp://guard").is_err());
        assert!(normal_address("http://").is_err());
    }

    #[test]
    fn a_token_travels_in_the_clear_over_http_to_another_computer() {
        assert!(sends_in_the_clear("http://observatory.local:3000"));
        assert!(!sends_in_the_clear("http://localhost:3000"));
        assert!(!sends_in_the_clear("http://127.0.0.1:3000"));
        assert!(!sends_in_the_clear("https://guard.example.com"));
    }

    #[test]
    fn the_server_list_keeps_one_record_per_address_and_no_token() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("servers.json");
        assert_eq!(ServerList::load(&path), ServerList::default());
        let mut list = ServerList::default();
        let record = ServerRecord {
            address: "http://localhost:3000".to_string(),
            signs_in: true,
            username: Some("ana".to_string()),
            saves_documents: true,
            expires_at: Some(1_800_000_000),
        };
        list.keep(record.clone());
        list.keep(ServerRecord {
            saves_documents: false,
            ..record.clone()
        });
        assert_eq!(list.servers.len(), 1);
        assert!(!list.servers[0].saves_documents);
        list.save(&path).unwrap();
        assert_eq!(ServerList::load(&path), list);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("psfg_"));
        list.remove("http://localhost:3000");
        assert!(list.servers.is_empty());
    }

    #[test]
    fn stacks_built_again_are_told_from_stacks_registered_anew() {
        let recorded = |revision: &str, reference: i32, width: usize| StackFingerprint {
            filter_name: "Ha".to_string(),
            job_id: "j".to_string(),
            group_index: 0,
            artifact_revision: revision.to_string(),
            reference_image_id: Some(reference),
            width: Some(width),
            height: Some(4000),
        };
        let now = |revision: &str, reference: i32, width: usize| ChannelStack {
            filter_name: "Ha".to_string(),
            job_id: "j".to_string(),
            artifact_revision: revision.to_string(),
            reference_image_id: Some(reference),
            sky_orientation: Some(SkyOrientation {
                output_width: width,
                output_height: 4000,
            }),
            ..ChannelStack::default()
        };
        assert_eq!(stacks_changed(&[], &[now("r", 1, 6000)]), StacksChanged::No);
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[]),
            StacksChanged::No
        );
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[now("r", 1, 6000)]),
            StacksChanged::No
        );
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[now("r2", 1, 6000)]),
            StacksChanged::Rebuilt
        );
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[now("r2", 2, 6000)]),
            StacksChanged::Reframed
        );
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[now("r2", 1, 6100)]),
            StacksChanged::Reframed
        );
        // A second current stack of the same filter, which the document
        // was not made from, is no change.
        let other = ChannelStack {
            job_id: "k".to_string(),
            ..now("r", 1, 6000)
        };
        assert_eq!(
            stacks_changed(
                &[recorded("r", 1, 6000)],
                &[now("r", 1, 6000), other.clone()]
            ),
            StacksChanged::No
        );
        // A stack of a filter the document has none of is one.
        let oiii = ChannelStack {
            filter_name: "OIII".to_string(),
            ..other
        };
        assert_eq!(
            stacks_changed(&[recorded("r", 1, 6000)], &[now("r", 1, 6000), oiii]),
            StacksChanged::Rebuilt
        );
    }

    /// A server that answers each request, once its headers are read, with
    /// `body` sent in `pieces` with `pause` before each.
    fn slow_server(body: &'static [u8], pieces: usize, pause: Duration) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    line.clear();
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                for piece in body.chunks(body.len().div_ceil(pieces)) {
                    std::thread::sleep(pause);
                    let _ = stream.write_all(piece);
                    let _ = stream.flush();
                }
            }
        });
        address
    }

    /// A server that answers `/api/databases` with one database, and
    /// `/api/fusion/projects` with `fused`, or 404 when it is too old.
    fn server_with_fused(fused: Option<&'static str>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut asked = String::new();
                let _ = reader.read_line(&mut asked);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    line.clear();
                }
                let list = match asked.split(' ').nth(1) {
                    Some("/api/databases") => Some(r#"[{"id":"main","name":"Main rig"}]"#),
                    Some("/api/fusion/projects") => fused,
                    _ => None,
                };
                let (status, body) = match list {
                    Some(list) => ("200 OK", format!(r#"{{"success":true,"data":{list}}}"#)),
                    None => ("404 Not Found", r#"{"success":false}"#.to_string()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        address
    }

    #[test]
    fn a_server_s_fused_projects_are_listed_as_a_database() {
        let fused = r#"[{"filters":["Ha"],"project":{"id":"6f","number":4,"name":"Field",
            "targets":[{"id":"7a","number":5,"name":"North"},{"id":"7b","number":6,"name":"South"}]}}]"#;
        let client = Client::new(&server_with_fused(Some(fused)), None);
        let names = |databases: Vec<Database>| {
            databases
                .into_iter()
                .map(|database| database.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(client.databases().unwrap()),
            ["Main rig", "Fused projects"]
        );
        let projects = client.projects("fusion").unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(
            (projects[0].id, projects[0].display_name.as_str()),
            (4, "Field")
        );
        let targets: Vec<(i32, String)> = client
            .targets("fusion", 4)
            .unwrap()
            .into_iter()
            .map(|target| (target.id, target.name))
            .collect();
        assert_eq!(
            targets,
            [(5, "North".to_string()), (6, "South".to_string())]
        );
        assert!(client.targets("fusion", 9).unwrap().is_empty());

        // A server with none, or one too old to have any, lists databases.
        for fused in [Some("[]"), None] {
            let client = Client::new(&server_with_fused(fused), None);
            assert_eq!(names(client.databases().unwrap()), ["Main rig"]);
        }
    }

    #[test]
    fn the_filters_of_a_frame_s_rig_are_read_from_the_server() {
        let known: &'static [u8] =
            br#"{"success":true,"data":{"rig_uuid":"u","camera":"Camera","filters":{"lrgb":"chroma"}}}"#;
        let client = Client::new(&slow_server(known, 1, Duration::ZERO), None);
        let filters = client.rig_filters("main", 7).unwrap();
        assert_eq!(filters.lrgb.as_deref(), Some("chroma"));
        assert_eq!(filters.narrowband, None);
        // A server that answers something else has none.
        let other: &'static [u8] = br#"{"success":true,"data":{}}"#;
        let client = Client::new(&slow_server(other, 1, Duration::ZERO), None);
        assert!(client.rig_filters("main", 7).unwrap().is_empty());
    }

    #[test]
    fn a_stack_s_maps_are_read_from_the_server() {
        let kept: &'static [u8] = br#"{"success":true,"data":{"maps":{"version":1,"stack_width":4,"stack_height":2,"width":2,"height":1,"channels":1,"accepted_frames":3,"coverage":[2.0,3.0],"rejected":[0.0,1.0]}}}"#;
        let client = Client::new(&slow_server(kept, 1, Duration::ZERO), None);
        let maps = client.stack_maps("main", "job", 0).unwrap().unwrap();
        assert_eq!((maps.stack_width, maps.stack_height), (4, 2));
        assert_eq!(maps.accepted_frames, 3);
        assert_eq!(maps.coverage, [2.0, 3.0]);
        assert_eq!(maps.rejected.as_deref(), Some(&[0.0, 1.0][..]));
        // A stack built before the server kept maps has none.
        let none: &'static [u8] = br#"{"success":true,"data":{"maps":null}}"#;
        let client = Client::new(&slow_server(none, 1, Duration::ZERO), None);
        assert!(client.stack_maps("main", "job", 0).unwrap().is_none());
    }

    #[test]
    fn a_file_transfer_is_not_cut_off_by_the_limit_on_a_request() {
        let limits = Limits {
            request: Duration::from_millis(400),
            connect: Duration::from_secs(5),
            stall: Duration::from_secs(5),
        };
        // The file takes about 900 ms in all, longer than a request may.
        let body: &'static [u8] = &[7; 3000];
        let address = slow_server(body, 3, Duration::from_millis(300));
        let client = Client::with_limits(&address, None, limits);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("export.tif");
        client
            .download_file("main", &"a".repeat(64), &path)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), body);
        // A JSON request that takes as long is given up.
        let slow_json: &'static [u8] = br#"{"success":true,"data":[]}"#;
        let address = slow_server(slow_json, 3, Duration::from_millis(300));
        let client = Client::with_limits(&address, None, limits);
        assert!(client.databases().is_err());
    }

    #[test]
    fn a_file_transfer_gives_up_when_the_server_stops_sending() {
        let limits = Limits {
            request: Duration::from_secs(5),
            connect: Duration::from_secs(5),
            stall: Duration::from_millis(200),
        };
        let address = slow_server(&[7; 100], 2, Duration::from_millis(800));
        let client = Client::with_limits(&address, None, limits);
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("export.tif");
        assert!(client
            .download_file("main", &"a".repeat(64), &path)
            .is_err());
        assert!(!path.exists());
    }

    /// A server that serves `body`, and the rest of it from N to a request
    /// with `Range: bytes=N-`. Its first reply stops after `cut` bytes, as
    /// a connection that breaks off does. Returns its address and the
    /// start each request asked for.
    fn ranged_server(
        body: &'static [u8],
        cut: usize,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Option<u64>>>>) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let heard = asked.clone();
        std::thread::spawn(move || {
            for (request, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let mut start = None;
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    if let Some(range) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        start = range.trim().trim_end_matches('-').parse::<u64>().ok();
                    }
                    line.clear();
                }
                heard.lock().unwrap().push(start);
                let from = start.unwrap_or(0) as usize;
                let rest = &body[from..];
                let head = match start {
                    Some(_) => format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\n",
                        body.len() - 1,
                        body.len()
                    ),
                    None => "HTTP/1.1 200 OK\r\n".to_string(),
                };
                let _ = write!(
                    stream,
                    "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    rest.len()
                );
                let sent = if request == 0 {
                    cut.min(rest.len())
                } else {
                    rest.len()
                };
                let _ = stream.write_all(&rest[..sent]);
                let _ = stream.flush();
            }
        });
        (address, asked)
    }

    #[test]
    fn a_download_that_broke_off_goes_on_from_the_bytes_it_has() {
        static BODY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let body: &'static [u8] =
            BODY.get_or_init(|| (0..5000_u32).map(|at| (at % 251) as u8).collect());
        let (address, asked) = ranged_server(body, 2000);
        let client = Client::new(&address, None);
        let folder = tempfile::tempdir().unwrap();
        let (partial, path) = (
            folder.path().join(".stars.bin.part"),
            folder.path().join("stars.bin"),
        );
        let file = ServedFile {
            key: "star_catalog".into(),
            kind: "catalog".into(),
            name: "stars.bin".into(),
            bytes: body.len() as u64,
            modified: 0,
        };
        // The first reply stops part way: the download fails and keeps
        // what it has.
        let first = client.download_served_file(&file, &partial, &path, &|_| true);
        assert!(matches!(first, Err(Failure::Unreachable(_))), "{first:?}");
        assert!(!path.exists());
        let have = std::fs::metadata(&partial).unwrap().len();
        assert!(have > 0 && have <= 2000, "{have}");
        // The second asks for the rest and ends with the whole file.
        let second = client.download_served_file(&file, &partial, &path, &|_| true);
        assert_eq!(second, Ok(true));
        assert_eq!(std::fs::read(&path).unwrap(), body);
        assert!(!partial.exists());
        assert_eq!(*asked.lock().unwrap(), [None, Some(have)]);
    }

    #[test]
    fn a_stopped_download_writes_no_file() {
        static BODY: [u8; 4000] = [9; 4000];
        let (address, _) = ranged_server(&BODY, usize::MAX);
        let client = Client::new(&address, None);
        let folder = tempfile::tempdir().unwrap();
        let (partial, path) = (
            folder.path().join(".gaia.bin.part"),
            folder.path().join("gaia.bin"),
        );
        let file = ServedFile {
            key: "gaia_photometry".into(),
            kind: "catalog".into(),
            name: "gaia.bin".into(),
            bytes: 4000,
            modified: 0,
        };
        // `progress` answers no: the download stops, and the caller is
        // left to remove the partial file.
        assert_eq!(
            client.download_served_file(&file, &partial, &path, &|_| false),
            Ok(false)
        );
        assert!(!path.exists());
        // A listing that gives another size than the file has is refused,
        // and nothing is left for a later download to go on from.
        let (address, _) = ranged_server(&BODY, usize::MAX);
        let client = Client::new(&address, None);
        let other = folder.path().join(".other.part");
        let smaller = ServedFile { bytes: 100, ..file };
        let refused = client.download_served_file(&smaller, &other, &path, &|_| true);
        assert!(matches!(refused, Err(Failure::Failed(_))), "{refused:?}");
        assert!(!other.exists() && !path.exists());
    }

    /// A server that answers every request with `status` and no body.
    fn status_server(status: u16) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                    line.clear();
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        address
    }

    #[test]
    fn a_partial_download_is_kept_unless_the_server_cannot_serve_its_range() {
        let folder = tempfile::tempdir().unwrap();
        let partial = folder.path().join(".gaia.part");
        let path = folder.path().join("gaia.bin");
        let file = ServedFile {
            key: "gaia_photometry".into(),
            kind: "catalog".into(),
            name: "gaia.bin".into(),
            bytes: 4000,
            modified: 0,
        };
        // The server is restarting: what was downloaded is kept, so the
        // next download goes on from it.
        std::fs::write(&partial, vec![1; 1000]).unwrap();
        let client = Client::new(&status_server(503), None);
        let failed = client.download_served_file(&file, &partial, &path, &|_| true);
        assert!(matches!(failed, Err(Failure::Failed(_))), "{failed:?}");
        assert_eq!(std::fs::metadata(&partial).unwrap().len(), 1000);
        // The server cannot serve the range asked for: the partial file is
        // of another file, and the next download starts again.
        let client = Client::new(&status_server(416), None);
        let failed = client.download_served_file(&file, &partial, &path, &|_| true);
        assert!(matches!(failed, Err(Failure::Failed(_))), "{failed:?}");
        assert!(!partial.exists());
    }

    #[test]
    fn a_server_on_this_computer_is_told_by_its_address() {
        for address in [
            "http://localhost:3000",
            "http://127.0.0.1:13178",
            "https://localhost",
            "http://[::1]:3000",
            "http://[::1]",
        ] {
            assert!(on_this_computer(address), "{address}");
        }
        for address in [
            "https://guard.example.com",
            "http://192.168.1.5:3000",
            "http://localhost.example.com:3000",
            "http://observatory.local",
        ] {
            assert!(!on_this_computer(address), "{address}");
        }
    }

    #[test]
    fn a_database_name_is_escaped_in_a_path() {
        assert_eq!(path_part("my-db_1"), "my-db_1");
        assert_eq!(path_part("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn a_stacked_target_reads_from_the_color_stack_list() {
        let target: StackedTarget = serde_json::from_value(json!({
            "target_id": 17,
            "target_name": "M 31",
            "source_candidates": [
                {"filter_name": "Ha", "accepted_frames": 40, "total_exposure_seconds": 12000.0,
                 "role": "red", "job_id": "j", "group_index": 0, "artifact_revision": "r"}
            ],
            "other": true
        }))
        .unwrap();
        assert_eq!(target.target_id, 17);
        assert_eq!(target.source_candidates[0].accepted_frames, 40);
    }
}
