//! A picture's document on a PSF Guard server: opening one, and saving it
//! back as it is edited.
//!
//! A picture opened from a server target is linked to a document there. The
//! link sits beside the picture's document, in `<name>.server.json`: the
//! server, database, project and target, the document's id and the revision
//! this computer last saved or opened, and a hash of the text it sent.
//!
//! Studio saves the document on this computer as it does without a server.
//! A few seconds after edits stop, it also saves a new revision to the
//! server, with the files its file layers show.
//! When the server cannot be reached, it keeps saving here and tries again
//! later; it sends only the newest text. When another computer saved first,
//! Studio keeps this computer's edits and offers **Save as a copy** or
//! **Open the newer version**.
//!
//! A picture can also be changed on the server while it is open here: PSF
//! Guard's web page saves revisions of its own. When the window comes to
//! the front, and every minute while it is there, Studio asks the server
//! for the picture's newest revision. When it is newer than the one this
//! computer has, the top bar says who saved it, **Changed in PSF Guard by
//! ana** for a save from the web page, with **Open the newer version**.
//! Studio never replaces an open picture by itself.
//!
//! The server keeps none of what Studio computes from the document: the
//! tile store, stacks and tool results are made again on each computer.

use super::servers::{
    kept_token, stacks_changed, Client, DocumentRecord, Failure, FileUse, SaveFailure,
    ServerRecord, StacksChanged,
};
use super::Studio;
use crate::studio_model::Document;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long edits must stop before a save goes to the server.
const SETTLE: Duration = Duration::from_secs(5);
/// How often Studio asks the server for the open picture's newest revision
/// while its window is in front.
const NEWER_CHECK_EVERY: Duration = Duration::from_secs(60);
/// The shortest time between two such checks, however often Studio's
/// window comes to the front.
const NEWER_CHECK_AT_LEAST: Duration = Duration::from_secs(5);
/// What a revision saved from PSF Guard's web page records as the computer
/// it was saved from.
const SAVED_FROM_WEB: &str = "PSF Guard web";
/// How long Studio waits for a save to reach the server before it quits.
const QUIT_WAIT: Duration = Duration::from_secs(15);

/// Set when the person quits or closes the window. Studio's loop saves the
/// document here and sends changes not on the server yet, then quits.
pub static QUIT_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks Studio to quit once its document is saved, here and on its server.
/// Studio quits after `QUIT_WAIT` and a second whatever happens.
pub fn quit_after_saving(cx: &mut gpui::App) {
    QUIT_ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(QUIT_WAIT + Duration::from_secs(1))
            .await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}
/// The role of a revision's file that holds the picture's history.
const HISTORY_ROLE: &str = "history";
/// The role of the picture's snapshots among a revision's files.
const SNAPSHOTS_ROLE: &str = "snapshots";
/// How long to wait before trying an unreachable server again.
const RETRY: Duration = Duration::from_secs(30);
/// How often a save also sends a new preview for the document list. The
/// save made on quitting always sends one.
const PREVIEW_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long a save waits for the GPU to draw its preview before it goes
/// without one.
const PREVIEW_WAIT: Duration = Duration::from_secs(5);

/// A picture's link to its document on a server.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerLink {
    pub server: String,
    pub database: String,
    pub project: i32,
    pub target: i32,
    /// The document's id; `None` until the first save creates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// The revision this computer last saved or opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u32>,
    /// A hash of the document text that revision holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<String>,
    /// Set when the revision was just opened: the text Studio reads it as
    /// is taken as sent, so opening alone saves nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened: bool,
    /// The document's name on the server, as this computer last saw it. A
    /// save sends the picture's name only when it differs, so a rename on
    /// the project page is not undone; a newer name from the server is
    /// taken when the picture has not been renamed here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The link beside a document: `Iris.json` has `Iris.server.json`.
pub fn link_path(document: &Path) -> PathBuf {
    document.with_extension("server.json")
}

impl ServerLink {
    pub fn load(document: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(link_path(document)).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, document: &Path) -> Result<(), String> {
        let path = link_path(document);
        let temporary = path.with_extension("saving");
        let text = serde_json::to_string_pretty(self).map_err(|error| error.to_string())?;
        std::fs::write(&temporary, text)
            .and_then(|()| std::fs::rename(&temporary, &path))
            .map_err(|error| error.to_string())
    }
}

/// A hash of a document's text, to tell whether it was sent.
pub fn text_hash(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(text.as_bytes())
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether `text` is the document the link's revision on the server holds.
fn is_saved(link: &ServerLink, text: &str) -> bool {
    link.document_id.is_some()
        && link.revision.is_some()
        && !link.opened
        && link.sent.as_deref() == Some(text_hash(text).as_str())
}

/// The name of a variant of the picture named `name`: "M 27 (variant)",
/// then "M 27 (variant 2)" for a variant of that one, and so on. A name too
/// long for the mark is cut short to keep it.
pub fn variant_name(name: &str) -> String {
    let (base, next) = match name
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once(" (variant"))
    {
        Some((base, "")) => (base, 2),
        Some((base, number)) => match number.trim().parse::<u32>() {
            Ok(number) => (base, number.saturating_add(1)),
            Err(_) => (name, 1),
        },
        None => (name, 1),
    };
    let mark = if next == 1 {
        " (variant)".to_string()
    } else {
        format!(" (variant {next})")
    };
    let room = super::panes::MAX_PICTURE_NAME.saturating_sub(mark.chars().count());
    let base: String = base.chars().take(room).collect();
    format!("{}{mark}", base.trim_end())
}

/// Whether `id` is a document id as PSF Guard makes them: a UUID, written
/// in lowercase with hyphens.
pub fn is_document_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.hyphenated().to_string() == id)
}

/// The first eight hex digits of a document id, for a picture's name.
fn short_id(id: &str) -> String {
    id.chars().filter(|letter| *letter != '-').take(8).collect()
}

/// Where the server copy of a picture's document stands.
#[derive(Clone, Debug, PartialEq)]
pub enum SaveState {
    /// Every change is on the server.
    Saved,
    Saving,
    /// Saved on this computer only, with why.
    LocalOnly(String),
    /// Another computer saved the revision this one is after.
    Conflict(u32),
}

/// A revision the server has of the open picture that is newer than the one
/// this computer opened or last saved.
#[derive(Clone, Debug, PartialEq)]
pub struct NewerRevision {
    pub revision: u32,
    pub saved_by: String,
    /// The computer it was saved from, or PSF Guard's web page.
    pub saved_from: Option<String>,
}

impl NewerRevision {
    /// The newest revision of `record`, when it is after `known`.
    fn of(record: &DocumentRecord, known: u32) -> Option<Self> {
        let current = record.current()?;
        (current.revision > known).then(|| Self {
            revision: current.revision,
            saved_by: current.saved_by.clone(),
            saved_from: current.saved_from.clone(),
        })
    }

    /// The line the top bar shows: who changed the picture, and where.
    pub fn line(&self) -> String {
        // A server without accounts records every save as by "this
        // computer", which says nothing here.
        let by = match self.saved_by.as_str() {
            "" | "this computer" => String::new(),
            name => format!(" by {name}"),
        };
        match self.saved_from.as_deref() {
            Some(SAVED_FROM_WEB) => format!("Changed in PSF Guard{by}"),
            Some(computer) => format!("Changed on {computer}{by}"),
            None => format!("Changed on another computer{by}"),
        }
    }
}

/// A check of the server's newest revision of a picture, on its own thread.
struct NewerCheck {
    /// The picture's document file.
    document: PathBuf,
    /// How many saves had finished when the check started.
    saves_finished: u64,
    /// What the server answered.
    answer: Arc<Mutex<Option<Result<DocumentRecord, Failure>>>>,
}

/// When the server is next asked for the open picture's newest revision.
#[derive(Default)]
struct NewerSchedule {
    /// When a check was last due or last answered, whether or not a
    /// request went out.
    checked_at: Option<Instant>,
    /// Whether a check is wanted once [`NEWER_CHECK_AT_LEAST`] has passed:
    /// the window came to the front, or an answer was dropped.
    soon: bool,
    /// Whether Studio's window was in front at the last look.
    was_in_front: bool,
}

impl NewerSchedule {
    /// Notes whether Studio's window is in front now.
    fn saw_front(&mut self, in_front: bool) {
        self.soon |= in_front && !self.was_in_front;
        self.was_in_front = in_front;
    }

    /// Whether to ask the server now. `busy` is a check or a save under
    /// way.
    ///
    /// A check that is due counts as made from `now`, before the caller
    /// looks anything up. When the caller then finds nothing to ask with,
    /// such as no kept token, it looks again after the interval and not at
    /// every call.
    fn begin(&mut self, now: Instant, in_front: bool, busy: bool) -> bool {
        let due = self.checked_at.is_none_or(|at| {
            let since = now.saturating_duration_since(at);
            since >= NEWER_CHECK_EVERY || (self.soon && since >= NEWER_CHECK_AT_LEAST)
        });
        if !in_front || busy || !due {
            return false;
        }
        self.checked_at = Some(now);
        self.soon = false;
        true
    }

    /// Notes that a check was answered at `now`. The interval runs from
    /// the answer, and the window coming to the front while the check
    /// waited asks for no second check: answering a Keychain prompt brings
    /// the window to the front.
    fn answered(&mut self, now: Instant) {
        self.checked_at = Some(now);
        self.soon = false;
    }

    /// Asks for another check once [`NEWER_CHECK_AT_LEAST`] has passed.
    fn ask_again_soon(&mut self) {
        self.soon = true;
    }
}

/// Whether the answer to a check can show a change made elsewhere to the
/// open picture. An answer taken while a save runs, or after a save
/// finished since the check started, may hold the revision Studio's own
/// save made, before that save's result is written to the link.
///
/// - `same_picture`: the picture the check was for is still open.
/// - `save_running`: a save is under way.
/// - `saves_when_asked`, `saves_now`: how many saves had finished when the
///   check started, and have now.
fn answer_stands(
    same_picture: bool,
    save_running: bool,
    saves_when_asked: u64,
    saves_now: u64,
) -> bool {
    same_picture && !save_running && saves_when_asked == saves_now
}

/// What a save on its own thread came to.
type Outcome = Result<(DocumentRecord, String), SaveFailure>;
/// What sending exports to the project came to.
type ExportOutcome = Result<(), Failure>;

#[derive(Default)]
pub(super) struct ServerSave {
    /// The link, and the document file it belongs to.
    link: Option<(PathBuf, ServerLink)>,
    pub state: Option<SaveState>,
    /// When the document text last changed, and its hash then.
    changed: Option<(Instant, String)>,
    running: Option<RunningSave>,
    /// Exports being sent to the project.
    exporting: Option<Arc<Mutex<Option<ExportOutcome>>>>,
    retry_after: Option<Instant>,
    /// Exports to save to the project once their picture's document is
    /// saved there.
    exports: Vec<QueuedExport>,
    /// Whether an export is also saved to the project.
    pub export_to_project: bool,
    /// When the person asked to quit while changes were unsent.
    quit_asked_at: Option<Instant>,
    /// When a save last sent a preview, or gave up waiting for one.
    preview_at: Option<Instant>,
    /// The preview asked of the render thread for the next save: its id,
    /// when it was asked, and the picture's peak once the request is made.
    preview_asked: Option<PreviewAsked>,
    /// Counts previews asked for, to tell their requests apart.
    previews: u64,
    /// A revision the server has that is newer than the open picture's,
    /// when the last check found one.
    pub newer: Option<NewerRevision>,
    /// A check of the server's newest revision under way.
    newer_check: Option<NewerCheck>,
    /// When the server is next asked for the newest revision.
    newer_schedule: NewerSchedule,
    /// How many saves have finished, so an answer to a check that a save
    /// overlapped can be told apart.
    saves_finished: u64,
}

/// A preview asked of the render thread: its id, when it was asked, and
/// the picture's peak once the request is made.
type PreviewAsked = (u64, Instant, Arc<Mutex<Option<f32>>>);

/// A save running on its own thread, with the picture it saves. Another
/// picture may be open by the time it finishes, so its result is written
/// to the link of the picture it was started for.
struct RunningSave {
    /// The document file of the picture the save is for.
    document: PathBuf,
    /// The picture's name as the save sent it.
    name: String,
    outcome: Arc<Mutex<Option<Outcome>>>,
}

/// An export waiting to be saved to its picture's project.
struct QueuedExport {
    /// The document file of the picture the export was made from.
    document: PathBuf,
    file: PathBuf,
    /// The export's preview, when one was written.
    preview: Option<PathBuf>,
}

/// Whether the exports of a picture can be saved to the project now.
enum ExportLink {
    /// The picture's document is on the server: the link to save them with.
    Ready(ServerLink),
    /// The picture's changes are still being saved.
    Waiting,
    /// The picture was closed before its changes reached the server.
    Never,
}

/// A preview for a save: the render thread's image and the picture's peak.
pub(super) struct SavePreview {
    image: super::PreviewImage,
    peak: f32,
}

/// What a save does about its preview.
enum PreviewStep {
    /// Send this one.
    Ready(SavePreview),
    /// The GPU is drawing it: the save waits.
    Waiting,
    /// The save goes without one.
    Without,
}

impl ServerSave {
    /// Whether the open picture is linked to a document on a server.
    pub fn linked(&self) -> bool {
        self.link.is_some()
    }

    pub fn conflict(&self) -> bool {
        matches!(self.state, Some(SaveState::Conflict(_)))
    }

    pub fn new() -> Self {
        Self {
            export_to_project: true,
            ..Self::default()
        }
    }
}

/// The role of a revision's file that a file layer shows. A revision has
/// one such file for each content its file layers show.
const LAYER_FILE_ROLE: &str = "layer-file";
/// The role revisions saved before file layers gave the file an external
/// editor saved. Opening such a revision fetches it as a layer's file.
const EDITED_ROLE: &str = "edited";

/// The files a document keeps in its files folder (what its file layers
/// show, and the reference image of a background extraction): each
/// content once, as its SHA-256, its name, and the name of the picture's
/// copy in its files folder.
fn layer_files(document: &Document) -> Vec<(String, String, String)> {
    let mut files: Vec<(String, String, String)> = Vec::new();
    for (_, file) in document.kept_files() {
        if files.iter().all(|(sha, _, _)| *sha != file.stamp.sha256) {
            files.push((
                file.stamp.sha256.clone(),
                file.name.clone(),
                file.stored_name(),
            ));
        }
    }
    files
}

/// The stacks a picture was made from, from the sources folder written
/// beside it when it was prepared.
fn stacks_of(document: &Path) -> Value {
    let Some(stem) = document.file_stem() else {
        return json!([]);
    };
    let sources = document
        .with_file_name(format!("{}.sources", stem.to_string_lossy()))
        .join("sources.json");
    let Some(list) = std::fs::read_to_string(sources)
        .ok()
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
    else {
        return json!([]);
    };
    Value::Array(
        list.iter()
            .map(|stack| {
                let mut fingerprint = json!({
                    "filter_name": stack["filter_name"],
                    "job_id": stack["job_id"],
                    "group_index": stack["group_index"],
                    "artifact_revision": stack["artifact_revision"],
                    "reference_image_id": stack["reference_image_id"],
                    "width": stack["sky_orientation"]["output_width"],
                    "height": stack["sky_orientation"]["output_height"],
                });
                // A stack made on a comet, which the server lists apart.
                // The server leaves the field out for any other stack.
                if stack.get("stacked").is_some() {
                    fingerprint["comet"] = json!(true);
                }
                fingerprint
            })
            .collect(),
    )
}

/// Saves `text` to the server: the files its layers show first, then a
/// new document or a revision of the linked one.
fn send(
    client: &Client,
    link: &ServerLink,
    name: &str,
    text: &str,
    document_path: &Path,
    preview: Option<SavePreview>,
) -> Outcome {
    let document: Value = serde_json::from_str(text)
        .map_err(|error| SaveFailure::Failed(Failure::Failed(error.to_string())))?;
    let preview = match preview {
        Some(preview) => {
            send_preview(client, &link.database, preview).map_err(SaveFailure::Failed)?
        }
        None => None,
    };
    let mut files = Vec::new();
    // The picture's history goes with it, so Undo and the History panel
    // reach back through the same edits on another computer, and so do
    // its snapshots.
    let beside = [
        (
            super::history::history_file(document_path),
            HISTORY_ROLE,
            "history.gz",
        ),
        (
            super::snapshots::snapshots_file(document_path),
            SNAPSHOTS_ROLE,
            "snapshots.json",
        ),
    ];
    for (path, role, name) in beside {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        use sha2::{Digest, Sha256};
        let sha: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        // Sent from a copy, so the file being written again meanwhile
        // does not send bytes that are not the ones named. A file that
        // cannot be sent does not hold up the picture's save.
        let sending = path.with_extension("sending");
        let sent = std::fs::write(&sending, &bytes).is_ok()
            && client.upload_file(&link.database, &sha, &sending).is_ok();
        let _ = std::fs::remove_file(&sending);
        if sent {
            files.push(FileUse {
                role: role.to_string(),
                sha256: sha,
                name: Some(name.to_string()),
            });
        }
    }
    // Each file a file layer shows goes with the revision that uses it,
    // from the picture's own copy, which is named by its content. A copy
    // that is gone, as when its layer has moved on to a newer save since
    // this text was written, is left out: the next revision has the new.
    if let Ok(parsed) = Document::from_json(text) {
        let folder = crate::studio_model::layer_files_folder(document_path);
        for (sha, name, stored) in layer_files(&parsed) {
            let path = folder.join(stored);
            if !path.is_file() {
                continue;
            }
            client
                .upload_file(&link.database, &sha, &path)
                .map_err(SaveFailure::Failed)?;
            files.push(FileUse {
                role: LAYER_FILE_ROLE.to_string(),
                sha256: sha,
                name: Some(name),
            });
        }
    }
    // A link without a revision has a document not made on the server yet.
    // Its id goes with the create, so a create sent again after its reply
    // was lost finds the document the first one made.
    let record = match (&link.document_id, link.revision) {
        (Some(id), Some(revision)) => client.save_document(
            &link.database,
            id,
            json!({
                "base_revision": revision,
                // Only a rename made here goes up.
                "name": (link.name.as_deref() != Some(name)).then_some(name),
                "document": document,
                "files": files,
                "preview": preview,
                "stacks": stacks_of(document_path),
                "saved_from": super::servers::this_computer(),
            }),
        )?,
        (id, _) => client.create_document(
            &link.database,
            json!({
                "id": id,
                "name": name,
                "project_id": link.project,
                "target_id": link.target,
                "stacks": stacks_of(document_path),
                "document": document,
                "files": files,
                "preview": preview,
                "saved_from": super::servers::this_computer(),
            }),
        )?,
    };
    Ok((record, text_hash(text)))
}

/// Writes a save's result to the link of the picture it was for, once
/// another picture is open, so that picture's next save starts from the
/// revision this one made. A conflict or a failure changes nothing: the
/// picture's next save, once it is open again, meets it again and shows it.
/// Returns the server, project and target of the document when the save
/// went through.
fn save_finished_closed(running: &RunningSave, outcome: Outcome) -> Option<(String, i32, i32)> {
    let (record, sent) = outcome.ok()?;
    let mut link = ServerLink::load(&running.document)?;
    link.document_id = Some(record.id.clone());
    link.revision = record.current().map(|current| current.revision);
    link.sent = Some(sent);
    // A name changed on the server since is taken when the picture is open
    // again: the link keeps the name it had, so that save sends no rename.
    if record.name == running.name {
        link.name = Some(record.name.clone());
    }
    link.save(&running.document).ok()?;
    Some((link.server, link.project, link.target))
}

/// Writes a save's preview as a small PNG and uploads it. Returns its hash,
/// or `None` when the PNG could not be written: the save then goes without
/// a preview.
fn send_preview(
    client: &Client,
    database: &str,
    preview: SavePreview,
) -> Result<Option<String>, Failure> {
    let path = std::env::temp_dir()
        .join("psf-studio-previews")
        .join(format!("{}.png", uuid::Uuid::new_v4().simple()));
    let image = &preview.image;
    if let Err(reason) = super::export::write_preview(
        &path,
        image.width as usize,
        image.height as usize,
        &image.rgb,
        preview.peak,
    ) {
        eprintln!("the preview was not written: {reason}");
        return Ok(None);
    }
    let sent = crate::studio_model::FileStamp::of(&path)
        .map_err(|error| Failure::Failed(error.to_string()))
        .and_then(|stamp| {
            client.upload_file(database, &stamp.sha256, &path)?;
            Ok(stamp.sha256)
        });
    let _ = std::fs::remove_file(&path);
    sent.map(Some)
}

/// Uploads an export, and its preview, and records it against the
/// document's revision.
fn send_export(
    client: &Client,
    link: &ServerLink,
    path: &Path,
    preview: Option<&Path>,
) -> Result<(), Failure> {
    let (Some(id), Some(revision)) = (&link.document_id, link.revision) else {
        return Err(Failure::Failed(
            "The document is not on the server yet".to_string(),
        ));
    };
    let stamp = crate::studio_model::FileStamp::of(path)
        .map_err(|error| Failure::Failed(error.to_string()))?;
    client.upload_file(&link.database, &stamp.sha256, path)?;
    let preview = match preview.filter(|preview| preview.is_file()) {
        Some(preview) => {
            let sha = crate::studio_model::FileStamp::of(preview)
                .map_err(|error| Failure::Failed(error.to_string()))?
                .sha256;
            client.upload_file(&link.database, &sha, preview)?;
            let _ = std::fs::remove_file(preview);
            Some(sha)
        }
        None => None,
    };
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_string());
    let format = path.extension().map_or_else(String::new, |extension| {
        extension.to_string_lossy().to_string()
    });
    client.add_export(
        &link.database,
        id,
        json!({
            "sha256": stamp.sha256,
            "revision": revision,
            "name": name,
            "format": format,
            "preview": preview,
        }),
    )
}

/// Prepares a document from a server for this computer: the files its file
/// layers show are downloaded into the picture's files folder, each under
/// the name its content gives it.
pub fn localize(
    client: &Client,
    database: &str,
    uses: &[FileUse],
    text: &str,
    document_path: &Path,
) -> Result<String, Failure> {
    // The history saved with this revision replaces the one here. A
    // revision saved without one leaves this computer's history, which
    // then leads to the document as it was here.
    if let Some(file) = uses.iter().find(|file| file.role == HISTORY_ROLE) {
        let local = super::history::history_file(document_path);
        // A history that cannot be fetched costs Undo its reach, not the
        // picture.
        let _ = client.download_file(database, &file.sha256, &local);
    }
    // The snapshots saved with this revision replace those here, the same
    // way. A revision saved without any leaves this computer's.
    if let Some(file) = uses.iter().find(|file| file.role == SNAPSHOTS_ROLE) {
        let local = super::snapshots::snapshots_file(document_path);
        let _ = client.download_file(database, &file.sha256, &local);
    }
    // A revision saved before file layers kept an edited picture at the
    // Finish junction; reading it makes that a file layer.
    let document = Document::from_json(text).map_err(|error| Failure::Failed(error.to_string()))?;
    let folder = crate::studio_model::layer_files_folder(document_path);
    for (sha, _, stored) in layer_files(&document) {
        let local = folder.join(stored);
        if local.is_file() {
            continue;
        }
        // A file the revision does not hold stayed on the computer that
        // saved it. The layer is kept, and shows nothing here until its
        // file is there.
        let held = uses.iter().any(|file| {
            file.sha256 == sha && (file.role == LAYER_FILE_ROLE || file.role == EDITED_ROLE)
        });
        if !held {
            continue;
        }
        std::fs::create_dir_all(&folder).map_err(|error| Failure::Failed(error.to_string()))?;
        // Written under a temporary name and renamed into place.
        client.download_file(database, &sha, &local)?;
    }
    Ok(document.to_json())
}

impl Studio {
    /// The link of the picture open now, read again when another picture
    /// opened.
    ///
    /// A save or an export under way for the picture open before goes on:
    /// its result is written to that picture's link. A preview asked for
    /// that picture's save is dropped.
    fn current_link(&mut self) -> Option<ServerLink> {
        let path = self.document_path()?.to_path_buf();
        let save = &mut self.server_save;
        if save.link.as_ref().map(|(known, _)| known) != Some(&path) {
            save.link = ServerLink::load(&path).map(|link| (path.clone(), link));
            save.state = None;
            save.changed = None;
            save.retry_after = None;
            // Another picture: what the server has newer is asked again.
            save.newer = None;
            save.newer_check = None;
            save.newer_schedule.checked_at = None;
            if save.preview_asked.take().is_some() {
                self.canvas.edit(|state| state.preview = None);
            }
        }
        self.server_save.link.as_ref().map(|(_, link)| link.clone())
    }

    fn server_record(&self, address: &str) -> Option<ServerRecord> {
        self.servers.record(address)
    }

    /// Saves the open document to its server once edits have stopped, and
    /// takes in a save that finished.
    pub(super) fn follow_server_save(&mut self) {
        self.follow_running_save();
        self.send_when_settled();
        self.follow_exports();
    }

    /// Asks the server for the open picture's newest revision when Studio's
    /// window comes to the front, and every [`NEWER_CHECK_EVERY`] while it
    /// is there, and takes in the answer. Two checks are at least
    /// [`NEWER_CHECK_AT_LEAST`] apart. A revision newer than the one
    /// this computer has is kept for the top bar to show. The open picture
    /// is not replaced: a person chooses **Open the newer version**.
    pub(super) fn follow_newer_revision(&mut self, in_front: bool) {
        self.server_save.newer_schedule.saw_front(in_front);
        let Some((path, link)) = self.server_save.link.clone() else {
            return;
        };
        let (Some(id), Some(known)) = (link.document_id.clone(), link.revision) else {
            return;
        };
        // A revision this computer has caught up with is no longer newer.
        if self
            .server_save
            .newer
            .as_ref()
            .is_some_and(|newer| newer.revision <= known)
        {
            self.server_save.newer = None;
        }
        let save_running = self.server_save.running.is_some();
        if let Some(check) = &self.server_save.newer_check {
            let Some(answer) = check.answer.lock().expect("newer revision check").take() else {
                return;
            };
            let stands = answer_stands(
                check.document == path,
                save_running,
                check.saves_finished,
                self.server_save.saves_finished,
            );
            self.server_save.newer_check = None;
            self.server_save.newer_schedule.answered(Instant::now());
            match answer {
                Ok(record) if stands => {
                    self.server_save.newer = NewerRevision::of(&record, known);
                }
                // The answer may be the revision Studio's own save made.
                // The server is asked again once the save is over.
                Ok(_) => self.server_save.newer_schedule.ask_again_soon(),
                // A server that cannot be reached is asked again later;
                // the save's own state says that it cannot be reached.
                Err(_) => {}
            }
            return;
        }
        // A save under way answers with the newest revision itself.
        if !self
            .server_save
            .newer_schedule
            .begin(Instant::now(), in_front, save_running)
        {
            return;
        }
        let Some(record) = self.server_record(&link.server) else {
            return;
        };
        let answer = Arc::new(Mutex::new(None));
        let filled = answer.clone();
        let database = link.database.clone();
        // The token is read on the thread: the Keychain can take a while
        // to answer, and can ask the person for access.
        std::thread::spawn(move || {
            let token = record.signs_in.then(|| kept_token(&record.address));
            let answer = match token {
                Some(None) => Err(Failure::SignedOut),
                token => {
                    Client::new(&record.address, token.flatten()).document_record(&database, &id)
                }
            };
            *filled.lock().expect("newer revision check") = Some(answer);
        });
        self.server_save.newer_check = Some(NewerCheck {
            document: path,
            saves_finished: self.server_save.saves_finished,
            answer,
        });
    }

    /// The line that says the server has a newer revision of the open
    /// picture, and who saved it. `None` while a conflict says so already.
    pub(super) fn newer_revision_line(&self) -> Option<String> {
        if self.server_save.conflict() {
            return None;
        }
        self.server_save.newer.as_ref().map(NewerRevision::line)
    }

    /// Whether the open picture has changes or exports not on its server,
    /// which a save can still send.
    fn has_unsent(&self) -> bool {
        let save = &self.server_save;
        // A save or an export under way may be for a picture open before.
        if save.running.is_some() || save.exporting.is_some() {
            return true;
        }
        let Some((path, link)) = &save.link else {
            return false;
        };
        if matches!(
            save.state,
            Some(SaveState::Conflict(_)) | Some(SaveState::LocalOnly(_))
        ) {
            return false;
        }
        save.exports.iter().any(|export| export.document == *path)
            || link.opened
            || link.sent.as_deref() != Some(text_hash(&self.document.to_json()).as_str())
    }

    /// Quits once a save asked for by quitting has reached the server, or
    /// cannot, or has taken too long.
    pub(super) fn follow_quit(&mut self, cx: &mut gpui::App) {
        if !QUIT_ASKED.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        self.stop_work_for_quit();
        // The last edit is saved here first, however soon the quit came,
        // and the history with it.
        self.save_document();
        self.keep_history_now();
        let asked = *self
            .server_save
            .quit_asked_at
            .get_or_insert_with(Instant::now);
        if !self.has_unsent() || asked.elapsed() >= QUIT_WAIT {
            cx.quit();
        }
    }

    /// Starts a save once edits have stopped, or at once when quitting.
    fn send_when_settled(&mut self) {
        let Some(link) = self.current_link() else {
            return;
        };
        let Some(document_path) = self.document_path().map(Path::to_path_buf) else {
            return;
        };
        let Some(record) = self.server_record(&link.server) else {
            self.server_save.state = Some(SaveState::LocalOnly(format!(
                "Studio is not connected to {}",
                link.server
            )));
            return;
        };
        if !record.saves_documents {
            self.server_save.state =
                Some(SaveState::LocalOnly("the account is read-only".to_string()));
            return;
        }
        if matches!(self.server_save.state, Some(SaveState::Conflict(_))) {
            return;
        }
        let text = self.document.to_json();
        let hash = text_hash(&text);
        if link.opened {
            let mut link = link.clone();
            link.opened = false;
            link.sent = Some(hash.clone());
            let _ = link.save(&document_path);
            self.server_save.link = Some((document_path, link));
            self.server_save.state = Some(SaveState::Saved);
            return;
        }
        let save = &mut self.server_save;
        if link.sent.as_deref() == Some(hash.as_str()) {
            save.changed = None;
            if save.running.is_none() {
                save.state = Some(SaveState::Saved);
            }
            return;
        }
        // Wait until edits stop, unless an export waits on this save.
        match &save.changed {
            Some((_, known)) if *known == hash => {}
            _ => save.changed = Some((Instant::now(), hash.clone())),
        }
        // Changes wait here until edits stop.
        if !matches!(save.state, Some(SaveState::LocalOnly(_))) {
            save.state = Some(SaveState::Saving);
        }
        let quitting = QUIT_ASKED.load(std::sync::atomic::Ordering::Relaxed);
        let settled = save
            .changed
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() >= SETTLE)
            || save
                .exports
                .iter()
                .any(|export| export.document == document_path)
            || quitting;
        let waiting = !quitting && save.retry_after.is_some_and(|at| Instant::now() < at);
        if save.running.is_some() || !settled || waiting {
            return;
        }
        let token = if record.signs_in {
            match kept_token(&record.address) {
                Some(token) => Some(token),
                None => {
                    save.state = Some(SaveState::LocalOnly("Studio is signed out".to_string()));
                    return;
                }
            }
        } else {
            None
        };
        let preview = match self.preview_for_save(quitting) {
            PreviewStep::Ready(preview) => Some(preview),
            PreviewStep::Waiting => return,
            PreviewStep::Without => None,
        };
        let mut link = link;
        if link.document_id.is_none() {
            // The document's id is chosen here and kept in the link before
            // the create goes, so a create sent again after a lost reply
            // carries the same id.
            link.document_id = Some(uuid::Uuid::new_v4().hyphenated().to_string());
            if let Err(reason) = link.save(&document_path) {
                self.server_save.state = Some(SaveState::LocalOnly(format!(
                    "the link was not saved: {reason}"
                )));
                return;
            }
            self.server_save.link = Some((document_path.clone(), link.clone()));
        }
        let client = Client::new(&record.address, token);
        let name = self.document.name.clone();
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        let sent_name = name.clone();
        let document = document_path.clone();
        std::thread::spawn(move || {
            let outcome = send(&client, &link, &name, &text, &document_path, preview);
            *filled.lock().expect("server save") = Some(outcome);
        });
        let save = &mut self.server_save;
        save.running = Some(RunningSave {
            document,
            name: sent_name,
            outcome: slot,
        });
        save.state = Some(SaveState::Saving);
    }

    /// The preview the next save sends: one is sent at most every
    /// `PREVIEW_EVERY`, and always on quitting. The GPU draws it from the
    /// canvas's tiles, so it shows the picture as the canvas does.
    fn preview_for_save(&mut self, quitting: bool) -> PreviewStep {
        let due = quitting
            || self
                .server_save
                .preview_at
                .is_none_or(|at| at.elapsed() >= PREVIEW_EVERY);
        if !due {
            return PreviewStep::Without;
        }
        if let Some((id, asked, peak)) = self.server_save.preview_asked.clone() {
            let drawn = self.canvas.read_mut(|shared| match &shared.preview_image {
                Some((known, _)) if *known == id => shared.preview_image.take(),
                _ => None,
            });
            let peak = *peak.lock().expect("preview peak");
            if let (Some((_, image)), Some(peak)) = (drawn, peak) {
                self.finish_preview();
                return PreviewStep::Ready(SavePreview { image, peak });
            }
            if asked.elapsed() < PREVIEW_WAIT {
                return PreviewStep::Waiting;
            }
            // The GPU did not draw it in time: this save, and the next ones
            // until the preview is due again, go without one.
            self.finish_preview();
            return PreviewStep::Without;
        }
        // The picture sampled for an output stretch must be the one the
        // canvas shows, as for an export.
        if self.store_path().is_none()
            || (self.picture_wanted.is_some()
                && self.picture_samples.as_ref().map(|(id, _)| *id) != self.picture_wanted)
        {
            return PreviewStep::Without;
        }
        self.ask_for_preview();
        PreviewStep::Waiting
    }

    /// Asks the render thread for a preview of the final picture. The scene
    /// is built on a thread of its own, as an export's is.
    fn ask_for_preview(&mut self) {
        let save = &mut self.server_save;
        save.previews += 1;
        let id = save.previews;
        let peak = Arc::new(Mutex::new(None));
        save.preview_asked = Some((id, Instant::now(), peak.clone()));
        let document = self.document.clone();
        let band_info = self.band_info.clone();
        let picture_samples = self.picture_samples.clone();
        let scene_version = self.scene_version;
        let resolved = self.scene_worker.resolved();
        let crop = self.crop_rect();
        let canvas = self.canvas.clone();
        std::thread::spawn(move || {
            let (mut final_scene, states) = super::panes::scene(
                &document,
                &band_info,
                &crate::studio_model::Place::Final.view(),
                scene_version,
                picture_samples
                    .as_ref()
                    .map(|(id, samples)| (*id, samples.as_slice())),
                &mut crate::output_stretch::ResolvedChains::from_resolved(&resolved),
                &[],
            );
            final_scene.stretches = Arc::new(band_info.stretches(&states).unwrap_or_default());
            let picture = final_scene.picture(&[]);
            *peak.lock().expect("preview peak") = Some(picture.peak());
            canvas.edit(|state| {
                state.preview = Some(Arc::new(super::PreviewRequest { id, picture, crop }));
            });
        });
    }

    /// Ends the preview under way: the render thread draws no more of it.
    fn finish_preview(&mut self) {
        self.server_save.preview_asked = None;
        self.server_save.preview_at = Some(Instant::now());
        self.canvas.edit(|state| state.preview = None);
    }

    fn follow_running_save(&mut self) {
        let Some(running) = &self.server_save.running else {
            return;
        };
        let Some(outcome) = running.outcome.lock().expect("server save").take() else {
            return;
        };
        let Some(running) = self.server_save.running.take() else {
            return;
        };
        self.server_save.saves_finished += 1;
        // The picture open now, not the link kept for the picture open
        // before: the kept link is refreshed later in the same tick.
        let open_now = self.document_path() == Some(running.document.as_path());
        if open_now {
            self.current_link();
        }
        let (path, mut link) = match self.server_save.link.clone() {
            Some((path, link)) if open_now && path == running.document => (path, link),
            _ => {
                if let Some(target) = save_finished_closed(&running, outcome) {
                    self.refresh_documents_of(&target);
                }
                return;
            }
        };
        match outcome {
            Ok((record, sent)) => {
                link.document_id = Some(record.id.clone());
                link.revision = record.current().map(|current| current.revision);
                link.sent = Some(sent);
                // Renamed on the server, and not here since: the picture
                // takes the server's name. The text the server holds is
                // the same otherwise, so this sends nothing more.
                let known = link.name.clone();
                if known.as_deref() != Some(record.name.as_str())
                    && known.as_deref() == Some(self.document.name.as_str())
                {
                    self.document.name = record.name.clone();
                    self.save_document();
                    link.sent = Some(text_hash(&self.document.to_json()));
                }
                link.name = Some(record.name.clone());
                if let Err(reason) = link.save(&path) {
                    self.server_save.state = Some(SaveState::LocalOnly(format!(
                        "the link was not saved: {reason}"
                    )));
                }
                let target = (link.server.clone(), link.project, link.target);
                self.server_save.link = Some((path, link));
                self.server_save.retry_after = None;
                self.server_save.state = Some(SaveState::Saved);
                self.refresh_documents_of(&target);
            }
            Err(SaveFailure::Conflict(record)) => {
                let revision = record.current().map_or(0, |current| current.revision);
                self.server_save.state = Some(SaveState::Conflict(revision));
            }
            Err(SaveFailure::Failed(failure)) => {
                self.server_save.retry_after = Some(Instant::now() + RETRY);
                self.server_save.state = Some(SaveState::LocalOnly(match failure {
                    Failure::SignedOut => "Studio is signed out of the server".to_string(),
                    other => other.to_string(),
                }));
            }
        }
    }

    /// Sends exports waiting for the project once their picture's document
    /// is on the server, and takes in sends that finished. The exports of
    /// a picture closed before its changes reached the server are not sent.
    fn follow_exports(&mut self) {
        if let Some(slot) = &self.server_save.exporting {
            let Some(outcome) = slot.lock().expect("export save").take() else {
                return;
            };
            self.server_save.exporting = None;
            if let Err(failure) = outcome {
                self.tell_export(&format!(
                    "The export was not saved to the project: {failure}"
                ));
            } else {
                self.tell_export("The export is saved to the project.");
            }
        }
        let Some(document) = self
            .server_save
            .exports
            .first()
            .map(|export| export.document.clone())
        else {
            return;
        };
        let link = match self.export_link(&document) {
            ExportLink::Ready(link) => link,
            ExportLink::Waiting => return,
            ExportLink::Never => {
                for export in self.take_exports_of(&document) {
                    if let Some(preview) = export.preview {
                        let _ = std::fs::remove_file(preview);
                    }
                }
                self.tell_export(
                    "The export was not saved to the project: another picture was opened \
                     before the exported picture's changes reached the server. The exported \
                     file is kept.",
                );
                return;
            }
        };
        let Some(record) = self.server_record(&link.server) else {
            return;
        };
        let token = record
            .signs_in
            .then(|| kept_token(&record.address))
            .flatten();
        let client = Client::new(&record.address, token);
        let exports = self.take_exports_of(&document);
        let slot = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        std::thread::spawn(move || {
            let outcome = exports.iter().try_for_each(|export| {
                send_export(&client, &link, &export.file, export.preview.as_deref())
            });
            *filled.lock().expect("export save") = Some(outcome);
        });
        self.server_save.exporting = Some(slot);
        self.tell_export("Saving the export to the project…");
    }

    /// Removes the queued exports of one picture and returns them.
    fn take_exports_of(&mut self, document: &Path) -> Vec<QueuedExport> {
        let (taken, kept) = std::mem::take(&mut self.server_save.exports)
            .into_iter()
            .partition(|export| export.document == document);
        self.server_save.exports = kept;
        taken
    }

    /// The link the exports of the picture whose document is at `document`
    /// are saved with, once its document is on the server.
    fn export_link(&self, document: &Path) -> ExportLink {
        let save = &self.server_save;
        if save
            .running
            .as_ref()
            .is_some_and(|running| running.document == document)
        {
            return ExportLink::Waiting;
        }
        match &save.link {
            Some((path, link)) if path == document => {
                if is_saved(link, &self.document.to_json()) {
                    ExportLink::Ready(link.clone())
                } else {
                    ExportLink::Waiting
                }
            }
            _ => match (
                ServerLink::load(document),
                std::fs::read_to_string(document),
            ) {
                (Some(link), Ok(text)) if is_saved(&link, &text) => ExportLink::Ready(link),
                _ => ExportLink::Never,
            },
        }
    }

    /// An export finished: saves it to the project too, when the picture is
    /// on a server and the person asked for that.
    pub(super) fn export_finished(&mut self, path: &Path, preview: Option<PathBuf>) {
        if self.current_link().is_none() {
            return;
        }
        let Some(document) = self.document_path().map(Path::to_path_buf) else {
            return;
        };
        if self.server_save.export_to_project {
            self.server_save.exports.push(QueuedExport {
                document,
                file: path.to_path_buf(),
                preview,
            });
        } else if let Some(preview) = preview {
            let _ = std::fs::remove_file(preview);
        }
    }

    /// The server copy's state, as the top bar words it.
    pub(super) fn server_save_line(&self) -> Option<String> {
        let (_, link) = self.server_save.link.as_ref()?;
        let host = link
            .server
            .split("://")
            .nth(1)
            .unwrap_or(&link.server)
            .to_string();
        if QUIT_ASKED.load(std::sync::atomic::Ordering::Relaxed) {
            return Some(format!("Saving to {host} before quitting…"));
        }
        Some(match self.server_save.state.as_ref()? {
            SaveState::Saved => format!("Saved to {host}"),
            SaveState::Saving => format!("Saving to {host}…"),
            SaveState::LocalOnly(reason) => format!("Saved on this computer only: {reason}"),
            SaveState::Conflict(revision) => format!(
                "Revision {revision} was saved on {host} from another computer. Your edits are \
                 kept here."
            ),
        })
    }

    /// Puts the open picture on a server target as a new document: it is
    /// linked to the target, and the next save creates the document there.
    /// A picture whose name came from a file's hash takes the target's
    /// name, `target_name`, when there is one.
    pub(super) fn save_picture_to(
        &mut self,
        target: &super::open::TargetLink,
        target_name: Option<&str>,
    ) -> Result<(), String> {
        let path = self
            .document_path()
            .map(Path::to_path_buf)
            .ok_or_else(|| "Open a picture first".to_string())?;
        if self.server_save.link.is_some() {
            return Err("This picture is on a server already".to_string());
        }
        if let Some(name) = target_name
            && crate::studio_model::is_generated_name(&self.document.name)
        {
            self.rename_picture(name)?;
        }
        let link = ServerLink {
            server: target.server.clone(),
            database: target.database.clone(),
            project: target.project,
            target: target.target,
            ..ServerLink::default()
        };
        link.save(&path)?;
        self.server_save.link = Some((path, link));
        self.server_save.state = None;
        self.server_save.changed = None;
        Ok(())
    }

    /// Saves this computer's edits as a new document on the server.
    pub(super) fn save_as_copy(&mut self) {
        let name = format!("{} (copy)", self.document.name);
        self.link_as_new_document(name);
    }

    /// Makes the open picture a new document on its server target, named
    /// as a variant of the one it was: **Save as a variant**. The document
    /// it was stays on the server as it was last saved there, and this
    /// computer goes on with the variant, which the next save creates.
    /// Edits not saved to the server yet go to the variant only. Returns
    /// the variant's name.
    ///
    /// Refused for a picture that is on no server, and while a save is
    /// under way, whose answer is for the document the picture was.
    pub(super) fn save_as_variant(&mut self) -> Result<String, String> {
        if self.server_save.link.is_none() {
            return Err(
                "This picture is on no server. Save it to a server target first, from Servers."
                    .to_string(),
            );
        }
        if self.server_save.running.is_some() {
            return Err("The picture is being saved. Try again when it is saved.".to_string());
        }
        let name = variant_name(&self.document.name);
        self.link_as_new_document(name.clone());
        self.note_edit();
        self.save_document();
        Ok(name)
    }

    /// Unlinks the open picture from the server document it was and names
    /// it `name`: the next save creates a document on the same target.
    fn link_as_new_document(&mut self, name: String) {
        let Some((path, mut link)) = self.server_save.link.clone() else {
            return;
        };
        link.document_id = None;
        link.revision = None;
        link.sent = None;
        self.document.name = name;
        let _ = link.save(&path);
        self.server_save.link = Some((path, link));
        self.server_save.state = None;
        self.server_save.changed = None;
        self.server_save.retry_after = None;
        self.server_save.newer = None;
    }

    /// Discards this computer's edits and opens the server's newest
    /// revision.
    pub(super) fn open_newer_version(&mut self) {
        let Some((_, link)) = self.server_save.link.clone() else {
            return;
        };
        let Some(id) = link.document_id.clone() else {
            return;
        };
        self.server_save.state = None;
        self.server_save.newer = None;
        self.open_server_document(
            super::open::TargetLink {
                server: link.server,
                database: link.database,
                project: link.project,
                target: link.target,
                ticket: None,
                document: None,
            },
            Which::Document(id),
            true,
        );
    }
}

/// Which of a target's documents to open.
#[derive(Clone, Debug, PartialEq)]
pub enum Which {
    /// The most recently saved, or a new one when there is none.
    Latest,
    New,
    Document(String),
    /// An earlier revision of a document.
    Revision(String, u32),
}

/// Fetches a document for this computer: its newest revision, or `at`,
/// written to `document_path`, with its edited file beside it, and the
/// link. The copy here is kept when it holds edits not yet sent, unless
/// `discard`.
///
/// The link names the newest revision even when an earlier one is read, so
/// edits to an earlier revision are saved as a new revision after the
/// newest.
fn fetch(
    client: &Client,
    target: &super::open::TargetLink,
    record: &DocumentRecord,
    document_path: &Path,
    discard: bool,
    at: Option<u32>,
) -> Result<(), Failure> {
    let id = record.id.as_str();
    let revision = record
        .current()
        .map(|current| current.revision)
        .ok_or_else(|| Failure::Failed("The document has no revision".to_string()))?;
    let read = at.unwrap_or(revision);
    let entry = record
        .revisions
        .iter()
        .find(|entry| entry.revision == read)
        .ok_or_else(|| Failure::Failed(format!("The server no longer keeps revision {read}")))?;
    let local = ServerLink::load(document_path);
    let unsent = local.as_ref().is_some_and(|link| {
        std::fs::read_to_string(document_path)
            .is_ok_and(|text| link.sent.as_deref() != Some(text_hash(&text).as_str()))
    });
    let keep_local = !discard
        && unsent
        && local
            .as_ref()
            .is_some_and(|link| link.document_id.as_deref() == Some(id));
    if !keep_local {
        let text = client.revision_text(&target.database, id, read)?;
        let text = localize(client, &target.database, &entry.files, &text, document_path)?;
        // The record's name wins over the one in the revision: a rename on
        // the project page adds no revision.
        let text = match Document::from_json(&text) {
            Ok(mut document) if document.name != record.name => {
                document.name = record.name.clone();
                document.to_json()
            }
            _ => text,
        };
        let temporary = document_path.with_extension("json.saving");
        std::fs::write(&temporary, &text)
            .and_then(|()| std::fs::rename(&temporary, document_path))
            .map_err(|error| Failure::Failed(error.to_string()))?;
    }
    ServerLink {
        server: target.server.clone(),
        database: target.database.clone(),
        project: target.project,
        target: target.target,
        document_id: Some(id.to_string()),
        // Edits kept here were made from the revision they were made from.
        revision: if keep_local {
            local.as_ref().and_then(|link| link.revision)
        } else {
            Some(revision)
        },
        sent: None,
        opened: !keep_local,
        name: if keep_local {
            local.as_ref().and_then(|link| link.name.clone())
        } else {
            Some(record.name.clone())
        },
    }
    .save(document_path)
    .map_err(Failure::Failed)
}

/// Gives a fetched document named from a file's hash the target's name,
/// in the file written for this computer.
fn name_from_target(document_path: &Path, target_name: &str) {
    let Ok(text) = std::fs::read_to_string(document_path) else {
        return;
    };
    let Ok(mut document) = Document::from_json(&text) else {
        return;
    };
    if !crate::studio_model::is_generated_name(&document.name) || target_name.trim().is_empty() {
        return;
    }
    document.name = target_name.trim().to_string();
    let temporary = document_path.with_extension("json.saving");
    if std::fs::write(&temporary, document.to_json()).is_ok() {
        let _ = std::fs::rename(&temporary, document_path);
    }
}

/// What fetching a document came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetched {
    /// Ready to prepare: the picture's name, and a note for the person.
    Ready { name: String, note: Option<String> },
    /// The target's stacks were registered anew since the document was
    /// saved: the person chooses whether to open it with them.
    Reframed(Which),
    /// The target has no channel stacks, which Studio opens a target from:
    /// the person is asked to build them in PSF Guard.
    NoStacks,
}

/// A document of a target being made ready to open.
pub(super) type Fetching = Arc<Mutex<Option<Result<Fetched, Failure>>>>;

/// What a person reads when a document's stacks were registered anew.
pub const REFRAMED: &str = "The target's stacks were registered to another frame or at another \
     size since this document was saved. Masks, heals and the crop are in the old stacks' \
     pixels, so they may fall in the wrong place.";

impl Studio {
    /// Opens one of a target's documents on a server: the document is
    /// fetched, then the picture is prepared as a link prepares it.
    pub(super) fn open_server_document(
        &mut self,
        target: super::open::TargetLink,
        which: Which,
        discard: bool,
    ) {
        self.open_server_document_with(target, which, discard, false);
    }

    /// Opens a document; `new_stacks` opens it even when its stacks were
    /// registered anew.
    pub(super) fn open_server_document_with(
        &mut self,
        target: super::open::TargetLink,
        which: Which,
        discard: bool,
        new_stacks: bool,
    ) {
        if let Which::Document(id) | Which::Revision(id, _) = &which
            && !is_document_id(id)
        {
            self.say("Not opened: the document id is not one PSF Guard makes");
            return;
        }
        let Some(record) = self.server_record(&target.server) else {
            self.say("Not opened: Studio is not connected to that server");
            return;
        };
        let token = if record.signs_in {
            match kept_token(&record.address) {
                Some(token) => Some(token),
                None => {
                    self.say("Not opened: Studio is signed out of that server. Connect again.");
                    return;
                }
            }
        } else {
            None
        };
        let client = Client::new(&record.address, token.clone());
        let base = super::open::target_picture_name(&target);
        let folder = super::open::pictures_folder();
        let slot: Fetching = Arc::new(Mutex::new(None));
        let filled = slot.clone();
        let fetching_target = target.clone();
        std::thread::spawn(move || {
            let outcome = (|| {
                std::fs::create_dir_all(&folder)
                    .map_err(|error| Failure::Failed(error.to_string()))?;
                // A target opens from its channel stacks; without them there
                // is nothing to prepare. A sign-out or an unreachable server
                // is reported as it is; any other failure of the stacks'
                // list reads as no stacks.
                let (stacked, _) = super::servers::listed_or_empty(
                    client.stacked_targets(&target.database, target.project),
                )?;
                let now = stacked
                    .into_iter()
                    .find(|stacked| stacked.target_id == target.target)
                    .map(|stacked| {
                        let mut stacks = stacked.source_candidates;
                        stacks.extend(stacked.comet_candidates);
                        stacks
                    })
                    .unwrap_or_default();
                if now.is_empty() {
                    return Ok(Fetched::NoStacks);
                }
                let asked = which.clone();
                let mut at = None;
                let id = match which {
                    Which::Document(id) => Some(id),
                    Which::Revision(id, revision) => {
                        at = Some(revision);
                        Some(id)
                    }
                    Which::New => None,
                    Which::Latest => client
                        .documents(&target.database, target.project, target.target)?
                        .first()
                        .map(|summary| summary.id.clone()),
                };
                let Some(id) = id else {
                    // A new document: its link has no id until the first
                    // save creates it.
                    let random = uuid::Uuid::new_v4().simple().to_string();
                    let name = format!("{base}-new-{}", &random[..8]);
                    ServerLink {
                        server: target.server.clone(),
                        database: target.database.clone(),
                        project: target.project,
                        target: target.target,
                        ..ServerLink::default()
                    }
                    .save(&folder.join(format!("{name}.json")))
                    .map_err(Failure::Failed)?;
                    return Ok(Fetched::Ready { name, note: None });
                };
                let record = client.document_record(&target.database, &id)?;
                // A document named from a file's hash opens under the
                // target's name; its next save sends the name.
                let target_name = client
                    .targets(&target.database, target.project)
                    .ok()
                    .and_then(|targets| {
                        targets
                            .into_iter()
                            .find(|listed| listed.id == target.target)
                            .map(|listed| listed.name)
                    });
                let latest = record.current().map_or(0, |current| current.revision);
                let at = at.filter(|revision| *revision != latest);
                let stacks_note = match stacks_changed(&record.stacks, &now) {
                    StacksChanged::No => None,
                    StacksChanged::Rebuilt => Some(
                        "The target's stacks were built again since this document was saved. \
                         Studio opens it with the new stacks."
                            .to_string(),
                    ),
                    StacksChanged::Reframed if !new_stacks => {
                        return Ok(Fetched::Reframed(asked));
                    }
                    StacksChanged::Reframed => None,
                };
                let revision_note = at.map(|revision| {
                    format!(
                        "Revision {revision} is open. Studio saves your edits to it as a new \
                         revision, after revision {latest}."
                    )
                });
                let note = match (revision_note, stacks_note) {
                    (Some(first), Some(second)) => Some(format!("{first} {second}")),
                    (first, second) => first.or(second),
                };
                // An earlier revision is a picture of its own here, so it
                // leaves edits to the newest one alone.
                let short = short_id(&id);
                let name = match at {
                    Some(revision) => format!("{base}-{short}-r{revision}"),
                    None => format!("{base}-{short}"),
                };
                let path = folder.join(format!("{name}.json"));
                fetch(&client, &target, &record, &path, discard, at)?;
                if let Some(target_name) = target_name {
                    name_from_target(&path, &target_name);
                }
                Ok(Fetched::Ready { name, note })
            })();
            *filled.lock().expect("fetching") = Some(outcome);
        });
        self.servers.fetching = Some((fetching_target, token, slot, discard));
        self.say("Fetching the document from the server…");
    }

    /// Prepares a fetched document's picture once it is here.
    pub(super) fn follow_fetching(&mut self) {
        let Some((_, _, slot, _)) = &self.servers.fetching else {
            return;
        };
        let Some(outcome) = slot.lock().expect("fetching").take() else {
            return;
        };
        let Some((target, token, _, discard)) = self.servers.fetching.take() else {
            return;
        };
        match outcome {
            Ok(Fetched::Ready { name, note }) => {
                self.open_target_named(&target, token, &name);
                if let Some(note) = note {
                    self.say(&note);
                }
            }
            Ok(Fetched::Reframed(which)) => {
                self.servers.reframed = Some((target, which, discard));
                self.servers.open = true;
            }
            Ok(Fetched::NoStacks) => {
                self.say("Not opened: the target has no channel stacks yet");
                self.servers.no_stacks = Some(target);
                self.servers.open = true;
            }
            Err(failure) => self.say(&format!("The document was not fetched: {failure}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_sits_beside_its_document_and_reads_back() {
        let folder = tempfile::tempdir().unwrap();
        let document = folder.path().join("Iris.json");
        assert_eq!(link_path(&document), folder.path().join("Iris.server.json"));
        assert_eq!(ServerLink::load(&document), None);
        let link = ServerLink {
            server: "http://localhost:3000".to_string(),
            database: "main".to_string(),
            project: 11,
            target: 17,
            document_id: Some("a".to_string()),
            revision: Some(3),
            sent: Some(text_hash("{}")),
            opened: false,
            name: Some("Iris".to_string()),
        };
        link.save(&document).unwrap();
        assert_eq!(ServerLink::load(&document), Some(link));
    }

    fn record(id: &str, name: &str, revision: u32) -> DocumentRecord {
        DocumentRecord {
            id: id.to_string(),
            name: name.to_string(),
            revisions: vec![super::super::servers::RevisionEntry {
                revision,
                saved_at: 0,
                saved_by: "ana".to_string(),
                saved_from: None,
                files: Vec::new(),
            }],
            stacks: Vec::new(),
        }
    }

    fn running(document: &Path, name: &str) -> RunningSave {
        RunningSave {
            document: document.to_path_buf(),
            name: name.to_string(),
            outcome: Arc::new(Mutex::new(None)),
        }
    }

    #[test]
    fn a_save_that_finishes_after_another_picture_opened_updates_its_own_link() {
        let folder = tempfile::tempdir().unwrap();
        let first = folder.path().join("A.json");
        let second = folder.path().join("B.json");
        let link = |id: &str, revision| ServerLink {
            server: "http://localhost:3000".to_string(),
            database: "main".to_string(),
            project: 11,
            target: 17,
            document_id: Some(id.to_string()),
            revision,
            sent: None,
            opened: false,
            name: Some("A".to_string()),
        };
        let id = "0b1c8f9e-7d6a-4c3b-9a8e-1f2d3c4b5a69";
        link(id, None).save(&first).unwrap();
        let other = link("6f7e8d9c-0b1a-4c3d-8e9f-a0b1c2d3e4f5", Some(4));
        other.save(&second).unwrap();
        let target = save_finished_closed(
            &running(&first, "A"),
            Ok((record(id, "A", 1), text_hash("{}"))),
        );
        assert_eq!(target, Some(("http://localhost:3000".to_string(), 11, 17)));
        let saved = ServerLink::load(&first).unwrap();
        assert_eq!(saved.document_id.as_deref(), Some(id));
        assert_eq!(saved.revision, Some(1));
        assert_eq!(saved.sent, Some(text_hash("{}")));
        // The picture open now keeps its own link.
        assert_eq!(ServerLink::load(&second), Some(other));

        // A name changed on the server since is left for the picture's
        // next save to take.
        save_finished_closed(
            &running(&first, "A"),
            Ok((record(id, "Renamed", 2), text_hash("{}"))),
        );
        assert_eq!(ServerLink::load(&first).unwrap().name.as_deref(), Some("A"));
        // A failure changes nothing.
        let before = ServerLink::load(&first);
        assert_eq!(
            save_finished_closed(
                &running(&first, "A"),
                Err(SaveFailure::Failed(Failure::SignedOut))
            ),
            None
        );
        assert_eq!(ServerLink::load(&first), before);
    }

    #[test]
    fn an_export_waits_for_the_revision_that_holds_its_picture() {
        let mut link = ServerLink {
            server: "http://localhost:3000".to_string(),
            database: "main".to_string(),
            project: 11,
            target: 17,
            ..ServerLink::default()
        };
        assert!(!is_saved(&link, "{}"));
        link.document_id = Some("0b1c8f9e-7d6a-4c3b-9a8e-1f2d3c4b5a69".to_string());
        link.sent = Some(text_hash("{}"));
        // The create has not answered yet.
        assert!(!is_saved(&link, "{}"));
        link.revision = Some(1);
        assert!(is_saved(&link, "{}"));
        assert!(!is_saved(&link, "{\"edited\":true}"));
    }

    /// A check that is due is not due again at the next look, whether or
    /// not a request went out: a missing token or server record is looked
    /// up again only after the interval.
    #[test]
    fn a_due_check_is_not_due_again_until_the_interval_has_passed() {
        let start = Instant::now();
        let tick = Duration::from_millis(250);
        let mut schedule = NewerSchedule::default();
        schedule.saw_front(true);
        assert!(schedule.begin(start, true, false));
        // Nothing was started, as when Studio keeps no token.
        for look in 1..20 {
            schedule.saw_front(true);
            assert!(!schedule.begin(start + tick * look, true, false));
        }
        assert!(schedule.begin(start + NEWER_CHECK_EVERY, true, false));
        assert!(!schedule.begin(start + NEWER_CHECK_EVERY + tick, true, false));
    }

    /// The window coming to the front asks at once only when the last
    /// check is a few seconds old, and asks after that otherwise.
    #[test]
    fn coming_to_the_front_asks_no_sooner_than_the_shortest_interval() {
        let start = Instant::now();
        let second = Duration::from_secs(1);
        let mut schedule = NewerSchedule::default();
        schedule.saw_front(true);
        assert!(schedule.begin(start, true, false));
        // To the back and to the front again a second later.
        schedule.saw_front(false);
        assert!(!schedule.begin(start + second, false, false));
        schedule.saw_front(true);
        assert!(!schedule.begin(start + second, true, false));
        // The check it asked for goes once the shortest interval is over.
        schedule.saw_front(true);
        assert!(schedule.begin(start + NEWER_CHECK_AT_LEAST, true, false));
        assert!(!schedule.begin(start + NEWER_CHECK_AT_LEAST * 2, true, false));
        // Long after the last check, coming to the front asks at once.
        schedule.saw_front(false);
        schedule.saw_front(true);
        let later = start + NEWER_CHECK_AT_LEAST * 3;
        assert!(schedule.begin(later, true, false));
    }

    /// Nothing is asked while the window is behind, or while a check or a
    /// save is under way. A check wanted then goes afterwards.
    #[test]
    fn no_check_starts_behind_other_windows_or_during_a_save() {
        let start = Instant::now();
        let mut schedule = NewerSchedule::default();
        schedule.saw_front(false);
        assert!(!schedule.begin(start, false, false));
        schedule.saw_front(true);
        assert!(!schedule.begin(start, true, true));
        assert!(schedule.begin(start, true, false));
    }

    /// The window coming back to the front while a check waits for its
    /// answer, as after a Keychain prompt, asks for no second check, and
    /// the interval runs from the answer.
    #[test]
    fn an_answer_is_fresh_for_the_whole_interval() {
        let start = Instant::now();
        let mut schedule = NewerSchedule::default();
        schedule.saw_front(true);
        assert!(schedule.begin(start, true, false));
        schedule.saw_front(false);
        schedule.saw_front(true);
        let answered = start + NEWER_CHECK_AT_LEAST * 4;
        schedule.answered(answered);
        assert!(!schedule.begin(answered + NEWER_CHECK_AT_LEAST, true, false));
        assert!(!schedule.begin(start + NEWER_CHECK_EVERY, true, false));
        assert!(schedule.begin(answered + NEWER_CHECK_EVERY, true, false));
        // An answer that was dropped is asked for again soon.
        schedule.answered(answered + NEWER_CHECK_EVERY);
        schedule.ask_again_soon();
        let again = answered + NEWER_CHECK_EVERY + NEWER_CHECK_AT_LEAST;
        assert!(!schedule.begin(again - Duration::from_secs(1), true, false));
        assert!(schedule.begin(again, true, false));
    }

    /// An answer taken while a save runs, or after a save finished since
    /// the check started, may be the save's own revision, which is not a
    /// change made elsewhere.
    #[test]
    fn an_answer_that_a_save_overlapped_is_dropped() {
        assert!(answer_stands(true, false, 2, 2));
        assert!(!answer_stands(true, true, 2, 2));
        assert!(!answer_stands(true, false, 2, 3));
        assert!(!answer_stands(false, false, 2, 2));
    }

    #[test]
    fn a_newer_revision_says_who_changed_the_picture_and_where() {
        let mut newest = record("a", "Iris", 4);
        let entry = newest.revisions.last_mut().unwrap();
        entry.saved_by = "ana".to_string();
        entry.saved_from = Some(SAVED_FROM_WEB.to_string());
        // The revision this computer has is not newer than itself.
        assert_eq!(NewerRevision::of(&newest, 4), None);
        assert_eq!(NewerRevision::of(&newest, 5), None);
        let newer = NewerRevision::of(&newest, 3).unwrap();
        assert_eq!(newer.revision, 4);
        assert_eq!(newer.line(), "Changed in PSF Guard by ana");

        newest.revisions.last_mut().unwrap().saved_from = Some("Dome PC".to_string());
        assert_eq!(
            NewerRevision::of(&newest, 3).unwrap().line(),
            "Changed on Dome PC by ana"
        );
        // A server without accounts names no one.
        let entry = newest.revisions.last_mut().unwrap();
        entry.saved_by = "this computer".to_string();
        entry.saved_from = Some(SAVED_FROM_WEB.to_string());
        assert_eq!(
            NewerRevision::of(&newest, 3).unwrap().line(),
            "Changed in PSF Guard"
        );
        newest.revisions.last_mut().unwrap().saved_from = None;
        assert_eq!(
            NewerRevision::of(&newest, 3).unwrap().line(),
            "Changed on another computer"
        );
    }

    #[test]
    fn a_variant_is_named_after_its_picture() {
        assert_eq!(variant_name("M 27"), "M 27 (variant)");
        assert_eq!(variant_name("M 27 (variant)"), "M 27 (variant 2)");
        assert_eq!(variant_name("M 27 (variant 9)"), "M 27 (variant 10)");
        assert_eq!(variant_name("M 27 (copy)"), "M 27 (copy) (variant)");
        let long = "x".repeat(super::super::panes::MAX_PICTURE_NAME);
        let named = variant_name(&long);
        assert!(named.ends_with(" (variant)"));
        assert_eq!(named.chars().count(), super::super::panes::MAX_PICTURE_NAME);
    }

    #[test]
    fn only_a_uuid_is_taken_as_a_document_id() {
        let id = "0b1c8f9e-7d6a-4c3b-9a8e-1f2d3c4b5a69";
        assert!(is_document_id(id));
        assert_eq!(short_id(id), "0b1c8f9e");
        assert!(!is_document_id(&id.to_uppercase()));
        assert!(!is_document_id("0b1c8f9e7d6a4c3b9a8e1f2d3c4b5a69"));
        assert!(!is_document_id("../../etc"));
        assert!(!is_document_id("ééééééééé"));
        assert!(!is_document_id(""));
        // A name is made from any id without splitting a character.
        assert_eq!(short_id("éé-é"), "ééé");
        assert_eq!(short_id(""), "");
    }

    #[test]
    fn the_stacks_a_picture_was_made_from_come_from_its_sources() {
        let folder = tempfile::tempdir().unwrap();
        let document = folder.path().join("Iris.json");
        std::fs::create_dir_all(folder.path().join("Iris.sources")).unwrap();
        std::fs::write(
            folder.path().join("Iris.sources/sources.json"),
            r#"[{"filter_name":"Ha","job_id":"j","group_index":0,"artifact_revision":"r","role":"red"},
                {"filter_name":"R","job_id":"k","group_index":1,"artifact_revision":"s","role":"red",
                 "stacked":{"nucleus":[1.0,2.0],"path":[[0.0,1.0],[2.0,3.0]]}}]"#,
        )
        .unwrap();
        // A stack made on a comet is marked as one.
        assert_eq!(
            stacks_of(&document),
            json!([{"filter_name":"Ha","job_id":"j","group_index":0,"artifact_revision":"r",
                "reference_image_id":null,"width":null,"height":null},
                {"filter_name":"R","job_id":"k","group_index":1,"artifact_revision":"s",
                "reference_image_id":null,"width":null,"height":null,"comet":true}])
        );
        assert_eq!(stacks_of(&folder.path().join("Other.json")), json!([]));
    }

    #[test]
    fn a_layer_s_file_is_fetched_only_when_this_computer_lacks_it() {
        use crate::studio_model::{layer_files_folder, FileStamp, LayerFile};
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("out.tif");
        std::fs::write(&file, b"pixels").unwrap();
        let stamp = FileStamp::of(&file).unwrap();
        let mut document = Document::new("Iris");
        let layer_file = LayerFile {
            name: "out.tif".to_string(),
            stamp: stamp.clone(),
            follows: Some(file.clone()),
            origin: None,
        };
        // Two layers that show the same content name one file.
        document.add_file_layer("Retouched", layer_file.clone());
        document.add_file_layer("Retouched again", layer_file.clone());
        assert_eq!(
            layer_files(&document),
            [(
                stamp.sha256.clone(),
                "out.tif".to_string(),
                format!("{}.tif", stamp.sha256)
            )]
        );
        let document_path = folder.path().join("Iris.json");
        // No server answers at this address.
        let client = Client::new("http://127.0.0.1:9", None);
        // A file the revision does not hold stayed on another computer: no
        // request is made, and the layer is kept.
        let text = localize(&client, "main", &[], &document.to_json(), &document_path).unwrap();
        assert_eq!(Document::from_json(&text).unwrap(), document);
        // The picture's own copy is there: no request is made either.
        let files = layer_files_folder(&document_path);
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join(layer_file.stored_name()), b"pixels").unwrap();
        let uses = [FileUse {
            role: LAYER_FILE_ROLE.to_string(),
            sha256: stamp.sha256.clone(),
            name: Some("out.tif".to_string()),
        }];
        assert!(localize(&client, "main", &uses, &document.to_json(), &document_path).is_ok());
        // Without the copy, the file is asked of the server, which fails
        // here; a revision from before file layers names it as edited.
        std::fs::remove_file(files.join(layer_file.stored_name())).unwrap();
        assert!(localize(&client, "main", &uses, &document.to_json(), &document_path).is_err());
        let before = [FileUse {
            role: EDITED_ROLE.to_string(),
            ..uses[0].clone()
        }];
        assert!(localize(
            &client,
            "main",
            &before,
            &document.to_json(),
            &document_path
        )
        .is_err());
        // Nothing half-fetched is left in the folder.
        assert_eq!(std::fs::read_dir(&files).unwrap().count(), 0);
    }
}
