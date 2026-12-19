//! What a worker and the server send each other over HTTP, under
//! `/api/workers/v1/`. Both sides use these types, so the `psf-guard worker`
//! command and the server it joins always agree on the shape.
//!
//! A worker authenticates every request with `Authorization: Bearer psfw_…`.
//! Requests about one task also send the lease the worker holds on it in
//! [`LEASE_HEADER`]; the server refuses a request whose lease is no longer
//! current.

use serde::{Deserialize, Serialize};

/// The prefix of a worker token. A worker token can register a worker and
/// run the tasks it claims, and nothing else.
pub const TOKEN_PREFIX: &str = "psfw_";

/// Holds the lease id on every request about a task.
pub const LEASE_HEADER: &str = "x-psf-worker-lease";

/// Holds the SHA-256 digest, in lowercase hex, of an uploaded output.
pub const DIGEST_HEADER: &str = "x-psf-sha256";

/// On a running image a worker sends (`PUT …/tasks/{task}/preview`), how
/// many frames the image integrates.
pub const FRAMES_HEADER: &str = "x-psf-frames";

/// The protocol version. A server refuses a worker that speaks another one,
/// and the error message explains which release to install.
pub const PROTOCOL_VERSION: u32 = 1;

/// `POST /api/workers/v1/register`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registration {
    pub protocol: u32,
    /// The worker's name, as Settings › Workers lists it.
    pub name: String,
    /// The PSF Guard release the worker runs.
    pub version: String,
    pub offers: Offers,
    pub files: FileAccess,
}

/// What a worker can run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Offers {
    /// Processor threads the worker may use.
    pub threads: usize,
    /// How many tasks the worker runs at once.
    #[serde(default = "one_slot")]
    pub slots: usize,
    /// The kinds of task the worker takes: what it can run, or the part of
    /// that its `--work` choices list.
    #[serde(default)]
    pub work: Vec<TaskKind>,
    /// The RC-Astro tools the worker takes, with their live schemas. Empty
    /// when rc-astro is not installed there or `--work` leaves it out.
    #[serde(default)]
    pub rc_astro: Vec<seiza_stacking::ExternalToolSchema>,
    /// The Seiza stacking output version the worker stacks with, when it
    /// takes stack builds. A server sends a channel only to a worker whose
    /// version matches its own, so a stack does not change with the
    /// machine that built it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stacking_version: Option<String>,
    /// The PSF Guard release the worker stacks with, when it takes stack
    /// builds: the method and the final pass are PSF Guard's, so a server
    /// sends a channel only to a worker on its own release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stacking_release: Option<String>,
    /// Every provider of a processing step the worker runs, by category:
    /// the RC-Astro tools again, and each of Seiza's models, the noise
    /// model and the sharpen model, when it and ONNX Runtime are installed. A server sends a step only to a worker
    /// that offers its provider at the version the step was planned with.
    /// A worker older than providers sends none; the server then reads its
    /// `rc_astro` tools as offers. `work` does not list
    /// [`TaskKind::ProcessingStep`], so a server older than providers still
    /// reads the registration, and sends the worker RC-Astro steps as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::remote_work::steps::StepOffer>,
    /// The rc-astro the worker found, for Settings › Workers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rc_astro_path: Option<String>,
    /// Whether the worker asks the server for side requests, such as an
    /// RC-Astro license check, and has rc-astro to answer one. A worker
    /// from before side requests lacks the field and is never asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub license_check: bool,
}

fn one_slot() -> usize {
    1
}

/// The most tasks a worker may run at once.
pub const MAX_SLOTS: usize = 16;

/// How a worker reaches the files a task names.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileAccess {
    pub mode: FileMode,
    /// Where the server's folders are on the worker, for shared mode. Empty
    /// in shared mode means the worker sees them at the same paths.
    #[serde(default)]
    pub maps: Vec<PathMap>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(rename = "WorkerFileMode")]
#[serde(rename_all = "snake_case")]
pub enum FileMode {
    /// Every input is downloaded from the server and every output uploaded
    /// to it.
    #[default]
    Remote,
    /// The worker reads inputs and writes outputs on storage it shares with
    /// the server. A file it cannot see there goes through the server.
    Shared,
}

/// One server folder and where the worker sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PathMap {
    pub server: String,
    pub local: String,
}

/// The server's answer to a registration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registered {
    /// The session id every later request names.
    pub session: String,
    /// Seconds a lease lasts without a progress report.
    pub lease_seconds: u64,
    /// Seconds the server holds a claim open before it answers that no
    /// work is ready.
    pub poll_seconds: u64,
    /// For a worker in shared mode: a file the server wrote in its exchange
    /// folder, for the worker to read and answer. See [`ProbeAnswer`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<ExchangeProbe>,
}

/// A file in the server's exchange folder, which tasks' inputs and outputs
/// go through. A worker that can read it and write the reply beside it gets
/// those files by path; one that cannot gets them over HTTP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExchangeProbe {
    /// The probe file's path on the server.
    pub path: String,
    /// The path the reply goes to on the server.
    pub reply_path: String,
}

/// `POST /api/workers/v1/sessions/{session}/probe`: what the worker read
/// from the probe file, after it wrote the same bytes to the reply path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeAnswer {
    /// The probe file's SHA-256 digest, or `None` when the worker could not
    /// read it.
    pub digest: Option<String>,
    /// Why the worker could not read the probe or write the reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Whether the worker shares the exchange folder with the server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeResult {
    pub shared: bool,
    /// Why the server sends this worker's files over HTTP instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST /api/workers/v1/sessions/{session}/claim`: a task for the worker,
/// answered with `200`. `204` means no task was ready within the poll time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Assignment {
    pub task: String,
    pub lease: String,
    pub kind: TaskKind,
    /// What the task is, for the worker's log.
    pub label: String,
    /// The task's spec, as its kind defines it.
    pub spec: serde_json::Value,
    pub inputs: Vec<InputFile>,
    pub outputs: Vec<OutputFile>,
}

/// The kinds of task a worker can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    /// One RC-Astro tool over one image. See
    /// [`crate::remote_work::rc_astro`]. What servers older than providers
    /// send, and what a worker older than providers is sent.
    RcAstroStep,
    /// One channel of a stack build: its frames integrated into a stack.
    StackChannel,
    /// One provider's step over one image: an RC-Astro tool or one of
    /// Seiza's models. See [`crate::remote_work::steps`]. A worker older
    /// than providers is sent an RC-Astro provider's step as
    /// [`TaskKind::RcAstroStep`], which has the same spec.
    ProcessingStep,
}

/// A file the task reads.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputFile {
    pub name: String,
    pub size: u64,
    /// The file's path on the server, sent to a worker in shared mode. The
    /// worker reads it there when its maps reach it and the size matches,
    /// and downloads it otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A file the task writes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputFile {
    pub name: String,
    /// Whether the task fails without it.
    pub required: bool,
    /// Where the worker writes it on the server, sent when the worker shares
    /// the exchange folder. Otherwise the worker uploads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `POST …/tasks/{task}/progress`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    /// How much of the task is done, from 0 to 1.
    pub fraction: f32,
    /// What happened since the server last heard, as the task's kind
    /// defines it, such as each frame a stack decided on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<serde_json::Value>,
    /// The number of the first of `events`, counting from 0 over the whole
    /// task. The server skips events it already has, so a report sent again
    /// after a lost answer does not repeat them.
    #[serde(default)]
    pub first_event: u64,
}

/// The server's answer to a progress report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressReply {
    /// The task was stopped, or went to another worker: the worker drops it.
    pub stop: bool,
    /// The task was stopped, and the server wants what it has: the worker
    /// stops the work at its next checkpoint and completes the task with
    /// it, such as a stack channel with the frames it integrated.
    #[serde(default)]
    pub finish: bool,
    /// How many of the task's events the server has, so the worker sends
    /// only the ones after them.
    #[serde(default)]
    pub events_received: u64,
}

/// `POST …/tasks/{task}/complete`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Completion {
    /// The task's result, as its kind defines it.
    pub result: serde_json::Value,
    /// Every output the worker wrote or uploaded.
    pub outputs: Vec<WrittenOutput>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WrittenOutput {
    pub name: String,
    pub size: u64,
    /// SHA-256 in lowercase hex. The server checks it before it uses the
    /// file.
    pub sha256: String,
}

/// `POST …/tasks/{task}/fail`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Failure {
    pub error: String,
    /// What made the task fail. A worker older than this field sends none.
    #[serde(default)]
    pub cause: FailureCause,
}

/// What made a task fail, which decides whether another machine may run
/// it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureCause {
    /// The task's inputs, such as a mosaic whose frames joined the canvas
    /// from too few panels: every machine fails the task the same way.
    Inputs,
    /// The machine or anything else, such as running out of memory or a
    /// broken GPU driver: another machine may succeed. A cause from a later
    /// worker that this server does not know is read as this.
    #[default]
    #[serde(other)]
    Other,
}

/// A FITS header card, for sending headers inside a spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeaderCard {
    pub key: String,
    pub value: HeaderValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum HeaderValue {
    Logical(bool),
    Integer(i64),
    Float(f64),
    String(String),
    Raw(String),
}

impl HeaderCard {
    pub fn from_fits(cards: &[(String, seiza_fits::HeaderValue)]) -> Vec<Self> {
        cards
            .iter()
            .map(|(key, value)| Self {
                key: key.clone(),
                value: match value {
                    seiza_fits::HeaderValue::Logical(value) => HeaderValue::Logical(*value),
                    seiza_fits::HeaderValue::Integer(value) => HeaderValue::Integer(*value),
                    seiza_fits::HeaderValue::Float(value) => HeaderValue::Float(*value),
                    seiza_fits::HeaderValue::String(value) => HeaderValue::String(value.clone()),
                    seiza_fits::HeaderValue::Raw(value) => HeaderValue::Raw(value.clone()),
                },
            })
            .collect()
    }

    pub fn to_fits(cards: &[Self]) -> Vec<(String, seiza_fits::HeaderValue)> {
        cards
            .iter()
            .map(|card| {
                (
                    card.key.clone(),
                    match &card.value {
                        HeaderValue::Logical(value) => seiza_fits::HeaderValue::Logical(*value),
                        HeaderValue::Integer(value) => seiza_fits::HeaderValue::Integer(*value),
                        HeaderValue::Float(value) => seiza_fits::HeaderValue::Float(*value),
                        HeaderValue::String(value) => {
                            seiza_fits::HeaderValue::String(value.clone())
                        }
                        HeaderValue::Raw(value) => seiza_fits::HeaderValue::Raw(value.clone()),
                    },
                )
            })
            .collect()
    }
}

/// Whether `name` may name a task's input or output file: lowercase letters,
/// digits, dots, dashes and underscores, not starting with a dot. A name
/// never reaches outside the task's folder.
pub fn valid_file_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"._-".contains(&byte)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_s_cause_is_other_when_a_worker_sends_none_or_one_this_server_does_not_know() {
        let read = |text: &str| serde_json::from_str::<Failure>(text).unwrap().cause;
        assert_eq!(read(r#"{"error":"out of memory"}"#), FailureCause::Other);
        assert_eq!(
            read(r#"{"error":"x","cause":"a_later_cause"}"#),
            FailureCause::Other
        );
        assert_eq!(
            read(r#"{"error":"x","cause":"inputs"}"#),
            FailureCause::Inputs
        );
        let sent = serde_json::to_value(Failure {
            error: "too few panels".into(),
            cause: FailureCause::Inputs,
        })
        .unwrap();
        assert_eq!(sent["cause"], "inputs");
    }

    #[test]
    fn header_cards_survive_the_trip_through_json() {
        let cards = vec![
            (
                "ROWORDER".to_string(),
                seiza_fits::HeaderValue::String("TOP-DOWN".into()),
            ),
            ("EXPTIME".to_string(), seiza_fits::HeaderValue::Float(300.0)),
            ("STACKCNT".to_string(), seiza_fits::HeaderValue::Integer(42)),
            (
                "FLIPPED".to_string(),
                seiza_fits::HeaderValue::Logical(true),
            ),
            ("ODD".to_string(), seiza_fits::HeaderValue::Raw("".into())),
        ];
        let json = serde_json::to_string(&HeaderCard::from_fits(&cards)).unwrap();
        let back: Vec<HeaderCard> = serde_json::from_str(&json).unwrap();
        assert_eq!(HeaderCard::to_fits(&back), cards);
    }

    #[test]
    fn file_names_stay_inside_the_task_folder() {
        for name in ["processed.fits", "stars.fits", "input-1.fits", "a_b"] {
            assert!(valid_file_name(name), "{name}");
        }
        for name in [
            "",
            "../x",
            "a/b",
            ".hidden",
            "Upper.fits",
            "a\\b",
            &"x".repeat(65),
        ] {
            assert!(!valid_file_name(name), "{name}");
        }
    }
}

/// `POST /api/workers/v1/sessions/{session}/side`: something a person asked
/// this worker for that is not work for a slot, answered with `200`. `204`
/// means nothing was asked within the poll time. A worker asks on a
/// connection of its own, so a worker with every slot busy still answers.
/// A server from before side requests answers `404`, and the worker stops
/// asking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SideRequest {
    pub id: String,
    pub kind: SideKind,
}

/// What a side request asks for. A kind a worker does not know is answered
/// with a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideKind {
    /// RC-Astro's account status, checked online: `rc-astro license
    /// --json`, run as the worker's account. The answer is a
    /// [`crate::remote_work::rc_astro::LicenseCheck`].
    RcAstroLicense,
    /// A kind from a later server.
    #[serde(other)]
    Unknown,
}

/// `POST /api/workers/v1/sessions/{session}/side/{id}`: the worker's answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SideAnswer {
    /// The answer, as the request's kind defines it.
    #[serde(default)]
    pub result: serde_json::Value,
    /// Why the worker could not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
