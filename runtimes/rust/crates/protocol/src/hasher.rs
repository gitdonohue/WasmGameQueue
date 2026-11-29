use crate::envelopes::{
    CommandEnvelope, OutcomeStatus, QueueCommandPayload, ResponsePayload, ScheduledEventStep,
    StaticDataBindingEntry,
};
use crate::guest_contracts::{ComponentDescriptor, DomainEvent, GuestStateSnapshot};
use crate::primitives::{EventSchedule, ExecutionProfile, SemVer, Sha256Digest};
use crate::structured_value::{ScalarValue, StructuredValue, ValueNode};

const COMMAND_DOMAIN_PREFIX: &[u8] = b"WGQ-CMD\x01";
const RESPONSE_DOMAIN_PREFIX: &[u8] = b"WGQ-RSP\x01";
const VALUE_DOMAIN_PREFIX: &[u8] = b"WGQ-VAL\x01";
const SNAPSHOT_DOMAIN_PREFIX: &[u8] = b"WGQ-SNP\x01";
const TRANSCRIPT_DOMAIN_PREFIX: &[u8] = b"WGQ-TRN\x01";

/// Deterministic little-endian binary writer used by both canonical hashing and wire codecs,
/// bit-for-bit identical to `WasmGameQueue.Protocol.DeterministicBinaryWriter`.
#[derive(Default)]
pub struct DeterministicBinaryWriter {
    buf: Vec<u8>,
}

impl DeterministicBinaryWriter {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }

    pub fn write_raw_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_bool(&mut self, v: bool) {
        self.write_u8(if v { 1 } else { 0 });
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_length_prefixed_bytes(&mut self, bytes: &[u8]) {
        self.write_u32(bytes.len() as u32);
        self.write_raw_bytes(bytes);
    }

    pub fn write_str(&mut self, s: &str) {
        self.write_length_prefixed_bytes(s.as_bytes());
    }

    pub fn write_optional_str(&mut self, s: Option<&str>) {
        match s {
            Some(text) => {
                self.write_bool(true);
                self.write_str(text);
            }
            None => self.write_bool(false),
        }
    }

    pub fn write_optional_u64(&mut self, v: Option<u64>) {
        match v {
            Some(val) => {
                self.write_bool(true);
                self.write_u64(val);
            }
            None => self.write_bool(false),
        }
    }

    pub fn write_digest(&mut self, d: Sha256Digest) {
        self.write_raw_bytes(&d.to_bytes());
    }

    pub fn write_optional_digest(&mut self, d: Option<Sha256Digest>) {
        match d {
            Some(val) => {
                self.write_bool(true);
                self.write_digest(val);
            }
            None => self.write_bool(false),
        }
    }

    pub fn write_semver(&mut self, v: SemVer) {
        self.write_u32(v.major);
        self.write_u32(v.minor);
        self.write_u32(v.patch);
    }

    pub fn write_event_schedule(&mut self, s: EventSchedule) {
        match s {
            EventSchedule::NoneScheduled => self.write_bool(false),
            EventSchedule::AfterTicks(delta) => {
                self.write_bool(true);
                self.write_u64(delta);
            }
        }
    }

    pub fn write_execution_profile(&mut self, p: &ExecutionProfile) {
        self.write_u32(p.max_linear_memory_pages);
        self.write_u32(p.max_table_elements);
        self.write_u32(p.max_value_arena_nodes);
        self.write_i32(p.max_wasm_stack_bytes);
        self.write_u32(p.max_zero_tick_cascades);
        self.write_u32(p.max_events_per_advance);
        self.write_optional_u64(p.fuel_per_call);
        self.write_bool(p.enable_simd);
    }

    pub fn write_structured_value(&mut self, value: &StructuredValue) {
        self.write_u32(value.nodes.len() as u32);
        for node in &value.nodes {
            match node {
                ValueNode::Scalar(scalar) => {
                    self.write_u8(0);
                    match scalar {
                        ScalarValue::NoneVal => self.write_u8(0),
                        ScalarValue::BoolVal(b) => {
                            self.write_u8(1);
                            self.write_bool(*b);
                        }
                        ScalarValue::S32Val(v) => {
                            self.write_u8(2);
                            self.write_i32(*v);
                        }
                        ScalarValue::S64Val(v) => {
                            self.write_u8(3);
                            self.write_i64(*v);
                        }
                        ScalarValue::U32Val(v) => {
                            self.write_u8(4);
                            self.write_u32(*v);
                        }
                        ScalarValue::U64Val(v) => {
                            self.write_u8(5);
                            self.write_u64(*v);
                        }
                        ScalarValue::F32Val(bits) => {
                            self.write_u8(6);
                            self.write_u32(*bits);
                        }
                        ScalarValue::F64Val(bits) => {
                            self.write_u8(7);
                            self.write_u64(*bits);
                        }
                        ScalarValue::StrVal(s) => {
                            self.write_u8(8);
                            self.write_str(s);
                        }
                        ScalarValue::BytesVal(b) => {
                            self.write_u8(9);
                            self.write_length_prefixed_bytes(b);
                        }
                    }
                }
                ValueNode::Sequence(seq) => {
                    self.write_u8(1);
                    self.write_u32(seq.len() as u32);
                    for &idx in seq {
                        self.write_u32(idx);
                    }
                }
                ValueNode::Mapping(entries) => {
                    self.write_u8(2);
                    self.write_u32(entries.len() as u32);
                    for entry in entries {
                        self.write_str(&entry.key);
                        self.write_u32(entry.node_index);
                    }
                }
                ValueNode::Tagged(tagged) => {
                    self.write_u8(3);
                    self.write_str(&tagged.tag);
                    match tagged.payload_index {
                        Some(idx) => {
                            self.write_bool(true);
                            self.write_u32(idx);
                        }
                        None => self.write_bool(false),
                    }
                }
            }
        }
    }

    pub fn write_domain_event(&mut self, ev: &DomainEvent) {
        self.write_str(&ev.event_kind);
        self.write_structured_value(&ev.payload);
    }

    pub fn write_component_descriptor(&mut self, desc: &ComponentDescriptor) {
        self.write_str(&desc.game_id);
        self.write_semver(desc.logic_version);
        self.write_semver(desc.state_schema_version);
    }

    pub fn write_guest_state_snapshot(&mut self, snap: &GuestStateSnapshot) {
        self.write_semver(snap.schema_version);
        self.write_u64(snap.tick);
        self.write_event_schedule(snap.schedule);
        self.write_digest(snap.state_digest);
        self.write_structured_value(&snap.structured_state);
        self.write_length_prefixed_bytes(&snap.auxiliary_blob);
    }

    pub fn write_command_envelope(&mut self, env: &CommandEnvelope) {
        self.write_u64(env.sequence);
        self.write_u64(env.logical_tick);
        self.write_u8(env.command.kind() as u8);

        match &env.command {
            QueueCommandPayload::InitSession {
                session_id,
                initial_seed,
                profile,
                params,
            } => {
                self.write_str(session_id);
                self.write_u64(*initial_seed);
                self.write_execution_profile(profile);
                self.write_structured_value(params);
            }
            QueueCommandPayload::LoadLogic { logic_digest } => {
                self.write_digest(*logic_digest);
            }
            QueueCommandPayload::LoadStaticData {
                namespace,
                schema_version,
                content_digest,
                mode,
            } => {
                self.write_str(namespace);
                self.write_semver(*schema_version);
                self.write_digest(*content_digest);
                self.write_u8(*mode as u8);
            }
            QueueCommandPayload::RemoveStaticData { namespace } => {
                self.write_str(namespace);
            }
            QueueCommandPayload::DomainCommand {
                actor_id,
                command_kind,
                payload,
            } => {
                self.write_optional_str(actor_id.as_deref());
                self.write_str(command_kind);
                self.write_structured_value(payload);
            }
            QueueCommandPayload::AdvanceClock => {}
            QueueCommandPayload::UpgradeLogic {
                target_logic_digest,
                migration_params,
            } => {
                self.write_digest(*target_logic_digest);
                self.write_structured_value(migration_params);
            }
            QueueCommandPayload::CreateSnapshot => {}
            QueueCommandPayload::RestoreSnapshot { snapshot_digest } => {
                self.write_digest(*snapshot_digest);
            }
            QueueCommandPayload::AssertStateHash {
                expected_state_digest,
            } => {
                self.write_digest(*expected_state_digest);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn write_response_body_without_transcript(
        &mut self,
        sequence: u64,
        logical_tick: u64,
        scheduled_steps: &[ScheduledEventStep],
        status: OutcomeStatus,
        payload: &ResponsePayload,
        next_event_tick: Option<u64>,
        post_state_digest: Option<Sha256Digest>,
    ) {
        self.write_u64(sequence);
        self.write_u64(logical_tick);
        self.write_u32(scheduled_steps.len() as u32);
        for step in scheduled_steps {
            self.write_u64(step.tick);
            self.write_u32(step.events.len() as u32);
            for ev in &step.events {
                self.write_domain_event(ev);
            }
        }

        self.write_u8(status as u8);
        self.write_u8(payload.kind() as u8);

        match payload {
            ResponsePayload::ControlAck {
                acknowledged_command,
                component,
                snapshot_digest,
            } => {
                self.write_u8(*acknowledged_command as u8);
                match component {
                    Some(desc) => {
                        self.write_bool(true);
                        self.write_component_descriptor(desc);
                    }
                    None => self.write_bool(false),
                }
                self.write_optional_digest(*snapshot_digest);
            }
            ResponsePayload::DomainApplied { response, events } => {
                self.write_structured_value(response);
                self.write_u32(events.len() as u32);
                for ev in events {
                    self.write_domain_event(ev);
                }
            }
            ResponsePayload::DomainRejected { rejection } => {
                self.write_str(&rejection.code);
                self.write_str(&rejection.message);
                self.write_structured_value(&rejection.details);
            }
            ResponsePayload::LifecycleFault {
                failure,
                fault_tick,
            } => {
                self.write_str(&failure.code);
                self.write_str(&failure.message);
                self.write_u64(*fault_tick);
            }
            ResponsePayload::TrapFault {
                trap_code,
                fault_tick,
            } => {
                self.write_u8(*trap_code as u8);
                self.write_u64(*fault_tick);
            }
        }

        self.write_optional_u64(next_event_tick);
        self.write_optional_digest(post_state_digest);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn write_snapshot_body_without_outer_digest(
        &mut self,
        session_id: &str,
        sequence: u64,
        logical_tick: u64,
        next_event_tick: Option<u64>,
        execution_profile: &ExecutionProfile,
        rolling_transcript_digest: Sha256Digest,
        logic_digest: Sha256Digest,
        logic_version: SemVer,
        static_data_manifest: &[StaticDataBindingEntry],
        guest_snapshot: &GuestStateSnapshot,
    ) {
        self.write_str(session_id);
        self.write_u64(sequence);
        self.write_u64(logical_tick);
        self.write_optional_u64(next_event_tick);
        self.write_execution_profile(execution_profile);
        self.write_digest(rolling_transcript_digest);
        self.write_digest(logic_digest);
        self.write_semver(logic_version);
        self.write_u32(static_data_manifest.len() as u32);
        for entry in static_data_manifest {
            self.write_str(&entry.namespace);
            self.write_semver(entry.schema_version);
            self.write_u8(entry.mode as u8);
            self.write_digest(entry.content_digest);
        }
        self.write_guest_state_snapshot(guest_snapshot);
    }
}

/// Domain-separated SHA-256 canonical hashing per `docs/architecture.md` §6.4.
pub struct CanonicalHasher;

impl CanonicalHasher {
    pub fn hash_wasm_bytes(wasm_bytes: &[u8]) -> Sha256Digest {
        Sha256Digest::compute(wasm_bytes)
    }

    pub fn hash_structured_value(value: &StructuredValue) -> Sha256Digest {
        let mut w = DeterministicBinaryWriter::with_capacity(128);
        w.write_raw_bytes(VALUE_DOMAIN_PREFIX);
        w.write_structured_value(value);
        Sha256Digest::compute(w.as_slice())
    }

    pub fn hash_command(command: &CommandEnvelope) -> Sha256Digest {
        let mut w = DeterministicBinaryWriter::with_capacity(128);
        w.write_raw_bytes(COMMAND_DOMAIN_PREFIX);
        w.write_command_envelope(command);
        Sha256Digest::compute(w.as_slice())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn hash_response_body(
        sequence: u64,
        logical_tick: u64,
        scheduled_steps: &[ScheduledEventStep],
        status: OutcomeStatus,
        payload: &ResponsePayload,
        next_event_tick: Option<u64>,
        post_state_digest: Option<Sha256Digest>,
    ) -> Sha256Digest {
        let mut w = DeterministicBinaryWriter::with_capacity(128);
        w.write_raw_bytes(RESPONSE_DOMAIN_PREFIX);
        w.write_response_body_without_transcript(
            sequence,
            logical_tick,
            scheduled_steps,
            status,
            payload,
            next_event_tick,
            post_state_digest,
        );
        Sha256Digest::compute(w.as_slice())
    }

    pub fn advance_transcript_digest(
        previous_transcript_digest: Sha256Digest,
        command_digest: Sha256Digest,
        response_body_digest: Sha256Digest,
    ) -> Sha256Digest {
        let mut w = DeterministicBinaryWriter::with_capacity(112);
        w.write_raw_bytes(TRANSCRIPT_DOMAIN_PREFIX);
        w.write_digest(previous_transcript_digest);
        w.write_digest(command_digest);
        w.write_digest(response_body_digest);
        Sha256Digest::compute(w.as_slice())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_snapshot_digest(
        session_id: &str,
        sequence: u64,
        logical_tick: u64,
        next_event_tick: Option<u64>,
        execution_profile: &ExecutionProfile,
        rolling_transcript_digest: Sha256Digest,
        logic_digest: Sha256Digest,
        logic_version: SemVer,
        static_data_manifest: &[StaticDataBindingEntry],
        guest_snapshot: &GuestStateSnapshot,
    ) -> Sha256Digest {
        let mut w = DeterministicBinaryWriter::with_capacity(512);
        w.write_raw_bytes(SNAPSHOT_DOMAIN_PREFIX);
        w.write_snapshot_body_without_outer_digest(
            session_id,
            sequence,
            logical_tick,
            next_event_tick,
            execution_profile,
            rolling_transcript_digest,
            logic_digest,
            logic_version,
            static_data_manifest,
            guest_snapshot,
        );
        Sha256Digest::compute(w.as_slice())
    }
}
