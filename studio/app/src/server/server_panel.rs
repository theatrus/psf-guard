//! The PSF Guard panel: connecting Studio to servers, and opening a target's
//! channel stacks from one.
//!
//! **PSF Guard** in the top bar opens the panel over the canvas. The left
//! column lists the servers Studio is connected to and has the address field
//! to connect to another. Choosing a server lists its databases, then a
//! database's projects, then a project's targets with their channel stacks.
//! **Open** prepares the chosen target, as a link from PSF Guard does.
//!
//! Connecting to a server with sign-in shows a code and opens the server's
//! **Connect PSF Studio** page in the browser. Studio asks the server every
//! few seconds whether the code was allowed, and keeps the token it then
//! gets in the Keychain.

use super::panes::{CONTROL, PANE, QUIET, SELECTED, TEXT};
use super::server_documents::{Fetching, Which};
use super::servers::{
    self, computer_name, forget_token, keep_token, kept_token, normal_address, Client, Database,
    DocumentRecord, DocumentSummary, Failure, Project, ServerList, ServerRecord, StackedTarget,
    Target,
};
use super::Studio;
use gpui::{
    div, prelude::*, px, rgb, rgba, ClipboardItem, Context, FocusHandle, KeyDownEvent,
    SharedString, Window,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What a person reads about a target with no channel stacks.
const NO_STACKS: &str = "PSF Studio opens a target from its channel stacks. Build stacks in PSF \
     Guard opens the target's Stacks page in your browser: click Build stacks there, and open the \
     target here again when the stacks are ready.";

/// The earlier revisions a chosen document lists, at most.
const EARLIER_SHOWN: usize = 12;

/// How recent a save from another computer is for the list to say it may
/// still be open there.
const RECENT_SECONDS: i64 = 10 * 60;

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// Who saved a revision, from which computer, and how long ago: "saved by
/// ana from Observatory Mac 3 minutes ago".
///
/// A server without accounts records every save as by "this computer",
/// which reads wrongly beside another computer's name, so that save reads
/// as "saved from Observatory Mac".
fn saved_words(by: &str, from: Option<&str>, saved_at: i64, now: i64) -> String {
    let when = ago(saved_at, now);
    match from {
        Some(from) if by == NO_ACCOUNT => format!("saved from {from} {when}"),
        Some(from) => format!("saved by {by} from {from} {when}"),
        None => format!("saved by {by} {when}"),
    }
}

/// Who a server without accounts records as saving.
const NO_ACCOUNT: &str = "this computer";

/// How long ago `then` was, in Unix seconds, as a person says it.
pub(super) fn ago(then: i64, now: i64) -> String {
    let seconds = (now - then).max(0);
    let (count, unit) = match seconds {
        0..60 => return "just now".to_string(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// The server a fetch was made to, and the token it sent.
#[derive(Clone, PartialEq)]
pub(super) struct Origin {
    address: String,
    token: Option<String>,
}

/// Shows the server and whether a token was sent, never the token itself,
/// so a token cannot reach a log or a panic message.
impl std::fmt::Debug for Origin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Origin")
            .field("address", &self.address)
            .field("token", &self.token.as_ref().map(|_| "(not shown)"))
            .finish()
    }
}

impl Origin {
    fn of(client: &Client) -> Self {
        Self {
            address: client.address.clone(),
            token: client.token().map(str::to_string),
        }
    }

    /// Whether a 401 to this fetch means the token Studio keeps for its
    /// server is no longer good: the fetch sent that same token. A token
    /// kept since, by connecting again, is left alone.
    fn revokes(&self, kept: Option<&str>) -> bool {
        self.token.is_some() && self.token.as_deref() == kept
    }
}

/// Something fetched on a thread of its own.
pub(super) enum Load<T> {
    Idle,
    Loading(Arc<Mutex<Option<Result<T, Failure>>>>, Origin),
    Done(Result<T, Failure>),
}

impl<T: Send + 'static> Load<T> {
    fn start(origin: Origin, fetch: impl FnOnce() -> Result<T, Failure> + Send + 'static) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        std::thread::spawn(move || {
            let result = fetch();
            *filled.lock().expect("load") = Some(result);
        });
        Self::Loading(slot, origin)
    }

    /// Takes in a finished fetch. The server it was made to, when it
    /// finished now.
    fn follow(&mut self) -> Option<Origin> {
        let Self::Loading(slot, origin) = self else {
            return None;
        };
        let result = slot.lock().expect("load").take()?;
        let origin = origin.clone();
        *self = Self::Done(result);
        Some(origin)
    }

    /// Takes in a finished fetch, and returns why it failed, with the
    /// server it was made to.
    fn follow_failure(&mut self) -> Option<(Origin, Failure)> {
        let origin = self.follow()?;
        self.failure().map(|failure| (origin, failure.clone()))
    }

    fn done(&self) -> Option<&T> {
        match self {
            Self::Done(Ok(value)) => Some(value),
            _ => None,
        }
    }

    fn failure(&self) -> Option<&Failure> {
        match self {
            Self::Done(Err(failure)) => Some(failure),
            _ => None,
        }
    }
}

/// Where a connect stands.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Connecting {
    Checking,
    /// Waiting for a person to allow the code in the browser.
    Waiting {
        code: String,
        approve_url: String,
    },
    Connected(ServerRecord),
    Failed(String),
}

/// A connect under way, on a thread of its own.
pub(super) struct ConnectRun {
    state: Arc<Mutex<Connecting>>,
    cancel: Arc<AtomicBool>,
}

impl ConnectRun {
    fn start(address: String) -> Self {
        let state = Arc::new(Mutex::new(Connecting::Checking));
        let cancel = Arc::new(AtomicBool::new(false));
        let run = Self {
            state: state.clone(),
            cancel: cancel.clone(),
        };
        std::thread::spawn(move || {
            let outcome = connect(&address, &state, &cancel);
            if !cancel.load(Ordering::Relaxed) {
                *state.lock().expect("connect") = match outcome {
                    Ok(record) => Connecting::Connected(record),
                    Err(reason) => Connecting::Failed(reason),
                };
            }
        });
        run
    }

    fn state(&self) -> Connecting {
        self.state.lock().expect("connect").clone()
    }
}

/// Connects to `address`: at once when it has no sign-in, otherwise with a
/// code a person allows in the browser.
fn connect(
    address: &str,
    state: &Mutex<Connecting>,
    cancel: &AtomicBool,
) -> Result<ServerRecord, String> {
    let client = Client::new(address, None);
    let status = client
        .auth_status()
        .map_err(|failure| failure.to_string())?;
    if !status.authentication_required {
        return Ok(ServerRecord {
            address: address.to_string(),
            signs_in: false,
            username: None,
            saves_documents: true,
            expires_at: None,
        });
    }
    let started = client
        .start_connect(&computer_name())
        .map_err(|failure| failure.to_string())?;
    let approve_url = format!("{address}{}", started.approve_path);
    *state.lock().expect("connect") = Connecting::Waiting {
        code: started.user_code.clone(),
        approve_url: approve_url.clone(),
    };
    open_in_browser(&approve_url);
    let pause = Duration::from_secs(started.poll_seconds.clamp(1, 10));
    loop {
        // Wait in small steps, so Cancel is quick.
        for _ in 0..(pause.as_millis() / 100) {
            if cancel.load(Ordering::Relaxed) {
                return Err("Canceled".to_string());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let answer = client
            .trade_connect(&started.connect_id)
            .map_err(|failure| failure.to_string())?;
        match answer.status.as_str() {
            "waiting" => continue,
            "denied" => return Err("The connection was denied in the browser".to_string()),
            "expired" => {
                return Err(
                    "The code expired before it was allowed. Connect again for a new code."
                        .to_string(),
                )
            }
            "approved" => {
                let token = answer
                    .token
                    .ok_or_else(|| "The server approved the code but sent no token".to_string())?;
                keep_token(address, &token)?;
                return Ok(ServerRecord {
                    address: address.to_string(),
                    signs_in: true,
                    username: answer.username,
                    saves_documents: answer.saves_documents.unwrap_or(false),
                    expires_at: answer.expires_at,
                });
            }
            other => return Err(format!("The server answered {other}")),
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) fn open_in_browser(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(target_os = "linux")]
pub(super) fn open_in_browser(url: &str) {
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

#[cfg(windows)]
pub(super) fn open_in_browser(url: &str) {
    use std::ptr::null;
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    // SAFETY: the URL is a live NUL-terminated string and the other parameters are optional.
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            null(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
}

/// How Studio connects to a link's server that is not in the list yet,
/// once the person adds the server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LinkServer {
    /// The link carries a ticket, which Studio trades for a token.
    Ticket,
    /// The server has sign-in: Studio connects with a code the person
    /// allows in the browser.
    SignsIn,
    /// The server has no sign-in.
    NoSignIn,
}

/// A link to a server that is not in the list, waiting for the person to
/// add the server or not. Studio contacts the server only to check whether
/// it has sign-in; it connects or trades a ticket only after the person
/// adds the server.
pub(super) struct UnknownServer {
    pub link: super::open::TargetLink,
    pub kind: LinkServer,
}

/// What opening a link does first: open the target with the server's
/// connection, ask the person to add the server, or check whether the
/// server has sign-in before asking.
#[derive(Debug, PartialEq)]
enum LinkStep {
    Open,
    Ask(LinkServer),
    Check,
}

fn link_step(known: bool, ticket: bool) -> LinkStep {
    match (known, ticket) {
        (true, _) => LinkStep::Open,
        (false, true) => LinkStep::Ask(LinkServer::Ticket),
        (false, false) => LinkStep::Check,
    }
}

/// A project's targets, with the channel stacks of each that has them.
#[derive(Clone, Default)]
struct TargetList {
    targets: Vec<Target>,
    stacked: Vec<StackedTarget>,
    /// Why the channel stacks were not listed, when the targets were.
    stacks_failed: Option<String>,
}

/// A project's targets, with what else the server lists channel stacks for
/// put first: a mosaic project's mosaic, which is no target of its own but
/// has stacks of the whole mosaic, one per filter. It is opened as a target
/// is.
fn with_what_else_has_stacks(targets: Vec<Target>, stacked: &[StackedTarget]) -> Vec<Target> {
    let others = stacked
        .iter()
        .filter(|stacks| !stacks.source_candidates.is_empty())
        .filter(|stacks| targets.iter().all(|target| target.id != stacks.target_id))
        .map(|stacks| Target {
            id: stacks.target_id,
            name: if stacks.target_name.is_empty() {
                "Mosaic".to_string()
            } else {
                stacks.target_name.clone()
            },
            accepted_count: 0,
        })
        .collect::<Vec<_>>();
    others.into_iter().chain(targets).collect()
}

/// Whether a target has stacks PSF Guard made and stacks WBPP made, so a
/// person can choose which a picture is opened from.
fn has_both_makers(stacks: &[servers::ChannelStack]) -> bool {
    stacks.iter().any(|stack| stack.wbpp) && stacks.iter().any(|stack| !stack.wbpp)
}

/// The panel's state.
pub(super) struct ServerPanel {
    pub open: bool,
    list: ServerList,
    address: String,
    address_focus: Option<FocusHandle>,
    connecting: Option<ConnectRun>,
    message: Option<String>,
    server: Option<String>,
    databases: Load<Vec<Database>>,
    database: Option<String>,
    projects: Load<Vec<Project>>,
    project: Option<i32>,
    targets: Load<TargetList>,
    target: Option<i32>,
    /// Which maker's stacks the chosen target is opened from, where it has
    /// stacks PSF Guard made and stacks WBPP made: `Some(true)` for WBPP's.
    /// `None` until a person chooses, which opens a picture from the maker
    /// it was opened from before, and a new one from PSF Guard's.
    pub(super) stacks_from_wbpp: Option<bool>,
    /// The chosen target's Studio documents on the server.
    documents: Load<Vec<DocumentSummary>>,
    document: Which,
    /// The chosen document's record, for its earlier revisions, and the
    /// document it is of.
    revisions: Load<DocumentRecord>,
    revisions_of: Option<String>,
    /// A document being fetched before its picture is prepared, with the
    /// token the preparing needs.
    pub fetching: Option<(super::open::TargetLink, Option<String>, Fetching, bool)>,
    /// A document whose stacks were registered anew, waiting for the person
    /// to open it with the new stacks or not.
    pub reframed: Option<(super::open::TargetLink, Which, bool)>,
    /// A target asked to open that has no channel stacks, waiting for the
    /// person to build them in PSF Guard or not.
    pub no_stacks: Option<super::open::TargetLink>,
    /// A link's ticket being traded, after the person added its server.
    pub trading: Option<(super::open::TargetLink, Load<servers::TokenAnswer>)>,
    /// A link with no ticket to a server Studio is not connected to, while
    /// Studio checks whether the server has sign-in.
    checking_link: Option<(super::open::TargetLink, Load<servers::AuthStatus>)>,
    /// A link to a server that is not in the list, waiting for the person
    /// to add the server or not.
    pub unknown_server: Option<UnknownServer>,
    /// A link to open once the connect under way finishes.
    open_after_connect: Option<super::open::TargetLink>,
}

impl Default for ServerPanel {
    fn default() -> Self {
        Self {
            open: false,
            list: ServerList::load(&ServerList::path()),
            address: String::new(),
            address_focus: None,
            connecting: None,
            message: None,
            server: None,
            databases: Load::Idle,
            database: None,
            projects: Load::Idle,
            project: None,
            targets: Load::Idle,
            target: None,
            stacks_from_wbpp: None,
            documents: Load::Idle,
            document: Which::Latest,
            revisions: Load::Idle,
            revisions_of: None,
            fetching: None,
            reframed: None,
            no_stacks: None,
            trading: None,
            checking_link: None,
            unknown_server: None,
            open_after_connect: None,
        }
    }
}

impl ServerPanel {
    /// A client for a server in the list, with its kept token.
    pub(super) fn client(&self, address: &str) -> Option<Client> {
        let record = self.list.find(address)?;
        let token = if record.signs_in {
            Some(kept_token(address)?)
        } else {
            None
        };
        Some(Client::new(address, token))
    }

    /// Every server in the list.
    pub(super) fn records(&self) -> &[ServerRecord] {
        &self.list.servers
    }

    pub(super) fn record(&self, address: &str) -> Option<ServerRecord> {
        self.list.find(address).cloned()
    }

    fn save_list(&mut self) {
        if let Err(error) = self.list.save(&ServerList::path()) {
            self.message = Some(format!("The server list was not saved: {error}"));
        }
    }

    /// Drops a target's listed documents and revisions, with any fetch of
    /// them under way, once another server, database or project is chosen.
    fn forget_documents(&mut self) {
        self.documents = Load::Idle;
        self.document = Which::Latest;
        self.revisions = Load::Idle;
        self.revisions_of = None;
    }

    pub(super) fn keep_server(&mut self, record: ServerRecord) {
        self.list.keep(record);
        self.save_list();
    }

    /// A failure as the panel words it, and what it changes: the token of
    /// the server that signed Studio out is deleted, whichever server is
    /// chosen now.
    fn take_failure(&mut self, origin: &Origin, failure: &Failure) -> String {
        if *failure == Failure::SignedOut {
            if origin.revokes(kept_token(&origin.address).as_deref()) {
                forget_token(&origin.address);
            }
            return format!(
                "Studio is signed out of {}: its connection was revoked or has expired. Choose \
                 Connect again.",
                origin.address
            );
        }
        failure.to_string()
    }
}

impl Studio {
    pub(super) fn toggle_server_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.servers.open = !self.servers.open;
        if self.servers.open {
            let focus = self
                .servers
                .address_focus
                .get_or_insert_with(|| cx.focus_handle())
                .clone();
            if self.servers.list.servers.is_empty() {
                focus.focus(window, cx);
            }
        }
    }

    /// Takes in what threads fetched or answered.
    pub(super) fn follow_servers(&mut self) {
        let panel = &mut self.servers;
        if let Some(run) = &panel.connecting {
            match run.state() {
                Connecting::Connected(record) => {
                    let address = record.address.clone();
                    panel.connecting = None;
                    panel.address.clear();
                    panel.message = Some(match &record.username {
                        Some(username) if record.saves_documents => {
                            format!("Connected to {address} as {username}.")
                        }
                        Some(username) => format!(
                            "Connected to {address} as {username}. The account is read-only, so \
                             documents are saved on this computer only."
                        ),
                        None => format!("Connected to {address}, which has no sign-in."),
                    });
                    panel.keep_server(record);
                    let link = panel
                        .open_after_connect
                        .take()
                        .filter(|link| link.server == address);
                    self.choose_server(address);
                    if let Some(link) = link {
                        self.servers.open = false;
                        let which = link.document.clone().map_or(Which::Latest, Which::Document);
                        self.open_server_document(link, which, false);
                    }
                    return;
                }
                Connecting::Failed(reason) => {
                    panel.connecting = None;
                    panel.open_after_connect = None;
                    panel.message = Some(reason);
                }
                _ => {}
            }
        }
        let failures = [
            panel.databases.follow_failure(),
            panel.projects.follow_failure(),
            panel.targets.follow_failure(),
            panel.documents.follow_failure(),
            panel.revisions.follow_failure(),
        ];
        if let Some((origin, failure)) = failures.into_iter().flatten().next() {
            let message = panel.take_failure(&origin, &failure);
            panel.message = Some(message);
        }
        self.follow_link_check();
        self.follow_link_ticket();
        self.follow_fetching();
    }

    fn choose_server(&mut self, address: String) {
        let panel = &mut self.servers;
        panel.database = None;
        panel.project = None;
        panel.target = None;
        panel.projects = Load::Idle;
        panel.targets = Load::Idle;
        panel.forget_documents();
        panel.databases = match panel.client(&address) {
            Some(client) => Load::start(Origin::of(&client), move || client.databases()),
            None => Load::Done(Err(Failure::SignedOut)),
        };
        panel.server = Some(address);
    }

    fn choose_database(&mut self, database: String) {
        let panel = &mut self.servers;
        let Some(client) = panel
            .server
            .as_deref()
            .and_then(|server| panel.client(server))
        else {
            return;
        };
        panel.project = None;
        panel.target = None;
        panel.targets = Load::Idle;
        panel.forget_documents();
        let id = database.clone();
        panel.projects = Load::start(Origin::of(&client), move || client.projects(&id));
        panel.database = Some(database);
    }

    fn choose_project(&mut self, project: i32) {
        let panel = &mut self.servers;
        let (Some(client), Some(database)) = (
            panel
                .server
                .as_deref()
                .and_then(|server| panel.client(server)),
            panel.database.clone(),
        ) else {
            return;
        };
        panel.target = None;
        panel.forget_documents();
        panel.targets = Load::start(Origin::of(&client), move || {
            let targets = client.targets(&database, project)?;
            // A project without channel stacks answers an empty list. A
            // sign-out or an unreachable server is reported rather than
            // shown as no stacks; any other failure of the stacks' list
            // leaves the targets listed, with a note.
            let (stacked, stacks_failed) =
                servers::listed_or_empty(client.stacked_targets(&database, project))?;
            Ok(TargetList {
                targets: with_what_else_has_stacks(targets, &stacked),
                stacked,
                stacks_failed,
            })
        });
        panel.project = Some(project);
    }

    fn choose_target(&mut self, target: i32) {
        let panel = &mut self.servers;
        let (Some(client), Some(database), Some(project)) = (
            panel
                .server
                .as_deref()
                .and_then(|server| panel.client(server)),
            panel.database.clone(),
            panel.project,
        ) else {
            return;
        };
        panel.target = Some(target);
        panel.stacks_from_wbpp = None;
        panel.document = Which::Latest;
        panel.revisions = Load::Idle;
        panel.revisions_of = None;
        panel.documents = Load::start(Origin::of(&client), move || {
            client.documents(&database, project, target)
        });
    }

    /// Chooses one of the target's documents, and lists its earlier
    /// revisions.
    fn choose_document(&mut self, id: String) {
        let panel = &mut self.servers;
        panel.document = Which::Document(id.clone());
        if panel.revisions_of.as_deref() == Some(id.as_str()) {
            return;
        }
        let (Some(client), Some(database)) = (
            panel
                .server
                .as_deref()
                .and_then(|server| panel.client(server)),
            panel.database.clone(),
        ) else {
            return;
        };
        let of = id.clone();
        panel.revisions = Load::start(Origin::of(&client), move || {
            client.document_record(&database, &of)
        });
        panel.revisions_of = Some(id);
    }

    /// Lists a target's documents again when the panel shows that target:
    /// a save may have added one.
    pub(super) fn refresh_documents_of(&mut self, (server, project, target): &(String, i32, i32)) {
        let panel = &self.servers;
        if panel.server.as_deref() == Some(server.as_str())
            && panel.project == Some(*project)
            && panel.target == Some(*target)
        {
            let which = panel.document.clone();
            self.choose_target(*target);
            self.servers.document = which;
        }
    }

    /// Resolves a conflict, as **Save as a copy** or **Open the newer
    /// version** does.
    pub(super) fn control_resolve_conflict(
        &mut self,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        if !self.server_save.conflict() {
            return Err("The picture has no conflict".to_string());
        }
        match params["keep"].as_str() {
            Some("copy") => self.save_as_copy(),
            Some("newer") => self.open_newer_version(),
            _ => return Err("`keep` is \"copy\" or \"newer\"".to_string()),
        }
        Ok(self.control_servers())
    }

    fn start_connect(&mut self) {
        let panel = &mut self.servers;
        match normal_address(&panel.address) {
            Ok(address) => {
                panel.message = servers::sends_in_the_clear(&address).then(|| {
                    format!(
                        "{address} uses plain HTTP: the token travels unencrypted. Use https:// \
                         when the server is on another network."
                    )
                });
                panel.connecting = Some(ConnectRun::start(address));
            }
            Err(reason) => panel.message = Some(reason),
        }
    }

    fn cancel_connect(&mut self) {
        if let Some(run) = self.servers.connecting.take() {
            run.cancel.store(true, Ordering::Relaxed);
        }
        self.servers.open_after_connect = None;
        self.servers.message = None;
    }

    /// Signs out of a server: its token is revoked on the server and deleted
    /// from the Keychain, and it leaves the list.
    fn sign_out(&mut self, address: String) {
        if let Some(client) = self.servers.client(&address) {
            // The server may be out of reach; the token goes from here
            // either way, and it expires on its own.
            std::thread::spawn(move || {
                let _ = client.disconnect();
            });
        }
        forget_token(&address);
        self.servers.list.remove(&address);
        self.servers.save_list();
        if self.servers.server.as_deref() == Some(address.as_str()) {
            self.servers.server = None;
            self.servers.databases = Load::Idle;
            self.servers.projects = Load::Idle;
            self.servers.targets = Load::Idle;
            self.servers.forget_documents();
        }
        self.servers.message = Some(format!("Signed out of {address}."));
    }

    /// Opens the chosen target's channel stacks.
    fn open_chosen_target(&mut self) {
        let panel = &self.servers;
        let (Some(server), Some(database), Some(project), Some(target)) = (
            panel.server.clone(),
            panel.database.clone(),
            panel.project,
            panel.target,
        ) else {
            return;
        };
        let which = panel.document.clone();
        self.servers.open = false;
        self.open_server_document(
            super::open::TargetLink {
                server,
                database,
                project,
                target,
                ticket: None,
                document: None,
            },
            which,
            false,
        );
    }

    /// The chosen target, as a link names it.
    fn chosen_target(&self) -> Option<super::open::TargetLink> {
        let panel = &self.servers;
        Some(super::open::TargetLink {
            server: panel.server.clone()?,
            database: panel.database.clone()?,
            project: panel.project?,
            target: panel.target?,
            ticket: None,
            document: None,
        })
    }

    /// The chosen target's name, once its project's targets are listed.
    fn chosen_target_name(&self) -> Option<String> {
        let chosen = self.servers.target?;
        self.servers
            .targets
            .done()?
            .targets
            .iter()
            .find(|target| target.id == chosen)
            .map(|target| target.name.clone())
    }

    /// Puts the open picture on the chosen target.
    fn save_picture_to_chosen(&mut self) {
        let Some(target) = self.chosen_target() else {
            return;
        };
        let name = self.chosen_target_name();
        match self.save_picture_to(&target, name.as_deref()) {
            Ok(()) => {
                self.servers.message =
                    Some("The picture is saved to the target as a new document.".to_string());
                self.servers.open = false;
            }
            Err(reason) => self.servers.message = Some(reason),
        }
    }

    /// A link to a server Studio is connected to opens with that
    /// connection. A link to a server that is not in the list opens only
    /// after the person adds the server: Studio asks before it trades the
    /// link's ticket or starts a code connect. A link without a ticket is
    /// checked first, so the question can say whether the server has
    /// sign-in.
    pub(super) fn open_link(&mut self, mut link: super::open::TargetLink) {
        match normal_address(&link.server) {
            Ok(address) => link.server = address,
            Err(reason) => {
                self.say(&format!("The link was not opened: {reason}"));
                return;
            }
        }
        if let Some(document) = &link.document
            && !super::server_documents::is_document_id(document)
        {
            self.say("The link was not opened: its document id is not one PSF Guard makes");
            return;
        }
        let known = self.servers.list.find(&link.server).cloned();
        match link_step(known.is_some(), link.ticket.is_some()) {
            LinkStep::Open => {
                let Some(record) = known else {
                    return;
                };
                let token = if record.signs_in {
                    kept_token(&record.address)
                } else {
                    None
                };
                if record.signs_in && token.is_none() {
                    self.servers.open = true;
                    self.servers.message = Some(format!(
                        "Studio is signed out of {}. Connect again, then open the target.",
                        record.address
                    ));
                    self.servers.address = record.address;
                    return;
                }
                let which = link.document.clone().map_or(Which::Latest, Which::Document);
                self.open_server_document(link, which, false);
            }
            LinkStep::Ask(kind) => {
                self.servers.unknown_server = Some(UnknownServer { link, kind });
                self.servers.open = true;
            }
            LinkStep::Check => {
                let client = Client::new(&link.server, None);
                let check = Load::start(Origin::of(&client), move || client.auth_status());
                self.servers.checking_link = Some((link, check));
                self.say("Checking the server the link came from…");
            }
        }
    }

    /// Takes in the check of a link's server that Studio is not connected
    /// to, and asks the person whether to add the server.
    fn follow_link_check(&mut self) {
        let Some((_, check)) = &mut self.servers.checking_link else {
            return;
        };
        if check.follow().is_none() {
            return;
        }
        let Some((link, Load::Done(status))) = self.servers.checking_link.take() else {
            return;
        };
        match status {
            Ok(status) => {
                let kind = if status.authentication_required {
                    LinkServer::SignsIn
                } else {
                    LinkServer::NoSignIn
                };
                self.servers.unknown_server = Some(UnknownServer { link, kind });
                self.servers.open = true;
            }
            Err(failure) => self.say(&format!("The link did not connect: {failure}")),
        }
    }

    /// The person added, or not, the server that a link came from. Only
    /// now does Studio trade the link's ticket or start a code connect.
    fn accept_unknown_server(&mut self, accept: bool) {
        let Some(UnknownServer { link, kind }) = self.servers.unknown_server.take() else {
            return;
        };
        if !accept {
            self.servers.open = false;
            return;
        }
        match kind {
            LinkServer::Ticket => {
                self.servers.open = false;
                let Some(ticket) = link.ticket.clone() else {
                    return;
                };
                let client = Client::new(&link.server, None);
                let name = computer_name();
                let trade = Load::start(Origin::of(&client), move || {
                    client.trade_ticket(&ticket, &name)
                });
                self.servers.trading = Some((link, trade));
                self.say("Connecting to the server the link came from…");
            }
            LinkServer::SignsIn => {
                self.cancel_connect();
                self.servers.address = link.server.clone();
                self.servers.open_after_connect = Some(link);
                self.start_connect();
            }
            LinkServer::NoSignIn => {
                self.servers.open = false;
                self.servers.keep_server(ServerRecord {
                    address: link.server.clone(),
                    signs_in: false,
                    username: None,
                    saves_documents: true,
                    expires_at: None,
                });
                let which = link.document.clone().map_or(Which::Latest, Which::Document);
                self.open_server_document(link, which, false);
            }
        }
    }

    /// Takes in the trade of a link's ticket, which starts only after the
    /// person added the link's server, and opens the target.
    fn follow_link_ticket(&mut self) {
        let Some((_, trade)) = &mut self.servers.trading else {
            return;
        };
        if trade.follow().is_none() {
            return;
        }
        let Some((link, Load::Done(answer))) = self.servers.trading.take() else {
            return;
        };
        let answer = match answer {
            Ok(answer) => answer,
            Err(failure) => {
                self.say(&format!("The link did not connect: {failure}"));
                return;
            }
        };
        let (true, Some(token)) = (answer.status == "approved", answer.token) else {
            self.say("The link's ticket has expired. Click Open in PSF Studio in PSF Guard again.");
            return;
        };
        if let Err(reason) = keep_token(&link.server, &token) {
            // Studio cannot keep the token the server made for this
            // ticket, so the token is revoked: it would otherwise stay
            // valid on the server with nothing holding it.
            let client = Client::new(&link.server, Some(token));
            std::thread::spawn(move || {
                let _ = client.disconnect();
            });
            self.say(&format!("The link did not connect: {reason}"));
            return;
        }
        let address = link.server.clone();
        let message = match &answer.username {
            Some(username) => format!("Connected to {address} as {username}."),
            None => format!("Connected to {address}."),
        };
        self.servers.keep_server(ServerRecord {
            address,
            signs_in: true,
            username: answer.username,
            saves_documents: answer.saves_documents.unwrap_or(false),
            expires_at: answer.expires_at,
        });
        self.say(&message);
        let which = link.document.clone().map_or(Which::Latest, Which::Document);
        self.open_server_document(link, which, false);
    }

    fn panel_button(
        label: impl Into<SharedString>,
        id: impl Into<gpui::ElementId>,
        enabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let button = div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(CONTROL))
            .child(label.into());
        if enabled {
            button
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    action(this, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }))
        } else {
            button.text_color(rgb(QUIET))
        }
    }

    fn panel_row(
        id: impl Into<gpui::ElementId>,
        chosen: bool,
        title: impl Into<SharedString>,
        detail: Option<String>,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .px_2()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .when(chosen, |row| row.bg(rgb(SELECTED)))
            .child(div().child(title.into()))
            .when_some(detail, |row, detail| row.child(Self::note(detail)))
            .on_click(cx.listener(move |this, _, _, cx| {
                action(this);
                cx.stop_propagation();
                cx.notify();
            }))
    }

    fn panel_column(
        id: &'static str,
        heading: &'static str,
        rows: Vec<gpui::AnyElement>,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_1()
            .min_w(px(160.0))
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .p_2()
            .border_l_1()
            .border_color(rgb(CONTROL))
            .child(Self::heading(heading))
            .children(rows)
    }

    /// Rows for a list being fetched: its items, or why there are none.
    fn load_rows<T>(
        load: &Load<Vec<T>>,
        empty: &str,
        mut row: impl FnMut(&T) -> gpui::AnyElement,
    ) -> Vec<gpui::AnyElement> {
        match load {
            Load::Idle => Vec::new(),
            Load::Loading(..) => vec![Self::note("Loading…").into_any_element()],
            Load::Done(Err(_)) => vec![Self::note("Not loaded").into_any_element()],
            Load::Done(Ok(items)) if items.is_empty() => {
                vec![Self::note(empty.to_string()).into_any_element()]
            }
            Load::Done(Ok(items)) => items.iter().map(&mut row).collect(),
        }
    }

    fn address_field(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focus = self
            .servers
            .address_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let text = self.servers.address.clone();
        let focused = focus.is_focused(window);
        div()
            .id("server-address")
            .track_focus(&focus)
            .px_2()
            .py_1()
            .rounded_sm()
            .bg(rgb(CONTROL))
            .border_1()
            .border_color(rgb(if focused { SELECTED } else { CONTROL }))
            .cursor_text()
            .child(if text.is_empty() {
                div()
                    .text_color(rgb(QUIET))
                    .child("Server address, such as localhost:3000")
            } else {
                div().child(format!("{text}{}", if focused { "▏" } else { "" }))
            })
            .on_click(cx.listener(move |_, _, window, cx| {
                focus.focus(window, cx);
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let keystroke = &event.keystroke;
                let field = &mut this.servers.address;
                if keystroke.modifiers.secondary(cx) && keystroke.key == "v" {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        field.push_str(text.trim());
                    }
                } else if keystroke.modifiers.secondary(cx) && keystroke.key == "c" {
                    cx.write_to_clipboard(ClipboardItem::new_string(field.clone()));
                } else if keystroke.key == "backspace" {
                    if keystroke.modifiers.alt || keystroke.modifiers.secondary(cx) {
                        field.clear();
                    } else {
                        field.pop();
                    }
                } else if keystroke.key == "enter" {
                    if this.servers.connecting.is_none() {
                        this.start_connect();
                    }
                } else if keystroke.key == "escape" {
                    this.servers.open = false;
                } else if !keystroke.modifiers.secondary(cx)
                    && !keystroke.modifiers.control
                    && let Some(typed) = &keystroke.key_char
                {
                    field.push_str(typed);
                } else {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
    }

    /// The panel, over the canvas, when it is open.
    pub(super) fn server_panel(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        if !self.servers.open {
            return None;
        }
        let card = if self.servers.unknown_server.is_some() {
            self.unknown_server_card(cx)
        } else if self.servers.reframed.is_some() {
            self.reframed_card(cx)
        } else if self.servers.no_stacks.is_some() {
            self.no_stacks_card(cx)
        } else {
            self.browse_card(window, cx)
        };
        Some(
            div()
                .id("server-panel-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x0000_0099))
                .on_click(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .child(card)
                .into_any_element(),
        )
    }

    fn reframed_card(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .w(px(520.0))
            .p_4()
            .rounded_md()
            .bg(rgb(PANE))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Open this document with the new stacks?"),
            )
            .child(Self::note(super::server_documents::REFRAMED))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Self::panel_button(
                        "Open with the new stacks",
                        "reframed-open",
                        true,
                        cx,
                        |this, _, _| {
                            if let Some((target, which, discard)) = this.servers.reframed.take() {
                                this.servers.open = false;
                                this.open_server_document_with(target, which, discard, true);
                            }
                        },
                    ))
                    .child(Self::panel_button(
                        "Cancel",
                        "reframed-cancel",
                        true,
                        cx,
                        |this, _, _| {
                            this.servers.reframed = None;
                        },
                    )),
            )
            .into_any_element()
    }

    /// Asks the person to build a target's channel stacks in PSF Guard,
    /// since Studio opens a target from them.
    fn no_stacks_card(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        div()
            .w(px(520.0))
            .p_4()
            .rounded_md()
            .bg(rgb(PANE))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("This target has no channel stacks yet"),
            )
            .child(Self::note(NO_STACKS))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Self::panel_button(
                        "Build stacks in PSF Guard",
                        "no-stacks-build",
                        true,
                        cx,
                        |this, _, _| {
                            if let Some(target) = this.servers.no_stacks.take() {
                                this.servers.open = false;
                                open_in_browser(&servers::stacks_page_url(
                                    &target.server,
                                    &target.database,
                                    target.project,
                                    target.target,
                                ));
                            }
                        },
                    ))
                    .child(Self::panel_button(
                        "Cancel",
                        "no-stacks-cancel",
                        true,
                        cx,
                        |this, _, _| {
                            this.servers.no_stacks = None;
                        },
                    )),
            )
            .into_any_element()
    }

    /// Asks the person whether to add the server that a link came from.
    fn unknown_server_card(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let Some(unknown) = &self.servers.unknown_server else {
            return div().into_any_element();
        };
        let address = unknown.link.server.clone();
        let kind = unknown.kind;
        div()
            .w(px(460.0))
            .p_4()
            .rounded_md()
            .bg(rgb(PANE))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(format!("Add {address} to PSF Studio?")),
            )
            .child(Self::note(unknown_server_note(&address, kind)))
            .when(servers::sends_in_the_clear(&address), |card| {
                card.child(Self::note(match kind {
                    LinkServer::NoSignIn => {
                        "The server uses plain HTTP, so documents travel unencrypted."
                    }
                    LinkServer::Ticket | LinkServer::SignsIn => {
                        "The server uses plain HTTP, so the token and documents travel \
                         unencrypted."
                    }
                }))
            })
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(Self::panel_button(
                        "Add and open",
                        "unknown-server-accept",
                        true,
                        cx,
                        |this, _, _| this.accept_unknown_server(true),
                    ))
                    .child(Self::panel_button(
                        "Cancel",
                        "unknown-server-cancel",
                        true,
                        cx,
                        |this, _, _| this.accept_unknown_server(false),
                    )),
            )
            .into_any_element()
    }

    fn browse_card(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let panel = &self.servers;
        let chosen_server = panel.server.clone();
        let server_rows: Vec<gpui::AnyElement> = panel
            .list
            .servers
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let address = record.address.clone();
                let detail = match (&record.username, record.signs_in) {
                    (Some(username), _) if record.saves_documents => Some(username.clone()),
                    (Some(username), _) => Some(format!("{username}, read-only")),
                    (None, false) => Some("No sign-in".to_string()),
                    (None, true) => None,
                };
                Self::panel_row(
                    ("server", index),
                    chosen_server.as_deref() == Some(address.as_str()),
                    record.address.clone(),
                    detail,
                    cx,
                    move |this| this.choose_server(address.clone()),
                )
                .into_any_element()
            })
            .collect();
        let connecting = panel.connecting.as_ref().map(ConnectRun::state);
        let connect_block = match connecting {
            Some(Connecting::Waiting { code, approve_url }) => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(Self::note(
                    "Allow Studio on the page that opened in your browser. Check that it shows \
                     this code:",
                ))
                .child(
                    div()
                        .text_xl()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(code),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(Self::panel_button(
                            "Open the page again",
                            "connect-reopen",
                            true,
                            cx,
                            move |_, _, _| open_in_browser(&approve_url),
                        ))
                        .child(Self::panel_button(
                            "Cancel",
                            "connect-cancel",
                            true,
                            cx,
                            |this, _, _| this.cancel_connect(),
                        )),
                ),
            Some(_) => div()
                .flex()
                .gap_2()
                .items_center()
                .child(Self::note("Connecting…"))
                .child(Self::panel_button(
                    "Cancel",
                    "connect-cancel",
                    true,
                    cx,
                    |this, _, _| this.cancel_connect(),
                )),
            None => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(self.address_field(window, cx))
                .child(Self::panel_button(
                    "Connect",
                    "connect",
                    true,
                    cx,
                    |this, _, _| this.start_connect(),
                )),
        };
        let panel = &self.servers;
        let chosen_database = panel.database.clone();
        let database_rows = Self::load_rows(&panel.databases, "No databases", |database| {
            let id = database.id.clone();
            Self::panel_row(
                SharedString::from(format!("database-{id}")),
                chosen_database.as_deref() == Some(id.as_str()),
                database.name.clone(),
                None,
                cx,
                move |this| this.choose_database(id.clone()),
            )
            .into_any_element()
        });
        let chosen_project = panel.project;
        let project_rows = Self::load_rows(&panel.projects, "No projects", |project| {
            let id = project.id;
            Self::panel_row(
                ("project", id as usize),
                chosen_project == Some(id),
                project.display_name.clone(),
                None,
                cx,
                move |this| this.choose_project(id),
            )
            .into_any_element()
        });
        let chosen_target = panel.target;
        let TargetList {
            targets,
            stacked,
            stacks_failed,
        } = panel.targets.done().cloned().unwrap_or_default();
        let no_stacks = if stacks_failed.is_some() {
            "Channel stacks not listed"
        } else {
            "No channel stacks yet"
        };
        let target_rows: Vec<gpui::AnyElement> = match &panel.targets {
            Load::Done(Ok(_)) if targets.is_empty() => {
                vec![Self::note("No targets").into_any_element()]
            }
            Load::Done(Ok(_)) => stacks_failed
                .iter()
                .map(|reason| {
                    Self::note(format!("The channel stacks were not listed: {reason}"))
                        .into_any_element()
                })
                .chain(targets.iter().map(|target| {
                    let id = target.id;
                    let stacks = stacked.iter().find(|stacked| stacked.target_id == id);
                    let detail = stacks
                        .filter(|stacks| !stacks.source_candidates.is_empty())
                        .map_or_else(
                            || no_stacks.to_string(),
                            |stacks| {
                                stacks
                                    .source_candidates
                                    .iter()
                                    .map(|stack| {
                                        format!("{} {}", stack.filter_name, stack.accepted_frames)
                                    })
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            },
                        );
                    Self::panel_row(
                        ("target", id as usize),
                        chosen_target == Some(id),
                        target.name.clone(),
                        Some(detail),
                        cx,
                        move |this| this.choose_target(id),
                    )
                    .into_any_element()
                }))
                .collect(),
            Load::Idle => Vec::new(),
            Load::Loading(..) => vec![Self::note("Loading…").into_any_element()],
            Load::Done(Err(_)) => vec![Self::note("Not loaded").into_any_element()],
        };
        // A target with stacks of both makers offers the choice. PSF Guard's
        // are opened unless WBPP's are chosen.
        let from_wbpp = panel.stacks_from_wbpp;
        let maker_rows: Vec<gpui::AnyElement> = chosen_target
            .and_then(|id| stacked.iter().find(|stacks| stacks.target_id == id))
            .filter(|stacks| has_both_makers(&stacks.source_candidates))
            .map(|_| {
                [
                    (false, "Stacks PSF Guard made", "maker-psf-guard"),
                    (true, "Stacks WBPP made", "maker-wbpp"),
                ]
                .into_iter()
                .map(|(wbpp, title, id)| {
                    Self::panel_row(
                        id,
                        from_wbpp.unwrap_or(false) == wbpp,
                        title,
                        Some(
                            if wbpp {
                                "PixInsight's WBPP stacks, which PSF Guard read in"
                            } else {
                                "The stacks PSF Guard built from the frames"
                            }
                            .to_string(),
                        ),
                        cx,
                        move |this| this.servers.stacks_from_wbpp = Some(wbpp),
                    )
                    .into_any_element()
                })
                .collect()
            })
            .unwrap_or_default();
        let chosen_document = panel.document.clone();
        let mut document_rows = vec![Self::panel_row(
            "document-new",
            chosen_document == Which::New,
            "New document",
            Some("From PSF Guard's flow".to_string()),
            cx,
            |this| this.servers.document = Which::New,
        )
        .into_any_element()];
        let latest = panel
            .documents
            .done()
            .and_then(|documents| documents.first().map(|d| d.id.clone()));
        let now = unix_now();
        let earlier = panel
            .revisions
            .done()
            .filter(|record| panel.revisions_of.as_deref() == Some(record.id.as_str()));
        let mut revision_rows: Vec<(String, gpui::AnyElement)> = Vec::new();
        if let Some(record) = earlier {
            let id = record.id.clone();
            for entry in record.revisions.iter().rev().skip(1).take(EARLIER_SHOWN) {
                let revision = entry.revision;
                let chosen = chosen_document == Which::Revision(id.clone(), revision);
                let of = id.clone();
                revision_rows.push((
                    id.clone(),
                    Self::panel_row(
                        SharedString::from(format!("revision-{id}-{revision}")),
                        chosen,
                        format!("Revision {revision}"),
                        Some(saved_words(
                            &entry.saved_by,
                            entry.saved_from.as_deref(),
                            entry.saved_at,
                            now,
                        )),
                        cx,
                        move |this| this.servers.document = Which::Revision(of.clone(), revision),
                    )
                    .pl_5()
                    .into_any_element(),
                ));
            }
        }
        document_rows.extend(Self::load_rows(&panel.documents, "", |document| {
            let id = document.id.clone();
            let chosen = match &chosen_document {
                Which::Document(chosen) => *chosen == id,
                Which::Latest => latest.as_deref() == Some(id.as_str()),
                Which::New | Which::Revision(..) => false,
            };
            let mut detail = format!(
                "Revision {}, {}",
                document.revision,
                saved_words(
                    &document.saved_by,
                    document.saved_from.as_deref(),
                    document.saved_at,
                    now,
                )
            );
            if let Some(other) = document.saved_from.as_deref()
                && other != servers::this_computer()
                && now - document.saved_at < RECENT_SECONDS
            {
                detail.push_str(&format!(". It may still be open in PSF Studio on {other}."));
            }
            let open = id.clone();
            Self::panel_row(
                SharedString::from(format!("document-{id}")),
                chosen,
                crate::studio_model::shown_name(&document.name).to_string(),
                Some(detail),
                cx,
                move |this| this.choose_document(open.clone()),
            )
            .into_any_element()
        }));
        // Each chosen document's earlier revisions sit beneath it.
        if !revision_rows.is_empty()
            && let Some(at) = panel.documents.done().and_then(|documents| {
                documents.iter().position(|document| {
                    Some(&document.id) == revision_rows.first().map(|(id, _)| id)
                })
            })
        {
            // The New document row comes first.
            let place = at + 2;
            let rows: Vec<gpui::AnyElement> =
                revision_rows.into_iter().map(|(_, row)| row).collect();
            let place = place.min(document_rows.len());
            document_rows.splice(place..place, rows);
        }
        let target_has_stacks = chosen_target.is_some_and(|id| {
            stacked
                .iter()
                .any(|stacks| stacks.target_id == id && !stacks.source_candidates.is_empty())
        });
        // A target without stacks lists how to make them first.
        if !target_has_stacks
            && panel.targets.done().is_some()
            && let (Some(target), Some(server), Some(database), Some(project)) = (
                chosen_target,
                panel.server.clone(),
                panel.database.clone(),
                panel.project,
            )
        {
            let url = servers::stacks_page_url(&server, &database, project, target);
            document_rows.insert(
                0,
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pb_2()
                    .child(Self::note(
                        "No channel stacks yet. Studio opens a target from its stacks.".to_string(),
                    ))
                    .child(Self::panel_button(
                        "Build stacks in PSF Guard",
                        "documents-build-stacks",
                        true,
                        cx,
                        move |_, _, _| open_in_browser(&url),
                    ))
                    .into_any_element(),
            );
        }
        let can_open = target_has_stacks && !self.is_running();
        // A picture opened from files can go to the chosen target.
        let can_save_picture = chosen_target.is_some()
            && self.document_path().is_some()
            && !self.server_save.linked()
            && chosen_server
                .as_deref()
                .and_then(|server| self.servers.record(server))
                .is_some_and(|record| record.saves_documents);
        let signed_out = chosen_server.as_ref().is_some_and(|server| {
            self.servers.databases.failure() == Some(&Failure::SignedOut)
                && self.servers.list.find(server).is_some()
        });
        let message = self.servers.message.clone();
        div()
            .w(px(1100.0))
            .h(px(620.0))
            .rounded_md()
            .bg(rgb(PANE))
            .text_color(rgb(TEXT))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rgb(CONTROL))
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("PSF Guard"),
                    )
                    .child(Self::panel_button(
                        "Close",
                        "servers-close",
                        true,
                        cx,
                        |this, _, _| this.servers.open = false,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("servers")
                            .w(px(260.0))
                            .flex_none()
                            .h_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .p_2()
                            .child(Self::heading("Servers"))
                            .children(server_rows)
                            .when(self.servers.list.servers.is_empty(), |column| {
                                column.child(Self::note("No servers yet."))
                            })
                            .when_some(chosen_server.clone(), |column, server| {
                                column.child(
                                    div()
                                        .flex()
                                        .gap_2()
                                        .pt_1()
                                        .when(signed_out, |row| {
                                            let again = server.clone();
                                            row.child(Self::panel_button(
                                                "Connect again",
                                                "server-again",
                                                true,
                                                cx,
                                                move |this, _, _| {
                                                    this.servers.address = again.clone();
                                                    this.start_connect();
                                                },
                                            ))
                                        })
                                        .child(Self::panel_button(
                                            "Sign out",
                                            "server-sign-out",
                                            true,
                                            cx,
                                            move |this, _, _| this.sign_out(server.clone()),
                                        )),
                                )
                            })
                            .child(Self::heading("Connect to a server"))
                            .child(connect_block),
                    )
                    .child(Self::panel_column("databases", "Databases", database_rows))
                    .child(Self::panel_column("projects", "Projects", project_rows))
                    .child(Self::panel_column("targets", "Targets", target_rows))
                    .when(chosen_target.is_some(), |columns| {
                        columns.child(Self::panel_column("documents", "Documents", document_rows))
                    })
                    .when(!maker_rows.is_empty(), |columns| {
                        columns.child(Self::panel_column("stacks", "Stacks", maker_rows))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rgb(CONTROL))
                    .child(
                        div()
                            .flex_1()
                            .child(Self::note(message.unwrap_or_default())),
                    )
                    .child(Self::panel_button(
                        "Save this picture to the target",
                        "servers-save-picture",
                        can_save_picture,
                        cx,
                        |this, _, _| this.save_picture_to_chosen(),
                    ))
                    .child(
                        Self::panel_button("Open", "servers-open", can_open, cx, |this, _, _| {
                            this.open_chosen_target()
                        })
                        .when(can_open, Self::action),
                    ),
            )
            .into_any_element()
    }
}

/// The control socket's view of the panel, for `psf-studio-mcp`.
impl Studio {
    /// The servers, the connect under way, and what is chosen and listed.
    pub(super) fn control_servers(&self) -> serde_json::Value {
        use serde_json::json;
        let panel = &self.servers;
        let connecting = panel.connecting.as_ref().map(|run| match run.state() {
            Connecting::Checking => json!({ "state": "checking" }),
            Connecting::Waiting { code, approve_url } => {
                json!({ "state": "waiting", "code": code, "approve_url": approve_url })
            }
            Connecting::Connected(record) => json!({ "state": "connected", "server": record }),
            Connecting::Failed(reason) => json!({ "state": "failed", "reason": reason }),
        });
        let listed = |failure: Option<&Failure>, value: serde_json::Value| match failure {
            Some(failure) => json!({ "error": failure.to_string() }),
            None => value,
        };
        json!({
            "open": panel.open,
            "servers": panel.list.servers,
            "connecting": connecting,
            "message": panel.message,
            "server": panel.server,
            "databases": listed(
                panel.databases.failure(),
                json!(panel.databases.done().map(|list| list
                    .iter()
                    .map(|database| json!({ "id": database.id, "name": database.name }))
                    .collect::<Vec<_>>()))
            ),
            "database": panel.database,
            "projects": listed(
                panel.projects.failure(),
                json!(panel.projects.done().map(|list| list
                    .iter()
                    .map(|project| json!({ "id": project.id, "name": project.display_name }))
                    .collect::<Vec<_>>()))
            ),
            "project": panel.project,
            "targets": listed(
                panel.targets.failure(),
                json!(panel.targets.done().map(|TargetList { targets, stacked, .. }| targets
                    .iter()
                    .map(|target| {
                        let channels: Vec<_> = stacked
                            .iter()
                            .find(|stacks| stacks.target_id == target.id)
                            .map(|stacks| {
                                stacks
                                    .source_candidates
                                    .iter()
                                    .map(|stack| stack.filter_name.clone())
                                    .collect()
                            })
                            .unwrap_or_default();
                        json!({ "id": target.id, "name": target.name, "channels": channels })
                    })
                    .collect::<Vec<_>>()))
            ),
            "target": panel.target,
            "documents": listed(
                panel.documents.failure(),
                json!(panel.documents.done().map(|list| list
                    .iter()
                    .map(|document| json!({
                        "id": document.id,
                        "name": document.name,
                        "revision": document.revision,
                        "saved_by": document.saved_by,
                        "saved_from": document.saved_from,
                    }))
                    .collect::<Vec<_>>()))
            ),
            "document": match &panel.document {
                Which::Latest => json!("latest"),
                Which::New => json!("new"),
                Which::Document(id) => json!(id),
                Which::Revision(id, revision) => json!({ "id": id, "revision": revision }),
            },
            "revisions": panel.revisions.done().map(|record| json!({
                "id": record.id,
                "revisions": record
                    .revisions
                    .iter()
                    .map(|entry| json!({
                        "revision": entry.revision,
                        "saved_by": entry.saved_by,
                        "saved_from": entry.saved_from,
                        "saved_at": entry.saved_at,
                    }))
                    .collect::<Vec<_>>(),
            })),
            "no_stacks": panel.no_stacks.as_ref().map(|target| json!({
                "target": target.target,
                "build_url": servers::stacks_page_url(
                    &target.server,
                    &target.database,
                    target.project,
                    target.target,
                ),
            })),
            "picture_on_server": self.server_save.linked(),
            "save_state": self.server_save_line(),
            // A newer revision the server has, as the top bar says it.
            "newer_revision": self.newer_revision_line(),
        })
    }

    /// Puts the open picture on the chosen target, as **Save this picture
    /// to the target** does.
    pub(super) fn control_save_picture(&mut self) -> Result<serde_json::Value, String> {
        let target = self
            .chosen_target()
            .ok_or_else(|| "No target is chosen".to_string())?;
        let name = self.chosen_target_name();
        self.save_picture_to(&target, name.as_deref())?;
        Ok(self.control_servers())
    }

    /// Opens the panel and connects to `address`, as typing it and choosing
    /// Connect does.
    pub(super) fn control_connect(&mut self, address: &str) -> serde_json::Value {
        self.servers.open = true;
        self.servers.address = address.to_string();
        self.start_connect();
        self.control_servers()
    }

    /// Chooses a server, a database, a project and a target, as clicking
    /// them does. Each is chosen only when it is given; a database, project
    /// or target is chosen once its list has loaded.
    pub(super) fn control_browse(
        &mut self,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        if let Some(server) = params["server"].as_str() {
            let address = normal_address(server)?;
            if self.servers.list.find(&address).is_none() {
                return Err(format!("Studio is not connected to {address}"));
            }
            self.servers.open = true;
            self.choose_server(address);
        }
        if let Some(database) = params["database"].as_str() {
            self.choose_database(database.to_string());
        }
        if let Some(project) = params["project"].as_i64() {
            self.choose_project(project as i32);
        }
        if let Some(target) = params["target"].as_i64() {
            self.choose_target(target as i32);
        }
        // After the target, which forgets the choice of the one before.
        if let Some(wbpp) = params["wbpp"].as_bool() {
            self.servers.stacks_from_wbpp = Some(wbpp);
        }
        match params["document"].as_str() {
            Some("latest") => self.servers.document = Which::Latest,
            Some("new") => self.servers.document = Which::New,
            Some(id) => {
                self.choose_document(id.to_string());
                if let Some(revision) = params["revision"].as_u64() {
                    self.servers.document = Which::Revision(id.to_string(), revision as u32);
                }
            }
            None => {}
        }
        Ok(self.control_servers())
    }

    /// Signs out of a server, as **Sign out** does.
    pub(super) fn control_sign_out(&mut self, address: &str) -> Result<serde_json::Value, String> {
        let address = normal_address(address)?;
        if self.servers.list.find(&address).is_none() {
            return Err(format!("Studio is not connected to {address}"));
        }
        self.sign_out(address);
        Ok(self.control_servers())
    }

    /// Opens the chosen target, as **Open** does.
    pub(super) fn control_open_server_target(&mut self) -> Result<serde_json::Value, String> {
        if self.servers.target.is_none() {
            return Err("No target is chosen".to_string());
        }
        if self.is_running() {
            return Err("A picture is being prepared or tools are running".to_string());
        }
        self.open_chosen_target();
        Ok(serde_json::json!({ "opening": true }))
    }
}

/// The question's explanation of what adding a link's server does.
fn unknown_server_note(address: &str, kind: LinkServer) -> String {
    let what = match kind {
        LinkServer::Ticket => {
            format!("Studio connects to {address} with the PSF Guard account that made the link.")
        }
        LinkServer::SignsIn => "This server has sign-in. Studio shows a code to allow in \
                                the browser, then opens the target."
            .to_string(),
        LinkServer::NoSignIn => "This server has no sign-in, so anyone who can reach it can \
                                 read and change its documents."
            .to_string(),
    };
    format!(
        "A PSF Guard link opens a target on {address}, a server Studio is not connected to. \
         {what} Add the server only if you opened the link yourself and you know the server."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mosaic project's mosaic has channel stacks and is no target of
    /// the project: it is listed first, by the name the server gives it,
    /// so it can be chosen and opened as a target is.
    #[test]
    fn a_mosaic_with_stacks_is_listed_before_the_targets() {
        let target = |id: i32, name: &str| Target {
            id,
            name: name.to_string(),
            accepted_count: 0,
        };
        let stacked = |id: i32, name: &str, stacks: usize| StackedTarget {
            target_id: id,
            target_name: name.to_string(),
            source_candidates: vec![Default::default(); stacks],
            comet_candidates: Vec::new(),
        };
        let listed = with_what_else_has_stacks(
            vec![target(4, "Panel 1"), target(5, "Panel 2")],
            &[
                stacked(4, "Panel 1", 3),
                stacked(-21, "Heart and Soul mosaic", 3),
                // Listed with no stacks: nothing to open.
                stacked(-22, "Empty", 0),
            ],
        );
        let names: Vec<(i32, &str)> = listed
            .iter()
            .map(|target| (target.id, target.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [
                (-21, "Heart and Soul mosaic"),
                (4, "Panel 1"),
                (5, "Panel 2")
            ]
        );
        // A project with no mosaic lists its targets as before.
        let plain = with_what_else_has_stacks(vec![target(4, "M 31")], &[stacked(4, "M 31", 3)]);
        assert_eq!(plain.len(), 1);
    }

    #[test]
    fn an_origin_is_shown_without_its_token() {
        let origin = Origin {
            address: "http://astro.example:3000".to_string(),
            token: Some("a-secret-token".to_string()),
        };
        let shown = format!("{origin:?}");
        assert!(shown.contains("astro.example"), "{shown}");
        assert!(!shown.contains("a-secret-token"), "{shown}");
    }

    #[test]
    fn a_link_to_a_server_not_in_the_list_asks_before_it_connects() {
        // A known server opens with its connection, ticket or not.
        assert_eq!(link_step(true, true), LinkStep::Open);
        assert_eq!(link_step(true, false), LinkStep::Open);
        // A ticket is not traded until the person adds the server.
        assert_eq!(link_step(false, true), LinkStep::Ask(LinkServer::Ticket));
        // A link without a ticket is only checked for sign-in; the check
        // leads to the question, never to a connect.
        assert_eq!(link_step(false, false), LinkStep::Check);
        for kind in [
            LinkServer::Ticket,
            LinkServer::SignsIn,
            LinkServer::NoSignIn,
        ] {
            let note = unknown_server_note("https://guard.example", kind);
            assert!(note.contains("https://guard.example"), "{note}");
            assert!(note.contains("Add the server only if"), "{note}");
        }
    }

    #[test]
    fn a_save_reads_as_how_long_ago_it_was() {
        assert_eq!(ago(1000, 1030), "just now");
        assert_eq!(ago(1000, 1000 + 60), "1 minute ago");
        assert_eq!(ago(1000, 1000 + 7 * 60), "7 minutes ago");
        assert_eq!(ago(0, 2 * 3600 + 5), "2 hours ago");
        assert_eq!(ago(0, 86_400 * 3), "3 days ago");
        // A clock behind the server's reads as now, not the future.
        assert_eq!(ago(2000, 1000), "just now");
        assert_eq!(
            saved_words("ana", Some("Observatory Mac"), 0, 120),
            "saved by ana from Observatory Mac 2 minutes ago"
        );
        assert_eq!(saved_words("ana", None, 0, 10), "saved by ana just now");
        assert_eq!(
            saved_words("this computer", Some("Observatory Mac"), 0, 10),
            "saved from Observatory Mac just now"
        );
    }

    fn origin(address: &str, token: Option<&str>) -> Origin {
        Origin {
            address: address.to_string(),
            token: token.map(str::to_string),
        }
    }

    /// Follows a load until it finishes, and returns the server it was
    /// made to.
    fn finish<T: Send + 'static>(load: &mut Load<T>) -> Option<Origin> {
        for _ in 0..200 {
            if let Some(origin) = load.follow() {
                return Some(origin);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn a_load_takes_in_its_result_once() {
        let from = origin("http://a.local", None);
        let mut load = Load::start(from.clone(), || Ok::<_, Failure>(vec![1, 2]));
        assert_eq!(finish(&mut load), Some(from));
        assert_eq!(load.done(), Some(&vec![1, 2]));
        assert!(load.follow().is_none());
    }

    #[test]
    fn a_sign_out_is_taken_for_the_server_the_load_was_made_to() {
        // A load started for server A finishes after server B was chosen:
        // its failure comes with A's address and token, not B's.
        let a = origin("https://a.example", Some("psfg_a"));
        let mut load = Load::start(a.clone(), || Err::<Vec<i32>, _>(Failure::SignedOut));
        let (from, failure) = loop {
            if let Some(found) = load.follow_failure() {
                break found;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(from, a);
        assert_eq!(failure, Failure::SignedOut);
        // A's token is deleted only while it is the one the load sent.
        assert!(a.revokes(Some("psfg_a")));
        assert!(!a.revokes(Some("psfg_new")));
        assert!(!a.revokes(None));
        assert!(!origin("http://b.local", None).revokes(None));
    }
}
