//! Opt-in local storage. Paths come only from the launcher, never IPC commands.
use crate::ProtocolError;
use psf_guard_director_core::geometry::{Constraints, CONSTRAINTS_VERSION};
use psf_guard_director_core::preparation::{
    Command, Completion, Context, Error as PreparationError, Estimates, Next,
};
use psf_guard_director_core::program::{Configuration, LocalState, Program, PROGRAM_VERSION};
use psf_guard_director_core::{Request, State};
use psf_guard_director_ledger::preparation::{
    Event as PreparationEvent, Record as PreparationRecord,
};
use psf_guard_director_ledger::program::CaptureBinding;
use psf_guard_director_ledger::{
    Attempt, Error, Evidence, ExecutionEvent, Ledger, LedgerInfo, Reservation,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_EVENT_PAGE: usize = 64;
pub const MAX_PREPARATION_EVENT_PAGE: usize = 32;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    CheckQualityProbe {
        goal_id: String,
        attempt_id: String,
        recipe: Box<psf_guard_director_core::program::Recipe>,
        constraints: Box<Constraints>,
        state: State,
        #[serde(skip)]
        recovery: Option<(Box<psf_guard_director_core::recovery::Snapshot>, u64)>,
    },
    CheckGeometryPendingDispatch {
        command: Box<Command>,
        configuration: Box<Configuration>,
        constraints: Box<Constraints>,
        state: State,
    },
    CheckGeometryCaptureDispatch {
        preparation_id: String,
        capture_id: String,
        configuration: Box<Configuration>,
        constraints: Box<Constraints>,
        state: State,
    },
    OpenGeometry {
        program: Box<Program>,
        constraints: Box<Constraints>,
        state: State,
    },
    EvaluateGeometry {
        constraints: Box<Constraints>,
        state: State,
    },
    /// What moonlight costs the work that is left. Read only.
    MoonlightCosts {
        state: State,
    },
    BeginGeometryPreparation {
        preparation_id: String,
        goal_id: String,
        local: Box<LocalState>,
        estimates: Estimates,
        constraints: Box<Constraints>,
        state: State,
    },
    AdvanceGeometryPreparation {
        preparation_id: String,
        configuration: Box<Configuration>,
        constraints: Box<Constraints>,
        state: State,
    },
    ReserveGeometryPrepared {
        preparation_id: String,
        capture_id: String,
        configuration: Box<Configuration>,
        constraints: Box<Constraints>,
        state: State,
    },
    Evaluate {
        state: State,
    },
    UnresolvedAttempt {},
    Open {
        request: Request,
    },
    OpenProgram {
        program: Box<Program>,
        state: State,
    },
    BeginProgramPreparation {
        preparation_id: String,
        goal_id: String,
        local: Box<LocalState>,
        estimates: Estimates,
        state: State,
    },
    AdvanceProgramPreparation {
        preparation_id: String,
        configuration: Box<Configuration>,
        state: State,
    },
    ReserveProgramPrepared {
        preparation_id: String,
        capture_id: String,
        configuration: Box<Configuration>,
        state: State,
    },
    CaptureBinding {
        capture_id: String,
    },
    Reserve {
        capture_id: String,
        state: State,
    },
    Record {
        capture_id: String,
        evidence: Evidence,
    },
    Attempt {
        capture_id: String,
    },
    Events {
        after: u64,
        limit: usize,
    },
    BeginPreparation {
        preparation_id: String,
        context: Context,
        estimates: Estimates,
        state: State,
    },
    AdvancePreparation {
        preparation_id: String,
        state: State,
    },
    CompletePreparation {
        completion: Completion,
    },
    Preparation {
        preparation_id: String,
    },
    ActivePreparation {},
    ClosePreparation {
        preparation_id: String,
    },
    ReservePrepared {
        preparation_id: String,
        capture_id: String,
        state: State,
    },
    PreparationEvents {
        after: u64,
        limit: usize,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum StorageReply {
    RecoveryBlocked {
        code: crate::recovery::Error,
    },
    /// IPC 8: both dispatch checks return the exact input state's time and an
    /// inclusive latest start. A non-Acquire decision always has a null bound.
    /// Hosts must include elapsed IPC/hook time and recheck native safety before
    /// dispatch; this reply neither grants one-shot authority nor permits replay.
    DispatchChecked {
        decision: psf_guard_director_core::Decision,
        evaluated_at_ms: u64,
        #[serde(deserialize_with = "Option::deserialize")]
        latest_start_ms: Option<u64>,
    },
    GeometryOpened {
        info: LedgerInfo,
        program_version: u32,
        constraints_version: u32,
    },
    MoonlightCosted {
        costs: Vec<psf_guard_director_core::geometry::MoonlightCost>,
    },
    Evaluated {
        decision: psf_guard_director_core::Decision,
    },
    Opened {
        info: LedgerInfo,
    },
    ProgramOpened {
        info: LedgerInfo,
        program_version: u32,
    },
    CaptureBindingFound {
        #[serde(deserialize_with = "Option::deserialize")]
        binding: Option<Box<CaptureBinding>>,
    },
    Reserved {
        outcome: Reservation,
    },
    Recorded {
        attempt: Attempt,
    },
    Found {
        #[serde(deserialize_with = "Option::deserialize")]
        attempt: Option<Attempt>,
    },
    Events {
        events: Vec<ExecutionEvent>,
        next_cursor: u64,
    },
    PreparationStarted {
        created: bool,
        record: PreparationRecord,
    },
    PreparationAdvanced {
        next: Next,
    },
    PreparationRecorded {
        record: PreparationRecord,
    },
    PreparationFound {
        #[serde(deserialize_with = "Option::deserialize")]
        record: Option<PreparationRecord>,
    },
    PreparationClosed {
        record: PreparationRecord,
    },
    PreparationEvents {
        events: Vec<PreparationEvent>,
        next_cursor: u64,
    },
    Error {
        code: StorageError,
    },
}

impl Operation {
    pub(crate) fn acquisition_state_mut(&mut self) -> Option<&mut State> {
        match self {
            Self::CheckGeometryPendingDispatch { state, .. }
            | Self::CheckGeometryCaptureDispatch { state, .. }
            | Self::EvaluateGeometry { state, .. }
            | Self::MoonlightCosts { state }
            | Self::BeginGeometryPreparation { state, .. }
            | Self::AdvanceGeometryPreparation { state, .. }
            | Self::ReserveGeometryPrepared { state, .. }
            | Self::Evaluate { state }
            | Self::BeginProgramPreparation { state, .. }
            | Self::AdvanceProgramPreparation { state, .. }
            | Self::ReserveProgramPrepared { state, .. }
            | Self::Reserve { state, .. }
            | Self::BeginPreparation { state, .. }
            | Self::AdvancePreparation { state, .. }
            | Self::ReservePrepared { state, .. } => Some(state),
            Self::OpenGeometry { .. }
            | Self::Open { .. }
            | Self::OpenProgram { .. }
            | Self::CaptureBinding { .. }
            | Self::Record { .. }
            | Self::Attempt { .. }
            | Self::Events { .. }
            | Self::CompletePreparation { .. }
            | Self::Preparation { .. }
            | Self::ActivePreparation {}
            | Self::ClosePreparation { .. }
            | Self::PreparationEvents { .. }
            | Self::UnresolvedAttempt {}
            | Self::CheckQualityProbe { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StorageError {
    Disabled,
    NotOpen,
    AlreadyOpen,
    InvalidInput,
    InvalidSnapshot,
    InvalidProgram,
    InvalidDirectory,
    Unavailable,
    Busy,
    ForeignDatabase,
    UnsupportedSchema,
    UnsupportedEngine,
    UnsupportedStorage,
    AssignmentMismatch,
    UnknownCapture,
    ConflictingEvidence,
    CorruptLedger,
    PreparationNotSelected,
    InvalidCompletion,
    ClockRegression,
}

impl From<Error> for StorageError {
    fn from(error: Error) -> Self {
        match error {
            Error::InvalidInput => Self::InvalidInput,
            Error::Planner(_) => Self::InvalidSnapshot,
            Error::Program(_) => Self::InvalidProgram,
            Error::Geometry(error) => match error {
                psf_guard_director_core::geometry::Error::Preparation(error) => {
                    Self::from(Error::Preparation(error))
                }
                psf_guard_director_core::geometry::Error::Program(error) => {
                    Self::from(Error::Program(error))
                }
                psf_guard_director_core::geometry::Error::InvalidCheckpoint => Self::CorruptLedger,
                _ => Self::InvalidSnapshot,
            },
            Error::Preparation(error) => match error {
                PreparationError::NotSelected => Self::PreparationNotSelected,
                PreparationError::InvalidCompletion => Self::InvalidCompletion,
                PreparationError::ConflictingCompletion => Self::ConflictingEvidence,
                PreparationError::ClockRegression => Self::ClockRegression,
                PreparationError::InvalidCheckpoint => Self::CorruptLedger,
                _ => Self::InvalidSnapshot,
            },
            Error::ForeignDatabase => Self::ForeignDatabase,
            Error::UnsupportedSchema => Self::UnsupportedSchema,
            Error::UnsupportedEngine => Self::UnsupportedEngine,
            Error::UnsupportedStorage => Self::UnsupportedStorage,
            Error::AssignmentMismatch => Self::AssignmentMismatch,
            Error::UnknownCapture => Self::UnknownCapture,
            Error::ConflictingEvidence => Self::ConflictingEvidence,
            Error::CorruptLedger | Error::Json(_) => Self::CorruptLedger,
            Error::Sqlite(error) => match error.sqlite_error_code() {
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                    Self::Busy
                }
                _ => Self::Unavailable,
            },
        }
    }
}

pub struct Storage {
    path: PathBuf,
    ledger: Option<Ledger>,
    // Hold the OS lock until this storage owner (including any blocking task) ends.
    // Process death releases it. Never unlink the lock file: that permits split locks.
    // Fields drop in declaration order: release this only after SQLite closes.
    _lease: File,
}

impl Storage {
    pub(crate) fn is_open(&self) -> bool {
        self.ledger.is_some()
    }
    /// The host supplies a private, existing absolute directory for one rig/profile.
    /// No directory creation, catalog discovery, or wire-supplied paths are allowed.
    pub fn acquire(directory: &Path) -> Result<Self, StorageError> {
        if !directory.is_absolute() || !directory.is_dir() {
            return Err(StorageError::InvalidDirectory);
        }
        let directory = directory
            .canonicalize()
            .map_err(|_| StorageError::InvalidDirectory)?;
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("director-runtime.lock"))
            .map_err(acquisition_io_error)?;
        lease.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => StorageError::Busy,
            std::fs::TryLockError::Error(error) => acquisition_io_error(error),
        })?;
        Ok(Self {
            path: directory.join("execution.sqlite"),
            _lease: lease,
            ledger: None,
        })
    }

    /// A previous process may have exited before the OS finishes releasing its
    /// handles. Wait only for contention, never steal ownership or retry I/O errors.
    pub async fn acquire_for_startup(directory: &Path) -> Result<Self, StorageError> {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match Self::acquire(directory) {
                    Err(StorageError::Busy) => tokio::time::sleep(Duration::from_millis(25)).await,
                    result => return result,
                }
            }
        })
        .await
        .unwrap_or(Err(StorageError::Busy))
    }

    pub fn handle(
        &mut self,
        operation: Operation,
        rig_id: &str,
    ) -> Result<StorageReply, ProtocolError> {
        if self
            .ledger
            .as_ref()
            .is_some_and(|ledger| ledger.info().rig_id != rig_id)
        {
            return Err(ProtocolError::WrongRig);
        }
        match &operation {
            Operation::OpenGeometry {
                program,
                constraints,
                state,
            } if program.assignment.rig_id != rig_id
                || program.configuration.rig_id != rig_id
                || constraints.rig.rig_id != rig_id
                || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::BeginGeometryPreparation {
                local,
                constraints,
                state,
                ..
            } if local.configuration.rig_id != rig_id
                || constraints.rig.rig_id != rig_id
                || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::CheckGeometryPendingDispatch {
                configuration,
                constraints,
                state,
                ..
            }
            | Operation::CheckGeometryCaptureDispatch {
                configuration,
                constraints,
                state,
                ..
            }
            | Operation::AdvanceGeometryPreparation {
                configuration,
                constraints,
                state,
                ..
            }
            | Operation::ReserveGeometryPrepared {
                configuration,
                constraints,
                state,
                ..
            } if configuration.rig_id != rig_id
                || constraints.rig.rig_id != rig_id
                || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::EvaluateGeometry { constraints, state }
                if constraints.rig.rig_id != rig_id || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::OpenProgram { program, state }
                if program.assignment.rig_id != rig_id
                    || program.configuration.rig_id != rig_id
                    || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::BeginProgramPreparation { local, state, .. }
                if local.configuration.rig_id != rig_id || state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::AdvanceProgramPreparation {
                configuration,
                state,
                ..
            }
            | Operation::ReserveProgramPrepared {
                configuration,
                state,
                ..
            } if configuration.rig_id != rig_id || state.rig_id != rig_id => {
                return Err(ProtocolError::WrongRig)
            }
            Operation::Open { request }
                if request.assignment.rig_id != rig_id || request.state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            Operation::Reserve { state, .. }
            | Operation::Evaluate { state }
            | Operation::MoonlightCosts { state }
            | Operation::BeginPreparation { state, .. }
            | Operation::AdvancePreparation { state, .. }
            | Operation::ReservePrepared { state, .. }
                if state.rig_id != rig_id =>
            {
                return Err(ProtocolError::WrongRig)
            }
            _ => {}
        }
        Ok(self
            .apply(operation)
            .unwrap_or_else(|code| StorageReply::Error { code }))
    }

    fn apply(&mut self, operation: Operation) -> Result<StorageReply, StorageError> {
        if let Operation::OpenGeometry {
            program,
            constraints,
            state,
        } = operation
        {
            if self.ledger.is_some() {
                return Err(StorageError::AlreadyOpen);
            }
            let ledger = Ledger::open_geometry(&self.path, *program, *constraints, state)?;
            let info = ledger.info();
            self.ledger = Some(ledger);
            return Ok(StorageReply::GeometryOpened {
                info,
                program_version: PROGRAM_VERSION,
                constraints_version: CONSTRAINTS_VERSION,
            });
        }
        if let Operation::OpenProgram { program, state } = operation {
            if self.ledger.is_some() {
                return Err(StorageError::AlreadyOpen);
            }
            let ledger = Ledger::open_program(&self.path, *program, state)?;
            let info = ledger.info();
            self.ledger = Some(ledger);
            return Ok(StorageReply::ProgramOpened {
                info,
                program_version: PROGRAM_VERSION,
            });
        }
        if let Operation::Open { request } = operation {
            if self.ledger.is_some() {
                return Err(StorageError::AlreadyOpen);
            }
            if request.contract_version != psf_guard_director_core::CONTRACT_VERSION {
                return Err(StorageError::InvalidSnapshot);
            }
            let ledger = Ledger::open(&self.path, request.assignment, request.state)?;
            let info = ledger.info();
            self.ledger = Some(ledger);
            return Ok(StorageReply::Opened { info });
        }
        let ledger = self.ledger.as_mut().ok_or(StorageError::NotOpen)?;
        Ok(match operation {
            Operation::CheckQualityProbe {
                goal_id,
                attempt_id,
                recipe,
                constraints,
                state,
                recovery,
            } => {
                let (recovery, recovery_now_ms) = recovery.ok_or(StorageError::InvalidInput)?;
                let check = ledger.check_quality_probe_at(
                    psf_guard_director_core::geometry::QualityProbe {
                        goal_id: &goal_id,
                        attempt_id: &attempt_id,
                        reference_recipe: &recipe,
                    },
                    &constraints,
                    &state,
                    &recovery,
                    recovery_now_ms,
                )?;
                StorageReply::DispatchChecked {
                    decision: check.decision,
                    evaluated_at_ms: check.evaluated_at_ms,
                    latest_start_ms: check.latest_start_ms,
                }
            }
            Operation::CheckGeometryPendingDispatch {
                command,
                configuration,
                constraints,
                state,
            } => {
                let check = ledger.check_geometry_pending_dispatch_deadline(
                    &command,
                    state,
                    &configuration,
                    &constraints,
                )?;
                StorageReply::DispatchChecked {
                    decision: check.decision,
                    evaluated_at_ms: check.evaluated_at_ms,
                    latest_start_ms: check.latest_start_ms,
                }
            }
            Operation::CheckGeometryCaptureDispatch {
                preparation_id,
                capture_id,
                configuration,
                constraints,
                state,
            } => {
                let check = ledger.check_geometry_capture_dispatch_deadline(
                    &preparation_id,
                    &capture_id,
                    state,
                    &configuration,
                    &constraints,
                )?;
                StorageReply::DispatchChecked {
                    decision: check.decision,
                    evaluated_at_ms: check.evaluated_at_ms,
                    latest_start_ms: check.latest_start_ms,
                }
            }
            Operation::EvaluateGeometry { constraints, state } => StorageReply::Evaluated {
                decision: ledger.evaluate_geometry(state, &constraints)?,
            },
            Operation::MoonlightCosts { state } => StorageReply::MoonlightCosted {
                costs: ledger.moonlight_costs(state)?,
            },
            Operation::BeginGeometryPreparation {
                preparation_id,
                goal_id,
                local,
                estimates,
                constraints,
                state,
            } => {
                let started = ledger.begin_geometry_preparation(
                    &preparation_id,
                    &goal_id,
                    *local,
                    estimates,
                    state,
                    &constraints,
                )?;
                StorageReply::PreparationStarted {
                    created: started.created,
                    record: started.record,
                }
            }
            Operation::AdvanceGeometryPreparation {
                preparation_id,
                configuration,
                constraints,
                state,
            } => StorageReply::PreparationAdvanced {
                next: ledger.advance_geometry_preparation(
                    &preparation_id,
                    state,
                    &configuration,
                    &constraints,
                )?,
            },
            Operation::ReserveGeometryPrepared {
                preparation_id,
                capture_id,
                configuration,
                constraints,
                state,
            } => StorageReply::Reserved {
                outcome: ledger.reserve_geometry_prepared(
                    &preparation_id,
                    &capture_id,
                    state,
                    &configuration,
                    &constraints,
                )?,
            },
            Operation::Evaluate { state } => StorageReply::Evaluated {
                decision: ledger.evaluate(state)?,
            },
            Operation::UnresolvedAttempt {} => StorageReply::Found {
                attempt: ledger.unresolved_attempt()?,
            },
            Operation::Open { .. }
            | Operation::OpenProgram { .. }
            | Operation::OpenGeometry { .. } => unreachable!("handled above"),
            Operation::BeginProgramPreparation {
                preparation_id,
                goal_id,
                local,
                estimates,
                state,
            } => {
                let started = ledger.begin_program_preparation(
                    &preparation_id,
                    &goal_id,
                    *local,
                    estimates,
                    state,
                )?;
                StorageReply::PreparationStarted {
                    created: started.created,
                    record: started.record,
                }
            }
            Operation::AdvanceProgramPreparation {
                preparation_id,
                configuration,
                state,
            } => StorageReply::PreparationAdvanced {
                next: ledger.advance_program_preparation(&preparation_id, state, &configuration)?,
            },
            Operation::ReserveProgramPrepared {
                preparation_id,
                capture_id,
                configuration,
                state,
            } => StorageReply::Reserved {
                outcome: ledger.reserve_program_prepared(
                    &preparation_id,
                    &capture_id,
                    state,
                    &configuration,
                )?,
            },
            Operation::CaptureBinding { capture_id } => StorageReply::CaptureBindingFound {
                binding: ledger.capture_binding(&capture_id)?.map(Box::new),
            },
            Operation::Reserve { capture_id, state } => StorageReply::Reserved {
                outcome: ledger.reserve(&capture_id, state)?,
            },
            Operation::Record {
                capture_id,
                evidence,
            } => StorageReply::Recorded {
                attempt: ledger.record(&capture_id, evidence)?,
            },
            Operation::Attempt { capture_id } => StorageReply::Found {
                attempt: ledger.attempt(&capture_id)?,
            },
            Operation::Events { after, limit } => {
                if limit == 0 || limit > MAX_EVENT_PAGE {
                    return Err(StorageError::InvalidInput);
                }
                let events = ledger.events_after(after, limit)?;
                let next_cursor = events.last().map_or(after, |event| event.sequence);
                StorageReply::Events {
                    events,
                    next_cursor,
                }
            }
            Operation::BeginPreparation {
                preparation_id,
                context,
                estimates,
                state,
            } => {
                let started =
                    ledger.begin_preparation(&preparation_id, context, estimates, state)?;
                StorageReply::PreparationStarted {
                    created: started.created,
                    record: started.record,
                }
            }
            Operation::AdvancePreparation {
                preparation_id,
                state,
            } => StorageReply::PreparationAdvanced {
                next: ledger.advance_preparation(&preparation_id, state)?,
            },
            Operation::CompletePreparation { completion } => StorageReply::PreparationRecorded {
                record: ledger.complete_preparation(completion)?,
            },
            Operation::Preparation { preparation_id } => StorageReply::PreparationFound {
                record: ledger.preparation(&preparation_id)?,
            },
            Operation::ActivePreparation {} => StorageReply::PreparationFound {
                record: ledger.active_preparation()?,
            },
            Operation::ClosePreparation { preparation_id } => StorageReply::PreparationClosed {
                record: ledger.close_preparation(&preparation_id)?,
            },
            Operation::ReservePrepared {
                preparation_id,
                capture_id,
                state,
            } => StorageReply::Reserved {
                outcome: ledger.reserve_prepared(&preparation_id, &capture_id, state)?,
            },
            Operation::PreparationEvents { after, limit } => {
                if limit == 0 || limit > MAX_PREPARATION_EVENT_PAGE {
                    return Err(StorageError::InvalidInput);
                }
                let events = ledger.preparation_events_after(after, limit)?;
                let next_cursor = events.last().map_or(after, |event| event.sequence);
                StorageReply::PreparationEvents {
                    events,
                    next_cursor,
                }
            }
        })
    }
}

fn acquisition_io_error(error: std::io::Error) -> StorageError {
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(32 | 33)) {
        return StorageError::Busy;
    }
    if error.kind() == std::io::ErrorKind::WouldBlock {
        StorageError::Busy
    } else {
        StorageError::Unavailable
    }
}

/// Run SQLite off the async pipe executor. An abandoned request may have committed:
/// keep evidence, release ownership only when the operation finishes, and require
/// the next session to recover by capture ID instead of replaying dispatch.
pub async fn settled_for_weather_resume(
    storage: &mut Option<Storage>,
    rig_id: &str,
) -> Result<bool, ProtocolError> {
    // Startup/workload waits own a private storage lease but have not admitted
    // any execution ledger. A historical or unreadable path is not idle proof.
    if storage
        .as_ref()
        .is_some_and(|owned| owned.ledger.is_none() && matches!(owned.path.try_exists(), Ok(false)))
    {
        return Ok(true);
    }
    if !matches!(
        execute(storage, Operation::UnresolvedAttempt {}, rig_id).await?,
        StorageReply::Found { attempt: None }
    ) {
        return Ok(false);
    }
    Ok(matches!(
        execute(storage, Operation::ActivePreparation {}, rig_id).await?,
        StorageReply::PreparationFound { record: None }
    ))
}

pub async fn execute(
    storage: &mut Option<Storage>,
    operation: Operation,
    rig_id: &str,
) -> Result<StorageReply, ProtocolError> {
    let Some(mut owned) = storage.take() else {
        return Ok(StorageReply::Error {
            code: StorageError::Disabled,
        });
    };
    let rig_id = rig_id.to_owned();
    let (owned, response) = tokio::task::spawn_blocking(move || {
        let response = owned.handle(operation, &rig_id);
        (owned, response)
    })
    .await
    .map_err(|_| ProtocolError::StorageFailure)?;
    *storage = Some(owned);
    response
}
