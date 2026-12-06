use crate::artifacts::ArtifactStore;
use crate::sandbox::{ComponentTrapError, GameComponentInstance, GameComponentSandboxFactory};
use std::collections::BTreeMap;
use wasm_game_queue_protocol::{
    CanonicalHasher, CommandEnvelope, ComponentDescriptor, DataLoadMode, DomainCommand,
    EventSchedule, ExecutionProfile, LifecycleFailure, LogicalClock, OutcomeStatus,
    QueueCommandKind, QueueCommandPayload, ResponseEnvelope, ResponsePayload, ScheduledEventStep,
    SessionInit, Sha256Digest, SnapshotEnvelope, StaticDataBindingEntry, StaticDataPack,
    StructuredValue,
};

/// Lifecycle states of a `QueueSequencer` per `docs/architecture.md` §5.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum SequencerState {
    Unbound = 0,
    Bootstrap = 1,
    Active = 2,
    Faulted = 3,
}

enum RestoreError {
    Lifecycle(LifecycleFailure),
    Trap(ComponentTrapError),
}

impl From<LifecycleFailure> for RestoreError {
    fn from(f: LifecycleFailure) -> Self {
        RestoreError::Lifecycle(f)
    }
}

impl From<ComponentTrapError> for RestoreError {
    fn from(t: ComponentTrapError) -> Self {
        RestoreError::Trap(t)
    }
}

fn trap_failure(t: ComponentTrapError) -> LifecycleFailure {
    LifecycleFailure::new("GuestTrapped", t.to_string())
}

#[derive(Clone, Debug)]
pub struct QueueSequencerOptions {
    pub emit_state_hash_every_command: bool,
    pub atomic_upgrade_rollback: bool,
}

impl Default for QueueSequencerOptions {
    fn default() -> Self {
        Self {
            emit_state_hash_every_command: false,
            atomic_upgrade_rollback: true,
        }
    }
}

/// Deterministic command queue runner, Next-Event Horizon Scheduler, and host-facing
/// static data namespace lookup API (`docs/architecture.md` §3.1 & §5).
pub struct QueueSequencer<S: ArtifactStore, F: GameComponentSandboxFactory> {
    artifact_store: S,
    sandbox_factory: F,
    options: QueueSequencerOptions,
    static_data_by_namespace: BTreeMap<String, Vec<StaticDataBindingEntry>>,
    active_instance: Option<Box<dyn GameComponentInstance>>,

    state: SequencerState,
    session_id: Option<String>,
    initial_seed: u64,
    genesis_params: StructuredValue,
    execution_profile: ExecutionProfile,
    expected_sequence: u64,
    current_tick: u64,
    next_event_tick: Option<u64>,
    rolling_transcript_digest: Sha256Digest,
    active_logic_digest: Option<Sha256Digest>,
    active_component_descriptor: Option<ComponentDescriptor>,
}

impl<S: ArtifactStore, F: GameComponentSandboxFactory> QueueSequencer<S, F> {
    pub fn new(artifact_store: S, sandbox_factory: F, options: QueueSequencerOptions) -> Self {
        Self {
            artifact_store,
            sandbox_factory,
            options,
            static_data_by_namespace: BTreeMap::new(),
            active_instance: None,
            state: SequencerState::Unbound,
            session_id: None,
            initial_seed: 0,
            genesis_params: StructuredValue::empty(),
            execution_profile: ExecutionProfile::default(),
            expected_sequence: 0,
            current_tick: 0,
            next_event_tick: None,
            rolling_transcript_digest: Sha256Digest::ZERO,
            active_logic_digest: None,
            active_component_descriptor: None,
        }
    }

    pub fn artifact_store(&self) -> &S {
        &self.artifact_store
    }

    pub fn artifact_store_mut(&mut self) -> &mut S {
        &mut self.artifact_store
    }

    pub fn state(&self) -> SequencerState {
        self.state
    }
    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }
    pub fn expected_sequence(&self) -> u64 {
        self.expected_sequence
    }
    pub fn current_tick(&self) -> u64 {
        self.current_tick
    }
    pub fn next_event_tick(&self) -> Option<u64> {
        self.next_event_tick
    }
    pub fn rolling_transcript_digest(&self) -> Sha256Digest {
        self.rolling_transcript_digest
    }
    pub fn active_logic_digest(&self) -> Option<Sha256Digest> {
        self.active_logic_digest
    }
    pub fn active_component_descriptor(&self) -> Option<&ComponentDescriptor> {
        self.active_component_descriptor.as_ref()
    }

    pub fn compacted_static_data_manifest(&self) -> Vec<StaticDataBindingEntry> {
        let mut out = Vec::new();
        for chain in self.static_data_by_namespace.values() {
            out.extend(chain.iter().cloned());
        }
        out
    }

    // --- Host checkpoints (outside the command stream) ---

    /// Computes the guest's current state digest without processing a command (`None` unless
    /// Active). Clients use it for the `claimed_state_digest` of a segment upload.
    pub fn current_state_digest(&mut self) -> Option<Sha256Digest> {
        if self.state != SequencerState::Active {
            return None;
        }
        match self.active_instance.as_mut()?.compute_state_hash() {
            Ok(d) => Some(d),
            Err(_) => {
                self.state = SequencerState::Faulted;
                self.active_instance = None;
                None
            }
        }
    }

    /// Captures the session as a `WGQS` snapshot without processing a command, so the rolling
    /// transcript is untouched. `sequence` is the next expected command sequence and the
    /// transcript covers every command before it. Validation servers store these checkpoints
    /// and resume later segments from them with [`Self::resume_from_snapshot`].
    pub fn capture_snapshot(&mut self) -> Result<SnapshotEnvelope, LifecycleFailure> {
        if self.state != SequencerState::Active {
            return Err(LifecycleFailure::new(
                "InvalidLifecycleState",
                format!(
                    "capture_snapshot requires Active state, found {:?}.",
                    self.state
                ),
            ));
        }
        let tick = self.current_tick;
        let guest_snapshot = match self.active_instance.as_mut().unwrap().export_state(tick) {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Err(fail),
            Err(t) => {
                self.state = SequencerState::Faulted;
                self.active_instance = None;
                return Err(trap_failure(t));
            }
        };
        if guest_snapshot.schedule.try_resolve_target_tick(tick) != Some(self.next_event_tick) {
            return Err(LifecycleFailure::new(
                "SnapshotScheduleMismatch",
                "Exported snapshot schedule did not match active NextEventTick.",
            ));
        }

        let session_id = self.session_id.clone().unwrap_or_default();
        let logic_digest = self.active_logic_digest.unwrap();
        let logic_version = self
            .active_component_descriptor
            .as_ref()
            .unwrap()
            .logic_version;
        let manifest = self.compacted_static_data_manifest();
        let snapshot_digest = CanonicalHasher::compute_snapshot_digest(
            &session_id,
            self.expected_sequence,
            tick,
            self.next_event_tick,
            &self.execution_profile,
            self.rolling_transcript_digest,
            logic_digest,
            logic_version,
            &manifest,
            &guest_snapshot,
        );
        Ok(SnapshotEnvelope {
            session_id,
            sequence: self.expected_sequence,
            logical_tick: tick,
            next_event_tick: self.next_event_tick,
            execution_profile: self.execution_profile.clone(),
            rolling_transcript_digest: self.rolling_transcript_digest,
            logic_digest,
            logic_version,
            static_data_manifest: manifest,
            guest_snapshot,
            snapshot_digest,
        })
    }

    /// Resumes an `Unbound` sequencer from a checkpoint made by [`Self::capture_snapshot`]
    /// without processing a command: the next expected sequence, tick and rolling transcript
    /// continue exactly where the checkpoint left off. Returns the restored state digest.
    pub fn resume_from_snapshot(
        &mut self,
        snapshot: &SnapshotEnvelope,
    ) -> Result<Sha256Digest, LifecycleFailure> {
        if self.state != SequencerState::Unbound {
            return Err(LifecycleFailure::new(
                "InvalidLifecycleState",
                format!(
                    "resume_from_snapshot requires Unbound state, found {:?}.",
                    self.state
                ),
            ));
        }
        let recomputed = CanonicalHasher::compute_snapshot_digest(
            &snapshot.session_id,
            snapshot.sequence,
            snapshot.logical_tick,
            snapshot.next_event_tick,
            &snapshot.execution_profile,
            snapshot.rolling_transcript_digest,
            snapshot.logic_digest,
            snapshot.logic_version,
            &snapshot.static_data_manifest,
            &snapshot.guest_snapshot,
        );
        if recomputed != snapshot.snapshot_digest {
            return Err(LifecycleFailure::new(
                "SnapshotDigestMismatch",
                format!(
                    "Snapshot header digest {}, computed {recomputed}.",
                    snapshot.snapshot_digest
                ),
            ));
        }

        let (instance, descriptor, state_digest) = match self.instantiate_from_snapshot(snapshot) {
            Ok(restored) => restored,
            Err(RestoreError::Lifecycle(fail)) => {
                self.static_data_by_namespace.clear();
                return Err(fail);
            }
            Err(RestoreError::Trap(t)) => {
                self.static_data_by_namespace.clear();
                return Err(trap_failure(t));
            }
        };

        self.active_instance = Some(instance);
        self.session_id = Some(snapshot.session_id.clone());
        self.execution_profile = snapshot.execution_profile.clone();
        self.active_logic_digest = Some(snapshot.logic_digest);
        self.active_component_descriptor = Some(descriptor);
        self.current_tick = snapshot.logical_tick;
        self.next_event_tick = snapshot.next_event_tick;
        self.rolling_transcript_digest = snapshot.rolling_transcript_digest;
        self.expected_sequence = snapshot.sequence;
        self.state = SequencerState::Active;
        Ok(state_digest)
    }

    // --- Host-facing Active Static Data Namespace Lookup API (read-only, zero WASM calls) ---

    pub fn active_static_data_namespaces(&self) -> Vec<String> {
        self.static_data_by_namespace.keys().cloned().collect()
    }

    pub fn has_static_data_namespace(&self, namespace: &str) -> bool {
        self.static_data_by_namespace
            .get(namespace)
            .is_some_and(|c| !c.is_empty())
    }

    pub fn static_data_bindings(&self, namespace: &str) -> Vec<StaticDataBindingEntry> {
        self.static_data_by_namespace
            .get(namespace)
            .cloned()
            .unwrap_or_default()
    }

    pub fn try_get_static_data_packs(&self, namespace: &str) -> Option<Vec<StaticDataPack>> {
        let chain = self.static_data_by_namespace.get(namespace)?;
        if chain.is_empty() {
            return None;
        }
        let mut resolved = Vec::with_capacity(chain.len());
        for entry in chain {
            let payload = self
                .artifact_store
                .resolve_static_data(entry.content_digest)
                .ok()?;
            resolved.push(StaticDataPack {
                namespace: entry.namespace.clone(),
                schema_version: entry.schema_version,
                content_digest: entry.content_digest,
                mode: entry.mode,
                payload,
            });
        }
        Some(resolved)
    }

    pub fn static_data_packs(
        &self,
        namespace: &str,
    ) -> Result<Vec<StaticDataPack>, LifecycleFailure> {
        let Some(chain) = self.static_data_by_namespace.get(namespace) else {
            return Ok(Vec::new());
        };
        let mut resolved = Vec::with_capacity(chain.len());
        for entry in chain {
            let payload = self
                .artifact_store
                .resolve_static_data(entry.content_digest)?;
            resolved.push(StaticDataPack {
                namespace: entry.namespace.clone(),
                schema_version: entry.schema_version,
                content_digest: entry.content_digest,
                mode: entry.mode,
                payload,
            });
        }
        Ok(resolved)
    }

    pub fn try_get_latest_static_data(&self, namespace: &str) -> Option<StaticDataPack> {
        let latest = self.static_data_by_namespace.get(namespace)?.last()?;
        let payload = self
            .artifact_store
            .resolve_static_data(latest.content_digest)
            .ok()?;
        Some(StaticDataPack {
            namespace: latest.namespace.clone(),
            schema_version: latest.schema_version,
            content_digest: latest.content_digest,
            mode: latest.mode,
            payload,
        })
    }

    // --- Queue Processing ---

    pub fn process_queue(&mut self, commands: &[CommandEnvelope]) -> Vec<ResponseEnvelope> {
        commands
            .iter()
            .map(|cmd| self.process_command(cmd))
            .collect()
    }

    pub fn process_command(&mut self, envelope: &CommandEnvelope) -> ResponseEnvelope {
        let mut scheduled_steps = Vec::new();

        if self.state == SequencerState::Faulted {
            return self.emit_response(
                envelope,
                scheduled_steps,
                OutcomeStatus::LifecycleFault,
                ResponsePayload::LifecycleFault {
                    failure: LifecycleFailure::new(
                        "SessionFaulted",
                        "Queue sequencer is in the Faulted state.",
                    ),
                    fault_tick: self.current_tick,
                },
                None,
            );
        }

        let is_unbound_restore = self.state == SequencerState::Unbound
            && matches!(
                envelope.command,
                QueueCommandPayload::RestoreSnapshot { .. }
            );

        if !is_unbound_restore && envelope.sequence != self.expected_sequence {
            self.state = SequencerState::Faulted;
            return self.emit_response(
                envelope,
                scheduled_steps,
                OutcomeStatus::LifecycleFault,
                ResponsePayload::LifecycleFault {
                    failure: LifecycleFailure::new(
                        "InvalidSequenceNumber",
                        format!(
                            "Expected sequence {}, received {}.",
                            self.expected_sequence, envelope.sequence
                        ),
                    ),
                    fault_tick: self.current_tick,
                },
                None,
            );
        }

        if self.state != SequencerState::Unbound && envelope.logical_tick < self.current_tick {
            self.state = SequencerState::Faulted;
            return self.emit_response(
                envelope,
                scheduled_steps,
                OutcomeStatus::LifecycleFault,
                ResponsePayload::LifecycleFault {
                    failure: LifecycleFailure::new(
                        "ClockRegression",
                        format!(
                            "Command tick {} regressed prior to current tick {}.",
                            envelope.logical_tick, self.current_tick
                        ),
                    ),
                    fault_tick: self.current_tick,
                },
                None,
            );
        }

        if let Err(err) = self.validate_envelope_values(envelope) {
            self.state = SequencerState::Faulted;
            return self.emit_response(
                envelope,
                scheduled_steps,
                OutcomeStatus::LifecycleFault,
                ResponsePayload::LifecycleFault {
                    failure: LifecycleFailure::new("InvalidStructuredValue", err),
                    fault_tick: self.current_tick,
                },
                None,
            );
        }

        if self.state == SequencerState::Active {
            if let Err((fault_status, fault_payload)) =
                self.advance_horizon_to_tick(envelope.logical_tick, &mut scheduled_steps)
            {
                self.state = SequencerState::Faulted;
                self.active_instance = None;
                return self.emit_response(
                    envelope,
                    scheduled_steps,
                    fault_status,
                    fault_payload,
                    None,
                );
            }
        }

        let res = match &envelope.command {
            QueueCommandPayload::InitSession {
                session_id,
                initial_seed,
                profile,
                params,
            } => Ok(self.handle_init_session(
                envelope,
                session_id,
                *initial_seed,
                profile,
                params,
                scheduled_steps,
            )),
            QueueCommandPayload::LoadLogic { logic_digest } => {
                self.handle_load_logic(envelope, *logic_digest, scheduled_steps)
            }
            QueueCommandPayload::LoadStaticData {
                namespace,
                schema_version,
                content_digest,
                mode,
            } => self.handle_load_static_data(
                envelope,
                namespace,
                *schema_version,
                *content_digest,
                *mode,
                scheduled_steps,
            ),
            QueueCommandPayload::RemoveStaticData { namespace } => {
                self.handle_remove_static_data(envelope, namespace, scheduled_steps)
            }
            QueueCommandPayload::DomainCommand {
                actor_id,
                command_kind,
                payload,
            } => self.handle_domain_command(
                envelope,
                actor_id.as_deref(),
                command_kind,
                payload,
                scheduled_steps,
            ),
            QueueCommandPayload::AdvanceClock => {
                self.handle_advance_clock(envelope, scheduled_steps)
            }
            QueueCommandPayload::UpgradeLogic {
                target_logic_digest,
                migration_params,
            } => self.handle_upgrade_logic(
                envelope,
                *target_logic_digest,
                migration_params,
                scheduled_steps,
            ),
            QueueCommandPayload::CreateSnapshot => {
                self.handle_create_snapshot(envelope, scheduled_steps)
            }
            QueueCommandPayload::RestoreSnapshot { snapshot_digest } => {
                self.handle_restore_snapshot(envelope, *snapshot_digest, scheduled_steps)
            }
            QueueCommandPayload::AssertStateHash {
                expected_state_digest,
            } => self.handle_assert_state_hash(envelope, *expected_state_digest, scheduled_steps),
        };

        match res {
            Ok(resp) => resp,
            Err((trap, steps)) => {
                self.state = SequencerState::Faulted;
                self.next_event_tick = None;
                self.active_instance = None;
                self.emit_response(
                    envelope,
                    steps,
                    OutcomeStatus::TrapFault,
                    ResponsePayload::TrapFault {
                        trap_code: trap.trap_code,
                        fault_tick: self.current_tick,
                    },
                    None,
                )
            }
        }
    }

    fn advance_horizon_to_tick(
        &mut self,
        target_tick: u64,
        scheduled_steps: &mut Vec<ScheduledEventStep>,
    ) -> Result<(), (OutcomeStatus, ResponsePayload)> {
        let mut stepped_events = 0u32;
        let mut zero_tick_chain = 0u32;

        while let Some(ev_tick) = self.next_event_tick {
            if ev_tick > target_tick {
                break;
            }

            if stepped_events >= self.execution_profile.max_events_per_advance {
                return Err((
                    OutcomeStatus::LifecycleFault,
                    ResponsePayload::LifecycleFault {
                        failure: LifecycleFailure::new(
                            "EventSpanLimitExceeded",
                            format!(
                                "Exceeded MaxEventsPerAdvance ({}) advancing to tick {target_tick}.",
                                self.execution_profile.max_events_per_advance
                            ),
                        ),
                        fault_tick: ev_tick,
                    },
                ));
            }

            self.current_tick = ev_tick;
            let outcome = match self
                .active_instance
                .as_mut()
                .expect("Active state must have instance")
                .step_next_event(ev_tick)
            {
                Ok(Ok(out)) => out,
                Ok(Err(fail)) => {
                    return Err((
                        OutcomeStatus::LifecycleFault,
                        ResponsePayload::LifecycleFault {
                            failure: fail,
                            fault_tick: ev_tick,
                        },
                    ));
                }
                Err(trap) => {
                    return Err((
                        OutcomeStatus::TrapFault,
                        ResponsePayload::TrapFault {
                            trap_code: trap.trap_code,
                            fault_tick: ev_tick,
                        },
                    ));
                }
            };

            scheduled_steps.push(ScheduledEventStep {
                tick: ev_tick,
                events: outcome.events,
            });
            stepped_events += 1;

            match outcome.schedule {
                EventSchedule::NoneScheduled => {
                    self.next_event_tick = None;
                    zero_tick_chain = 0;
                }
                EventSchedule::AfterTicks(0) => {
                    zero_tick_chain += 1;
                    if zero_tick_chain > self.execution_profile.max_zero_tick_cascades {
                        return Err((
                            OutcomeStatus::LifecycleFault,
                            ResponsePayload::LifecycleFault {
                                failure: LifecycleFailure::new(
                                    "ZeroTickCascadeLimitExceeded",
                                    format!(
                                        "Exceeded MaxZeroTickCascades ({}) at tick {ev_tick}.",
                                        self.execution_profile.max_zero_tick_cascades
                                    ),
                                ),
                                fault_tick: ev_tick,
                            },
                        ));
                    }
                    self.next_event_tick = Some(ev_tick);
                }
                EventSchedule::AfterTicks(delta) => {
                    zero_tick_chain = 0;
                    match ev_tick.checked_add(delta) {
                        Some(next) => self.next_event_tick = Some(next),
                        None => {
                            return Err((
                                OutcomeStatus::LifecycleFault,
                                ResponsePayload::LifecycleFault {
                                    failure: LifecycleFailure::new(
                                        "ScheduleTickOverflow",
                                        format!("Tick schedule overflow at tick {ev_tick}."),
                                    ),
                                    fault_tick: ev_tick,
                                },
                            ));
                        }
                    }
                }
            }
        }

        self.current_tick = target_tick;
        Ok(())
    }

    fn handle_init_session(
        &mut self,
        envelope: &CommandEnvelope,
        session_id: &str,
        initial_seed: u64,
        profile: &ExecutionProfile,
        params: &StructuredValue,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> ResponseEnvelope {
        if self.state != SequencerState::Unbound {
            return self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "InitSession requires Unbound state, found {:?}.",
                        self.state
                    ),
                ),
            );
        }

        self.session_id = Some(session_id.to_string());
        self.initial_seed = initial_seed;
        self.execution_profile = profile.clone();
        self.genesis_params = params.clone();
        self.current_tick = envelope.logical_tick;
        self.next_event_tick = None;
        self.state = SequencerState::Bootstrap;
        self.expected_sequence = envelope.sequence + 1;

        self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::InitSession,
                component: None,
                snapshot_digest: None,
            },
            None,
        )
    }

    fn handle_load_logic(
        &mut self,
        envelope: &CommandEnvelope,
        logic_digest: Sha256Digest,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Bootstrap {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "LoadLogic requires Bootstrap state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let wasm_bytes = match self.artifact_store.resolve_logic_component(logic_digest) {
            Ok(b) => b,
            Err(fail) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
        };

        let mut instance = match self
            .sandbox_factory
            .create_instance(&wasm_bytes, &self.execution_profile)
        {
            Ok(inst) => inst,
            Err(fail) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
        };

        let descriptor = match instance.describe() {
            Ok(d) => d,
            Err(t) => return Err((t, scheduled_steps)),
        };

        let cfg = SessionInit {
            session_id: self.session_id.clone().unwrap_or_default(),
            initial_seed: self.initial_seed,
            clock: LogicalClock::new(envelope.logical_tick, envelope.sequence),
            params: self.genesis_params.clone(),
        };

        let schedule = match instance.init_session(&cfg) {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
            Err(t) => return Err((t, scheduled_steps)),
        };

        if let Err(fail) = self.apply_schedule(envelope.logical_tick, schedule) {
            return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail));
        }

        let state_digest = match instance.compute_state_hash() {
            Ok(h) => h,
            Err(t) => return Err((t, scheduled_steps)),
        };

        self.active_instance = Some(instance);
        self.active_logic_digest = Some(logic_digest);
        self.active_component_descriptor = Some(descriptor.clone());
        self.current_tick = envelope.logical_tick;
        self.state = SequencerState::Active;
        self.expected_sequence = envelope.sequence + 1;

        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::LoadLogic,
                component: Some(descriptor),
                snapshot_digest: None,
            },
            Some(state_digest),
        ))
    }

    fn handle_load_static_data(
        &mut self,
        envelope: &CommandEnvelope,
        namespace: &str,
        schema_version: wasm_game_queue_protocol::SemVer,
        content_digest: Sha256Digest,
        mode: DataLoadMode,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "LoadStaticData requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let payload = match self.artifact_store.resolve_static_data(content_digest) {
            Ok(p) => p,
            Err(fail) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
        };

        if let Err(err) = payload.validate_canonical(self.execution_profile.max_value_arena_nodes) {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new("InvalidStructuredValue", err.to_string()),
            ));
        }

        let pack = StaticDataPack {
            namespace: namespace.to_string(),
            schema_version,
            content_digest,
            mode,
            payload,
        };
        let clock = LogicalClock::new(envelope.logical_tick, envelope.sequence);

        let schedule = match self
            .active_instance
            .as_mut()
            .unwrap()
            .apply_static_data(clock, &pack)
        {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
            Err(t) => return Err((t, scheduled_steps)),
        };

        if let Err(fail) = self.apply_schedule(envelope.logical_tick, schedule) {
            return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail));
        }

        self.record_static_data_binding(StaticDataBindingEntry {
            namespace: namespace.to_string(),
            schema_version,
            mode,
            content_digest,
        });

        self.expected_sequence = envelope.sequence + 1;
        let post_digest = if self.options.emit_state_hash_every_command {
            match self.active_instance.as_mut().unwrap().compute_state_hash() {
                Ok(h) => Some(h),
                Err(t) => return Err((t, scheduled_steps)),
            }
        } else {
            None
        };

        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::LoadStaticData,
                component: None,
                snapshot_digest: None,
            },
            post_digest,
        ))
    }

    fn handle_remove_static_data(
        &mut self,
        envelope: &CommandEnvelope,
        namespace: &str,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "RemoveStaticData requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let clock = LogicalClock::new(envelope.logical_tick, envelope.sequence);
        let schedule = match self
            .active_instance
            .as_mut()
            .unwrap()
            .remove_static_data(clock, namespace)
        {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
            Err(t) => return Err((t, scheduled_steps)),
        };

        if let Err(fail) = self.apply_schedule(envelope.logical_tick, schedule) {
            return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail));
        }

        self.static_data_by_namespace.remove(namespace);
        self.expected_sequence = envelope.sequence + 1;
        let post_digest = if self.options.emit_state_hash_every_command {
            match self.active_instance.as_mut().unwrap().compute_state_hash() {
                Ok(h) => Some(h),
                Err(t) => return Err((t, scheduled_steps)),
            }
        } else {
            None
        };

        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::RemoveStaticData,
                component: None,
                snapshot_digest: None,
            },
            post_digest,
        ))
    }

    fn handle_domain_command(
        &mut self,
        envelope: &CommandEnvelope,
        actor_id: Option<&str>,
        command_kind: &str,
        payload: &StructuredValue,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "DomainCommand requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let guest_cmd = DomainCommand {
            clock: LogicalClock::new(envelope.logical_tick, envelope.sequence),
            actor_id: actor_id.map(|s| s.to_string()),
            command_kind: command_kind.to_string(),
            payload: payload.clone(),
        };

        let result = match self
            .active_instance
            .as_mut()
            .unwrap()
            .apply_command(&guest_cmd)
        {
            Ok(r) => r,
            Err(t) => return Err((t, scheduled_steps)),
        };

        self.expected_sequence = envelope.sequence + 1;

        match result {
            Err(rejection) => {
                let rej_digest = if self.options.emit_state_hash_every_command {
                    match self.active_instance.as_mut().unwrap().compute_state_hash() {
                        Ok(h) => Some(h),
                        Err(t) => return Err((t, scheduled_steps)),
                    }
                } else {
                    None
                };
                Ok(self.emit_response(
                    envelope,
                    scheduled_steps,
                    OutcomeStatus::DomainRejected,
                    ResponsePayload::DomainRejected { rejection },
                    rej_digest,
                ))
            }
            Ok(outcome) => {
                if let Err(fail) = self.apply_schedule(envelope.logical_tick, outcome.schedule) {
                    return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail));
                }
                let post_digest = if self.options.emit_state_hash_every_command {
                    match self.active_instance.as_mut().unwrap().compute_state_hash() {
                        Ok(h) => Some(h),
                        Err(t) => return Err((t, scheduled_steps)),
                    }
                } else {
                    None
                };
                Ok(self.emit_response(
                    envelope,
                    scheduled_steps,
                    OutcomeStatus::Applied,
                    ResponsePayload::DomainApplied {
                        response: outcome.response,
                        events: outcome.events,
                    },
                    post_digest,
                ))
            }
        }
    }

    fn handle_advance_clock(
        &mut self,
        envelope: &CommandEnvelope,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "AdvanceClock requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        self.expected_sequence = envelope.sequence + 1;
        let post_digest = if self.options.emit_state_hash_every_command {
            match self.active_instance.as_mut().unwrap().compute_state_hash() {
                Ok(h) => Some(h),
                Err(t) => return Err((t, scheduled_steps)),
            }
        } else {
            None
        };

        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::AdvanceClock,
                component: None,
                snapshot_digest: None,
            },
            post_digest,
        ))
    }

    fn handle_upgrade_logic(
        &mut self,
        envelope: &CommandEnvelope,
        target_logic_digest: Sha256Digest,
        migration_params: &StructuredValue,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "UpgradeLogic requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let target_wasm = match self
            .artifact_store
            .resolve_logic_component(target_logic_digest)
        {
            Ok(b) => b,
            Err(fail) => return self.handle_upgrade_failure(envelope, scheduled_steps, fail),
        };

        let exported = match self
            .active_instance
            .as_mut()
            .unwrap()
            .export_state(envelope.logical_tick)
        {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
            Err(t) => return Err((t, scheduled_steps)),
        };

        let mut candidate = match self
            .sandbox_factory
            .create_instance(&target_wasm, &self.execution_profile)
        {
            Ok(c) => c,
            Err(fail) => return self.handle_upgrade_failure(envelope, scheduled_steps, fail),
        };

        let clock = LogicalClock::new(envelope.logical_tick, envelope.sequence);
        let from_version = self
            .active_component_descriptor
            .as_ref()
            .unwrap()
            .logic_version;
        let manifest = self.compacted_static_data_manifest();

        let step_result = (|| -> Result<Result<(ComponentDescriptor, Option<u64>, Sha256Digest), LifecycleFailure>, ComponentTrapError> {
            let new_desc = candidate.describe()?;
            for binding in &manifest {
                let data_payload = match self.artifact_store.resolve_static_data(binding.content_digest) {
                    Ok(p) => p,
                    Err(fail) => return Ok(Err(fail)),
                };
                let pack = StaticDataPack {
                    namespace: binding.namespace.clone(),
                    schema_version: binding.schema_version,
                    content_digest: binding.content_digest,
                    mode: binding.mode,
                    payload: data_payload,
                };
                if let Err(fail) = candidate.apply_static_data(clock, &pack)? {
                    return Ok(Err(fail));
                }
            }

            let mig_sched = match candidate.migrate_state(clock, from_version, &exported, migration_params)? {
                Ok(s) => s,
                Err(fail) => return Ok(Err(fail)),
            };
            let Some(new_next) = mig_sched.try_resolve_target_tick(envelope.logical_tick) else {
                return Ok(Err(LifecycleFailure::new(
                    "ScheduleTickOverflow",
                    "Migrated schedule overflowed u64 tick range.",
                )));
            };
            let new_hash = candidate.compute_state_hash()?;
            Ok(Ok((new_desc, new_next, new_hash)))
        })();

        match step_result {
            Ok(Ok((new_desc, new_next, new_hash))) => {
                self.active_instance = Some(candidate);
                self.active_logic_digest = Some(target_logic_digest);
                self.active_component_descriptor = Some(new_desc.clone());
                self.next_event_tick = new_next;
                self.expected_sequence = envelope.sequence + 1;

                Ok(self.emit_response(
                    envelope,
                    scheduled_steps,
                    OutcomeStatus::Applied,
                    ResponsePayload::ControlAck {
                        acknowledged_command: QueueCommandKind::UpgradeLogic,
                        component: Some(new_desc),
                        snapshot_digest: None,
                    },
                    Some(new_hash),
                ))
            }
            Ok(Err(fail)) => self.handle_upgrade_failure(envelope, scheduled_steps, fail),
            Err(trap) => {
                if self.options.atomic_upgrade_rollback {
                    self.expected_sequence = envelope.sequence + 1;
                    let old_hash = self
                        .active_instance
                        .as_mut()
                        .unwrap()
                        .compute_state_hash()
                        .ok();
                    Ok(self.emit_response(
                        envelope,
                        scheduled_steps,
                        OutcomeStatus::TrapFault,
                        ResponsePayload::TrapFault {
                            trap_code: trap.trap_code,
                            fault_tick: envelope.logical_tick,
                        },
                        old_hash,
                    ))
                } else {
                    Err((trap, scheduled_steps))
                }
            }
        }
    }

    fn handle_upgrade_failure(
        &mut self,
        envelope: &CommandEnvelope,
        scheduled_steps: Vec<ScheduledEventStep>,
        failure: LifecycleFailure,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.options.atomic_upgrade_rollback && self.active_instance.is_some() {
            self.expected_sequence = envelope.sequence + 1;
            let old_hash = self
                .active_instance
                .as_mut()
                .unwrap()
                .compute_state_hash()
                .ok();
            return Ok(self.emit_response(
                envelope,
                scheduled_steps,
                OutcomeStatus::LifecycleFault,
                ResponsePayload::LifecycleFault {
                    failure,
                    fault_tick: envelope.logical_tick,
                },
                old_hash,
            ));
        }

        Ok(self.fault_lifecycle(envelope, scheduled_steps, failure))
    }

    fn handle_create_snapshot(
        &mut self,
        envelope: &CommandEnvelope,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "CreateSnapshot requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let guest_snap = match self
            .active_instance
            .as_mut()
            .unwrap()
            .export_state(envelope.logical_tick)
        {
            Ok(Ok(s)) => s,
            Ok(Err(fail)) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
            Err(t) => return Err((t, scheduled_steps)),
        };

        let exported_next = guest_snap
            .schedule
            .try_resolve_target_tick(envelope.logical_tick);
        if exported_next != Some(self.next_event_tick) {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "SnapshotScheduleMismatch",
                    "Exported snapshot schedule did not match active NextEventTick.",
                ),
            ));
        }

        let manifest = self.compacted_static_data_manifest();
        let session_id = self.session_id.clone().unwrap_or_default();
        let logic_digest = self.active_logic_digest.unwrap();
        let logic_version = self
            .active_component_descriptor
            .as_ref()
            .unwrap()
            .logic_version;

        let snapshot_digest = CanonicalHasher::compute_snapshot_digest(
            &session_id,
            envelope.sequence,
            envelope.logical_tick,
            self.next_event_tick,
            &self.execution_profile,
            self.rolling_transcript_digest,
            logic_digest,
            logic_version,
            &manifest,
            &guest_snap,
        );

        let state_digest = guest_snap.state_digest;
        let snap_env = SnapshotEnvelope {
            session_id,
            sequence: envelope.sequence,
            logical_tick: envelope.logical_tick,
            next_event_tick: self.next_event_tick,
            execution_profile: self.execution_profile.clone(),
            rolling_transcript_digest: self.rolling_transcript_digest,
            logic_digest,
            logic_version,
            static_data_manifest: manifest,
            guest_snapshot: guest_snap,
            snapshot_digest,
        };

        if let Err(err) = self.artifact_store.store_snapshot(snap_env) {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new("SnapshotStoreFailed", err),
            ));
        }

        self.expected_sequence = envelope.sequence + 1;
        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::CreateSnapshot,
                component: None,
                snapshot_digest: Some(snapshot_digest),
            },
            Some(state_digest),
        ))
    }

    fn handle_restore_snapshot(
        &mut self,
        envelope: &CommandEnvelope,
        snapshot_digest: Sha256Digest,
        mut scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Unbound {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "RestoreSnapshot requires Unbound state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let snap = match self.artifact_store.resolve_snapshot(snapshot_digest) {
            Ok(s) => s,
            Err(fail) => return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail)),
        };

        if envelope.logical_tick < snap.logical_tick {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "ClockRegression",
                    format!(
                        "RestoreSnapshot tick {} precedes snapshot tick {}.",
                        envelope.logical_tick, snap.logical_tick
                    ),
                ),
            ));
        }

        let (instance, descriptor, mut restored_hash) = match self.instantiate_from_snapshot(&snap)
        {
            Ok(restored) => restored,
            Err(RestoreError::Lifecycle(fail)) => {
                return Ok(self.fault_lifecycle(envelope, scheduled_steps, fail));
            }
            Err(RestoreError::Trap(t)) => return Err((t, scheduled_steps)),
        };
        self.active_instance = Some(instance);
        self.session_id = Some(snap.session_id);
        self.execution_profile = snap.execution_profile;
        self.active_logic_digest = Some(snap.logic_digest);
        self.active_component_descriptor = Some(descriptor.clone());
        self.current_tick = snap.logical_tick;
        self.next_event_tick = snap.next_event_tick;
        self.rolling_transcript_digest = snap.rolling_transcript_digest;
        self.state = SequencerState::Active;
        self.expected_sequence = envelope.sequence + 1;

        if envelope.logical_tick > snap.logical_tick {
            if let Err((fault_status, fault_payload)) =
                self.advance_horizon_to_tick(envelope.logical_tick, &mut scheduled_steps)
            {
                self.state = SequencerState::Faulted;
                self.active_instance = None;
                return Ok(self.emit_response(
                    envelope,
                    scheduled_steps,
                    fault_status,
                    fault_payload,
                    None,
                ));
            }
            restored_hash = match self.active_instance.as_mut().unwrap().compute_state_hash() {
                Ok(h) => h,
                Err(t) => return Err((t, scheduled_steps)),
            };
        }

        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::RestoreSnapshot,
                component: Some(descriptor),
                snapshot_digest: Some(snapshot_digest),
            },
            Some(restored_hash),
        ))
    }

    /// Instantiates the snapshot's logic, rebinds its static data manifest and imports the guest
    /// state, checking the schedule and state digest against the snapshot header. Rebinds
    /// `static_data_by_namespace`; the caller commits the rest of the sequencer state.
    fn instantiate_from_snapshot(
        &mut self,
        snap: &SnapshotEnvelope,
    ) -> Result<
        (
            Box<dyn GameComponentInstance>,
            ComponentDescriptor,
            Sha256Digest,
        ),
        RestoreError,
    > {
        let wasm_bytes = self
            .artifact_store
            .resolve_logic_component(snap.logic_digest)?;
        let mut instance = self
            .sandbox_factory
            .create_instance(&wasm_bytes, &snap.execution_profile)?;
        let descriptor = instance.describe()?;
        let restore_clock = LogicalClock::new(snap.logical_tick, snap.sequence);

        self.static_data_by_namespace.clear();
        for entry in &snap.static_data_manifest {
            let pack = StaticDataPack {
                namespace: entry.namespace.clone(),
                schema_version: entry.schema_version,
                content_digest: entry.content_digest,
                mode: entry.mode,
                payload: self
                    .artifact_store
                    .resolve_static_data(entry.content_digest)?,
            };
            instance.apply_static_data(restore_clock, &pack)??;
            self.record_static_data_binding(entry.clone());
        }

        let imported_sched = instance.import_state(&snap.guest_snapshot)??;
        if imported_sched.try_resolve_target_tick(snap.logical_tick) != Some(snap.next_event_tick) {
            return Err(RestoreError::Lifecycle(LifecycleFailure::new(
                "SnapshotScheduleMismatch",
                "Imported guest schedule did not match snapshot header NextEventTick.",
            )));
        }

        let restored_hash = instance.compute_state_hash()?;
        if restored_hash != snap.guest_snapshot.state_digest {
            return Err(RestoreError::Lifecycle(LifecycleFailure::new(
                "RestoredStateHashMismatch",
                format!(
                    "Expected state digest {}, computed {restored_hash}.",
                    snap.guest_snapshot.state_digest
                ),
            )));
        }
        Ok((instance, descriptor, restored_hash))
    }

    fn handle_assert_state_hash(
        &mut self,
        envelope: &CommandEnvelope,
        expected_state_digest: Sha256Digest,
        scheduled_steps: Vec<ScheduledEventStep>,
    ) -> Result<ResponseEnvelope, (ComponentTrapError, Vec<ScheduledEventStep>)> {
        if self.state != SequencerState::Active {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "InvalidLifecycleState",
                    format!(
                        "AssertStateHash requires Active state, found {:?}.",
                        self.state
                    ),
                ),
            ));
        }

        let actual = match self.active_instance.as_mut().unwrap().compute_state_hash() {
            Ok(h) => h,
            Err(t) => return Err((t, scheduled_steps)),
        };

        if actual != expected_state_digest {
            return Ok(self.fault_lifecycle(
                envelope,
                scheduled_steps,
                LifecycleFailure::new(
                    "StateHashAssertionFailed",
                    format!("Expected state hash {expected_state_digest}, actual {actual}."),
                ),
            ));
        }

        self.expected_sequence = envelope.sequence + 1;
        Ok(self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::Applied,
            ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::AssertStateHash,
                component: None,
                snapshot_digest: None,
            },
            Some(actual),
        ))
    }

    fn apply_schedule(
        &mut self,
        anchor_tick: u64,
        schedule: EventSchedule,
    ) -> Result<(), LifecycleFailure> {
        match schedule.try_resolve_target_tick(anchor_tick) {
            Some(next) => {
                self.next_event_tick = next;
                Ok(())
            }
            None => Err(LifecycleFailure::new(
                "ScheduleTickOverflow",
                format!("Event schedule overflowed u64 at tick {anchor_tick}."),
            )),
        }
    }

    fn record_static_data_binding(&mut self, entry: StaticDataBindingEntry) {
        if entry.mode == DataLoadMode::ReplaceAll {
            self.static_data_by_namespace
                .insert(entry.namespace.clone(), vec![entry]);
        } else {
            self.static_data_by_namespace
                .entry(entry.namespace.clone())
                .or_default()
                .push(entry);
        }
    }

    fn validate_envelope_values(&self, envelope: &CommandEnvelope) -> Result<(), String> {
        match &envelope.command {
            QueueCommandPayload::InitSession {
                profile, params, ..
            } => params
                .validate_canonical(profile.max_value_arena_nodes)
                .map_err(|e| e.to_string()),
            QueueCommandPayload::DomainCommand { payload, .. } => payload
                .validate_canonical(self.execution_profile.max_value_arena_nodes)
                .map_err(|e| e.to_string()),
            QueueCommandPayload::UpgradeLogic {
                migration_params, ..
            } => migration_params
                .validate_canonical(self.execution_profile.max_value_arena_nodes)
                .map_err(|e| e.to_string()),
            _ => Ok(()),
        }
    }

    fn fault_lifecycle(
        &mut self,
        envelope: &CommandEnvelope,
        scheduled_steps: Vec<ScheduledEventStep>,
        failure: LifecycleFailure,
    ) -> ResponseEnvelope {
        self.state = SequencerState::Faulted;
        self.next_event_tick = None;
        self.active_instance = None;
        self.emit_response(
            envelope,
            scheduled_steps,
            OutcomeStatus::LifecycleFault,
            ResponsePayload::LifecycleFault {
                failure,
                fault_tick: self.current_tick,
            },
            None,
        )
    }

    fn emit_response(
        &mut self,
        command_envelope: &CommandEnvelope,
        scheduled_steps: Vec<ScheduledEventStep>,
        status: OutcomeStatus,
        payload: ResponsePayload,
        post_state_digest: Option<Sha256Digest>,
    ) -> ResponseEnvelope {
        let cmd_hash = CanonicalHasher::hash_command(command_envelope);
        let rsp_body_hash = CanonicalHasher::hash_response_body(
            command_envelope.sequence,
            command_envelope.logical_tick,
            &scheduled_steps,
            status,
            &payload,
            self.next_event_tick,
            post_state_digest,
        );
        self.rolling_transcript_digest = CanonicalHasher::advance_transcript_digest(
            self.rolling_transcript_digest,
            cmd_hash,
            rsp_body_hash,
        );

        ResponseEnvelope {
            sequence: command_envelope.sequence,
            logical_tick: command_envelope.logical_tick,
            scheduled_steps,
            status,
            payload,
            next_event_tick: self.next_event_tick,
            post_state_digest,
            rolling_transcript_digest: self.rolling_transcript_digest,
        }
    }
}
