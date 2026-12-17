//! Durable native-operation boundaries. Capture and preparation outboxes have
//! independent cursors; their shared ledger ID and capture link preserve identity.

use super::*;
use psf_guard_director_core::dispatch::DispatchCheck;
use psf_guard_director_core::preparation::{
    Command, Completion, Context, Estimates, Next, Observation, Outcome, Preparation,
};
use psf_guard_director_core::program::LocalState;
use sha2::{Digest, Sha256};
mod capture_dispatch;
mod reducer;
use reducer::Reducer;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    Active,
    Closed,
    Captured,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub preparation_id: String,
    pub lifecycle: Lifecycle,
    pub goal_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub pending: Option<Command>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub halted: Option<Decision>,
    pub observations: Vec<Observation>,
    #[serde(deserialize_with = "Option::deserialize")]
    pub capture_id: Option<String>,
}

pub struct Started {
    /// False returns existing evidence, never a new operation to dispatch.
    pub created: bool,
    pub record: Record,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum EventKind {
    Started {
        context: Context,
        estimates: Estimates,
    },
    Issued {
        command: Command,
        issued_at_ms: u64,
    },
    Completed {
        observation: Observation,
    },
    Halted {
        decision: Decision,
    },
    Closed,
    Captured {
        capture_id: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Event {
    pub schema_version: u32,
    pub ledger_id: String,
    pub sequence: u64,
    pub contract_version: u32,
    pub engine_version: String,
    pub assignment_id: String,
    pub assignment_revision: u64,
    pub rig_id: String,
    pub configuration_id: String,
    pub preparation_id: String,
    pub event: EventKind,
}

pub(super) fn create_tables(connection: &Connection) -> Result<(), Error> {
    connection.execute_batch(
        "CREATE TABLE preparation (
            id TEXT PRIMARY KEY NOT NULL,
            status TEXT NOT NULL CHECK(status IN ('active','closed','captured')),
            checkpoint BLOB NOT NULL,
            checkpoint_digest BLOB NOT NULL CHECK(length(checkpoint_digest)=32),
            capture_id TEXT UNIQUE,
            CHECK((status='captured') = (capture_id IS NOT NULL))
         );
         CREATE UNIQUE INDEX one_active_preparation ON preparation((1)) WHERE status='active';
         CREATE TABLE preparation_event (sequence INTEGER PRIMARY KEY AUTOINCREMENT, payload TEXT NOT NULL);"
    )?;
    Ok(())
}

pub(super) fn has_active(connection: &Connection) -> Result<bool, Error> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM preparation WHERE status='active')",
        [],
        |r| r.get(0),
    )?)
}

struct Stored<'a> {
    preparation: Reducer<'a>,
    lifecycle: Lifecycle,
    capture_id: Option<String>,
}

impl Stored<'_> {
    fn record(&self) -> Record {
        Record {
            preparation_id: self.preparation.id().into(),
            lifecycle: self.lifecycle.clone(),
            goal_id: self.preparation.context().goal_id.clone(),
            pending: self.preparation.pending().cloned(),
            halted: self.preparation.halted().cloned(),
            observations: self.preparation.observations().to_vec(),
            capture_id: self.capture_id.clone(),
        }
    }
}

fn read<'a>(
    connection: &Connection,
    id: &str,
    geometry: Option<&'a BoundGeometry>,
) -> Result<Option<Stored<'a>>, Error> {
    if !valid_id(id) {
        return Err(Error::InvalidInput);
    }
    type StoredRow = (String, Vec<u8>, Vec<u8>, Option<String>);
    let row: Option<StoredRow> = connection
        .query_row(
            "SELECT status,checkpoint,checkpoint_digest,capture_id FROM preparation WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    row.map(|(status, checkpoint, digest, capture_id)| {
        // Integrity check for damaged local storage, not authentication against
        // someone who can rewrite both the checkpoint and its digest.
        if Sha256::digest(&checkpoint).as_slice() != digest {
            return Err(Error::CorruptLedger);
        }
        let preparation = Reducer::restore(&checkpoint, geometry)?;
        let lifecycle = match status.as_str() {
            "active" => Lifecycle::Active,
            "closed" => Lifecycle::Closed,
            "captured" => Lifecycle::Captured,
            _ => return Err(Error::CorruptLedger),
        };
        if preparation.id() != id || (lifecycle == Lifecycle::Captured) != capture_id.is_some() {
            return Err(Error::CorruptLedger);
        }
        Ok(Stored {
            preparation,
            lifecycle,
            capture_id,
        })
    })
    .transpose()
}

fn persist(connection: &Connection, preparation: &Reducer<'_>) -> Result<(), Error> {
    let checkpoint = preparation.checkpoint().map_err(|_| Error::CorruptLedger)?;
    connection.execute(
        "UPDATE preparation SET checkpoint=?1,checkpoint_digest=?2 WHERE id=?3",
        params![
            checkpoint,
            Sha256::digest(&checkpoint).as_slice(),
            preparation.id()
        ],
    )?;
    Ok(())
}

fn append(
    connection: &Connection,
    ledger_id: &str,
    assignment: &Assignment,
    id: &str,
    event: EventKind,
) -> Result<(), Error> {
    let event = Event {
        schema_version: 1,
        ledger_id: ledger_id.into(),
        sequence: 0,
        contract_version: CONTRACT_VERSION,
        engine_version: ENGINE_VERSION.into(),
        assignment_id: assignment.id.clone(),
        assignment_revision: assignment.revision,
        rig_id: assignment.rig_id.clone(),
        configuration_id: assignment.configuration_id.clone(),
        preparation_id: id.into(),
        event,
    };
    connection.execute(
        "INSERT INTO preparation_event(payload) VALUES (?1)",
        [serde_json::to_string(&event)?],
    )?;
    Ok(())
}

fn snapshot(
    connection: &Connection,
    assignment: &Assignment,
    state: State,
) -> Result<Request, Error> {
    Ok(Request {
        contract_version: CONTRACT_VERSION,
        assignment: current_assignment(connection, assignment)?,
        state,
    })
}

impl Ledger {
    /// Begin one resolved preparation. Does not issue any native operation.
    pub fn begin_preparation(
        &mut self,
        id: &str,
        context: Context,
        estimates: Estimates,
        state: State,
    ) -> Result<Started, Error> {
        if self.program.is_some() {
            return Err(Error::ConflictingEvidence);
        }
        self.begin_preparation_inner(id, context, estimates, state, None)
    }

    pub(super) fn begin_preparation_inner(
        &mut self,
        id: &str,
        context: Context,
        estimates: Estimates,
        state: State,
        geometry_input: Option<(&Constraints, LocalState)>,
    ) -> Result<Started, Error> {
        self.check_geometry_mode(geometry_input.is_some())?;
        if !valid_id(id) {
            return Err(Error::InvalidInput);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(stored) = read(&tx, id, self.geometry.as_ref())? {
            if stored.preparation.context() != &context
                || stored.preparation.estimates() != estimates
            {
                return Err(Error::ConflictingEvidence);
            }
            return Ok(Started {
                created: false,
                record: stored.record(),
            });
        }
        let unresolved: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM attempt WHERE status IN ('reserved','uncertain'))",
            [],
            |r| r.get(0),
        )?;
        if unresolved || has_active(&tx)? {
            return Err(Error::ConflictingEvidence);
        }
        let request = snapshot(&tx, &self.assignment, state)?;
        let preparation = match (&self.geometry, geometry_input) {
            (Some(geometry), Some((current, local))) => Reducer::Geometry(Box::new(
                geometry
                    .preparation_with_active(
                        psf_guard_director_core::geometry::PreparationStart {
                            id: id.into(),
                            goal_id: &context.goal_id,
                            local,
                            estimates,
                        },
                        &request,
                        current,
                        selection::read(&tx)?,
                    )
                    .map_err(Error::Geometry)?,
            )),
            (None, None) => Reducer::Legacy(Box::new(
                Preparation::new(id.into(), &request, context.clone(), estimates)
                    .map_err(Error::Preparation)?,
            )),
            _ => return Err(Error::ConflictingEvidence),
        };
        let checkpoint = preparation.checkpoint().map_err(|_| Error::InvalidInput)?;
        if self
            .program
            .as_ref()
            .is_some_and(|p| p.snapshot().observing_preferences.is_some())
        {
            selection::selected(&tx, &context.goal_id, request.state.now_ms)?;
        }
        tx.execute(
            "INSERT INTO preparation(id,status,checkpoint,checkpoint_digest) VALUES (?1,'active',?2,?3)",
            params![id, checkpoint, Sha256::digest(&checkpoint).as_slice()],
        )?;
        append(
            &tx,
            &self.ledger_id,
            &self.assignment,
            id,
            EventKind::Started { context, estimates },
        )?;
        let record = Stored {
            preparation,
            lifecycle: Lifecycle::Active,
            capture_id: None,
        }
        .record();
        tx.commit()?;
        Ok(Started {
            created: true,
            record,
        })
    }

    /// Commit an issued operation before returning Run. A lost response or reopen
    /// returns InFlight, never a second dispatch of the same native action.
    pub fn advance_preparation(&mut self, id: &str, state: State) -> Result<Next, Error> {
        if self.program.is_some() {
            return Err(Error::ConflictingEvidence);
        }
        self.advance_preparation_inner(id, state, None)
    }

    pub(super) fn advance_preparation_inner(
        &mut self,
        id: &str,
        state: State,
        current: Option<&Constraints>,
    ) -> Result<Next, Error> {
        self.check_geometry_mode(current.is_some())?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stored = read(&tx, id, self.geometry.as_ref())?.ok_or(Error::InvalidInput)?;
        if stored.lifecycle != Lifecycle::Active {
            return Err(Error::ConflictingEvidence);
        }
        let old_halt = stored.preparation.halted().cloned();
        let now = state.now_ms;
        let next = stored
            .preparation
            .next(&snapshot(&tx, &self.assignment, state)?, current)?;
        persist(&tx, &stored.preparation)?;
        if let Next::Run(command) = &next {
            append(
                &tx,
                &self.ledger_id,
                &self.assignment,
                id,
                EventKind::Issued {
                    command: command.clone(),
                    issued_at_ms: now,
                },
            )?;
        }
        if old_halt.as_ref() != stored.preparation.halted()
            && let Some(decision) = stored.preparation.halted()
        {
            append(
                &tx,
                &self.ledger_id,
                &self.assignment,
                id,
                EventKind::Halted {
                    decision: decision.clone(),
                },
            )?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// Feasibility after before-hooks, not permission to replay recovered work.
    /// The host still needs its original one-shot command from the live session.
    pub fn check_pending_preparation_dispatch(
        &mut self,
        command: &Command,
        state: State,
    ) -> Result<Decision, Error> {
        if self.program.is_some() {
            return Err(Error::ConflictingEvidence);
        }
        self.check_pending_dispatch_inner(command, state, None)
            .map(|check| check.decision)
    }

    pub(super) fn check_pending_dispatch_inner(
        &mut self,
        command: &Command,
        state: State,
        current: Option<&Constraints>,
    ) -> Result<DispatchCheck, Error> {
        self.check_geometry_mode(current.is_some())?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = &command.preparation_id;
        let mut stored = read(&tx, id, self.geometry.as_ref())?.ok_or(Error::InvalidInput)?;
        if stored.lifecycle != Lifecycle::Active {
            return Err(Error::ConflictingEvidence);
        }
        let old_halt = stored.preparation.halted().cloned();
        let check = stored.preparation.check_pending_dispatch(
            &snapshot(&tx, &self.assignment, state)?,
            command,
            current,
        )?;
        persist(&tx, &stored.preparation)?;
        if old_halt.as_ref() != stored.preparation.halted()
            && let Some(halted) = stored.preparation.halted()
        {
            append(
                &tx,
                &self.ledger_id,
                &self.assignment,
                id,
                EventKind::Halted {
                    decision: halted.clone(),
                },
            )?;
        }
        tx.commit()?;
        Ok(check)
    }

    pub fn complete_preparation(&mut self, completion: Completion) -> Result<Record, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = completion.preparation_id.clone();
        let mut stored = read(&tx, &id, self.geometry.as_ref())?.ok_or(Error::InvalidInput)?;
        let before = stored.preparation.observations().len();
        stored.preparation.complete(completion)?;
        if stored.preparation.observations().len() != before {
            if stored.lifecycle != Lifecycle::Active {
                return Err(Error::ConflictingEvidence);
            }
            persist(&tx, &stored.preparation)?;
            let observation = stored
                .preparation
                .observations()
                .last()
                .ok_or(Error::CorruptLedger)?
                .clone();
            append(
                &tx,
                &self.ledger_id,
                &self.assignment,
                &id,
                EventKind::Completed { observation },
            )?;
        }
        let record = stored.record();
        tx.commit()?;
        Ok(record)
    }

    pub fn preparation(&self, id: &str) -> Result<Option<Record>, Error> {
        Ok(read(&self.connection, id, self.geometry.as_ref())?.map(|stored| stored.record()))
    }

    /// Discover durable work after a lost begin response or host restart. A
    /// returned pending command is evidence, never permission to dispatch it.
    pub fn active_preparation(&mut self) -> Result<Option<Record>, Error> {
        let tx = self.connection.transaction()?;
        let id: Option<String> = tx
            .query_row(
                "SELECT id FROM preparation WHERE status='active'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let record = id
            .map(|id| {
                read(&tx, &id, self.geometry.as_ref())?
                    .map(|stored| stored.record())
                    .ok_or(Error::CorruptLedger)
            })
            .transpose()?;
        tx.commit()?;
        Ok(record)
    }

    /// Explicitly end unused preparation; never discard an unknown operation.
    /// A pending or uncertain action requires positive recovery evidence first.
    pub fn close_preparation(&mut self, id: &str) -> Result<Record, Error> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stored = read(&tx, id, self.geometry.as_ref())?.ok_or(Error::InvalidInput)?;
        if stored.lifecycle != Lifecycle::Active {
            return Ok(stored.record());
        }
        if stored.preparation.pending().is_some()
            || stored
                .preparation
                .observations()
                .iter()
                .any(|o| matches!(o.completion.outcome, Outcome::Uncertain { .. }))
        {
            return Err(Error::ConflictingEvidence);
        }
        tx.execute("UPDATE preparation SET status='closed' WHERE id=?1", [id])?;
        append(
            &tx,
            &self.ledger_id,
            &self.assignment,
            id,
            EventKind::Closed,
        )?;
        stored.lifecycle = Lifecycle::Closed;
        tx.commit()?;
        Ok(stored.record())
    }

    /// Freshly check readiness and atomically link the resulting reservation.
    /// Existing reservations are evidence only and must never be redispatched.
    pub fn reserve_prepared(
        &mut self,
        id: &str,
        capture_id: &str,
        state: State,
    ) -> Result<Reservation, Error> {
        if self.program.is_some() {
            return Err(Error::ConflictingEvidence);
        }
        self.reserve_prepared_inner(id, capture_id, state, None)
    }

    pub(super) fn reserve_prepared_inner(
        &mut self,
        id: &str,
        capture_id: &str,
        state: State,
        current: Option<&Constraints>,
    ) -> Result<Reservation, Error> {
        self.check_geometry_mode(current.is_some())?;
        if !valid_id(capture_id) {
            return Err(Error::InvalidInput);
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut stored = read(&tx, id, self.geometry.as_ref())?.ok_or(Error::InvalidInput)?;
        if stored.lifecycle == Lifecycle::Captured {
            if stored.capture_id.as_deref() != Some(capture_id) {
                return Err(Error::ConflictingEvidence);
            }
            return Ok(Reservation::Existing(
                read_attempt(&tx, capture_id)?.ok_or(Error::CorruptLedger)?,
            ));
        }
        if stored.lifecycle != Lifecycle::Active || !stored.preparation.steps_completed() {
            return Err(Error::ConflictingEvidence);
        }
        if read_attempt(&tx, capture_id)?.is_some() {
            return Err(Error::ConflictingEvidence);
        }
        let now = state.now_ms;
        let next = stored
            .preparation
            .next(&snapshot(&tx, &self.assignment, state)?, current)?;
        persist(&tx, &stored.preparation)?;
        let Next::ReadyToReserve { goal_id } = next else {
            let Next::Decision(decision) = next else {
                return Err(Error::CorruptLedger);
            };
            if stored.preparation.halted().is_some() {
                append(
                    &tx,
                    &self.ledger_id,
                    &self.assignment,
                    id,
                    EventKind::Halted {
                        decision: decision.clone(),
                    },
                )?;
            }
            tx.commit()?;
            return Ok(Reservation::Decision(decision));
        };
        let attempt = insert_attempt(
            &tx,
            &self.ledger_id,
            &self.assignment,
            capture_id,
            goal_id,
            now,
        )?;
        tx.execute(
            "UPDATE preparation SET status='captured',capture_id=?1 WHERE id=?2",
            params![capture_id, id],
        )?;
        append(
            &tx,
            &self.ledger_id,
            &self.assignment,
            id,
            EventKind::Captured {
                capture_id: capture_id.into(),
            },
        )?;
        tx.commit()?;
        Ok(Reservation::Created(attempt))
    }

    /// Separate, replayable preparation outbox. Do not mix its cursor with the
    /// existing capture-event cursor. Neither feed is acknowledged/deleted yet.
    pub fn preparation_events_after(&self, cursor: u64, limit: usize) -> Result<Vec<Event>, Error> {
        if limit == 0 || limit > MAX_EVENT_PAGE || cursor > i64::MAX as u64 {
            return Err(Error::InvalidInput);
        }
        let mut query = self.connection.prepare("SELECT sequence,payload FROM preparation_event WHERE sequence>?1 ORDER BY sequence LIMIT ?2")?;
        let rows = query.query_map(params![cursor as i64, limit as i64], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (sequence, payload) = row?;
            let mut event: Event = serde_json::from_str(&payload)?;
            event.sequence = sequence.try_into().map_err(|_| Error::CorruptLedger)?;
            Ok(event)
        })
        .collect()
    }
}
