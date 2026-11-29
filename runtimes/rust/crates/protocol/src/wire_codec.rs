use crate::envelopes::{
    BundledArtifact, BundledArtifactKind, CanonicalTrapCode, CommandEnvelope, OutcomeStatus,
    QueueCommandKind, QueueCommandPayload, ResponseEnvelope, ResponsePayload, ScheduledEventStep,
    SnapshotEnvelope, StaticDataBindingEntry,
};
use crate::guest_contracts::{
    ComponentDescriptor, DomainEvent, DomainRejection, GuestStateSnapshot, LifecycleFailure,
};
use crate::hasher::{CanonicalHasher, DeterministicBinaryWriter};
use crate::primitives::{DataLoadMode, EventSchedule, ExecutionProfile, SemVer, Sha256Digest};
use crate::structured_value::{
    FieldEntry, ScalarValue, StructuredValue, TaggedEntry, ValueNode, canonicalize_f32_bits,
    canonicalize_f64_bits,
};
use thiserror::Error;

pub const SPEC_VERSION: u16 = 1;
const WGQI_MAGIC: &[u8; 4] = b"WGQI";
const WGQO_MAGIC: &[u8; 4] = b"WGQO";
const WGQS_MAGIC: &[u8; 4] = b"WGQS";

#[derive(Debug, Error)]
#[error("{0}")]
pub struct WireFormatError(pub String);

pub struct DeterministicBinaryReader<'a> {
    slice: &'a [u8],
}

impl<'a> DeterministicBinaryReader<'a> {
    pub fn new(slice: &'a [u8]) -> Self {
        Self { slice }
    }

    pub fn remaining(&self) -> usize {
        self.slice.len()
    }

    pub fn read_raw_bytes(&mut self, count: usize) -> Result<&'a [u8], WireFormatError> {
        if self.slice.len() < count {
            return Err(WireFormatError(format!(
                "Unexpected end of stream reading {count} bytes (remaining {}).",
                self.slice.len()
            )));
        }
        let (head, tail) = self.slice.split_at(count);
        self.slice = tail;
        Ok(head)
    }

    pub fn read_u8(&mut self) -> Result<u8, WireFormatError> {
        Ok(self.read_raw_bytes(1)?[0])
    }

    pub fn read_bool(&mut self) -> Result<bool, WireFormatError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            b => Err(WireFormatError(format!("Invalid boolean byte 0x{b:02X}."))),
        }
    }

    pub fn read_u16(&mut self) -> Result<u16, WireFormatError> {
        Ok(u16::from_le_bytes(self.read_raw_bytes(2)?.try_into().unwrap()))
    }

    pub fn read_i32(&mut self) -> Result<i32, WireFormatError> {
        Ok(i32::from_le_bytes(self.read_raw_bytes(4)?.try_into().unwrap()))
    }

    pub fn read_u32(&mut self) -> Result<u32, WireFormatError> {
        Ok(u32::from_le_bytes(self.read_raw_bytes(4)?.try_into().unwrap()))
    }

    pub fn read_i64(&mut self) -> Result<i64, WireFormatError> {
        Ok(i64::from_le_bytes(self.read_raw_bytes(8)?.try_into().unwrap()))
    }

    pub fn read_u64(&mut self) -> Result<u64, WireFormatError> {
        Ok(u64::from_le_bytes(self.read_raw_bytes(8)?.try_into().unwrap()))
    }

    pub fn read_canonical_f32_bits(&mut self) -> Result<u32, WireFormatError> {
        let bits = self.read_u32()?;
        Ok(canonicalize_f32_bits(f32::from_bits(bits)))
    }

    pub fn read_canonical_f64_bits(&mut self) -> Result<u64, WireFormatError> {
        let bits = self.read_u64()?;
        Ok(canonicalize_f64_bits(f64::from_bits(bits)))
    }

    pub fn read_length_prefixed_bytes(&mut self, max_bytes: usize) -> Result<Vec<u8>, WireFormatError> {
        let len = self.read_u32()? as usize;
        if len > max_bytes {
            return Err(WireFormatError(format!(
                "Byte slice length {len} exceeds limit {max_bytes}."
            )));
        }
        Ok(self.read_raw_bytes(len)?.to_vec())
    }

    pub fn read_string(&mut self, max_bytes: usize) -> Result<String, WireFormatError> {
        let len = self.read_u32()? as usize;
        if len > max_bytes {
            return Err(WireFormatError(format!(
                "String byte length {len} exceeds limit {max_bytes}."
            )));
        }
        let raw = self.read_raw_bytes(len)?;
        std::str::from_utf8(raw)
            .map(|s| s.to_string())
            .map_err(|e| WireFormatError(format!("Invalid UTF-8 string bytes: {e}")))
    }

    pub fn read_optional_string(&mut self) -> Result<Option<String>, WireFormatError> {
        if self.read_bool()? {
            Ok(Some(self.read_string(4 * 1024 * 1024)?))
        } else {
            Ok(None)
        }
    }

    pub fn read_optional_u64(&mut self) -> Result<Option<u64>, WireFormatError> {
        if self.read_bool()? {
            Ok(Some(self.read_u64()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_digest(&mut self) -> Result<Sha256Digest, WireFormatError> {
        let raw = self.read_raw_bytes(Sha256Digest::BYTE_LENGTH)?;
        Sha256Digest::from_bytes(raw).map_err(WireFormatError)
    }

    pub fn read_optional_digest(&mut self) -> Result<Option<Sha256Digest>, WireFormatError> {
        if self.read_bool()? {
            Ok(Some(self.read_digest()?))
        } else {
            Ok(None)
        }
    }

    pub fn read_semver(&mut self) -> Result<SemVer, WireFormatError> {
        Ok(SemVer::new(
            self.read_u32()?,
            self.read_u32()?,
            self.read_u32()?,
        ))
    }

    pub fn read_event_schedule(&mut self) -> Result<EventSchedule, WireFormatError> {
        if self.read_bool()? {
            Ok(EventSchedule::AfterTicks(self.read_u64()?))
        } else {
            Ok(EventSchedule::NoneScheduled)
        }
    }

    pub fn read_execution_profile(&mut self) -> Result<ExecutionProfile, WireFormatError> {
        Ok(ExecutionProfile {
            max_linear_memory_pages: self.read_u32()?,
            max_table_elements: self.read_u32()?,
            max_value_arena_nodes: self.read_u32()?,
            max_wasm_stack_bytes: self.read_i32()?,
            max_zero_tick_cascades: self.read_u32()?,
            max_events_per_advance: self.read_u32()?,
            fuel_per_call: self.read_optional_u64()?,
            enable_simd: self.read_bool()?,
        })
    }

    pub fn read_structured_value(
        &mut self,
        max_arena_nodes: u32,
    ) -> Result<StructuredValue, WireFormatError> {
        let count = self.read_u32()?;
        if count > max_arena_nodes {
            return Err(WireFormatError(format!(
                "StructuredValue node count {count} exceeds limit {max_arena_nodes}."
            )));
        }
        let mut nodes = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let kind = self.read_u8()?;
            let node = match kind {
                0 => ValueNode::Scalar(self.read_scalar()?),
                1 => {
                    let len = self.read_u32()?;
                    if len > max_arena_nodes {
                        return Err(WireFormatError(format!(
                            "Sequence length {len} exceeds {max_arena_nodes}."
                        )));
                    }
                    let mut items = Vec::with_capacity(len as usize);
                    for _ in 0..len {
                        items.push(self.read_u32()?);
                    }
                    ValueNode::Sequence(items)
                }
                2 => {
                    let len = self.read_u32()?;
                    if len > max_arena_nodes {
                        return Err(WireFormatError(format!(
                            "Mapping length {len} exceeds {max_arena_nodes}."
                        )));
                    }
                    let mut entries = Vec::with_capacity(len as usize);
                    for _ in 0..len {
                        let key = self.read_string(4 * 1024 * 1024)?;
                        let node_index = self.read_u32()?;
                        entries.push(FieldEntry { key, node_index });
                    }
                    ValueNode::Mapping(entries)
                }
                3 => {
                    let tag = self.read_string(4 * 1024 * 1024)?;
                    let payload_index = if self.read_bool()? {
                        Some(self.read_u32()?)
                    } else {
                        None
                    };
                    ValueNode::Tagged(TaggedEntry { tag, payload_index })
                }
                other => {
                    return Err(WireFormatError(format!("Unknown ValueNodeKind {other}.")));
                }
            };
            nodes.push(node);
        }

        StructuredValue::new_validated(nodes, max_arena_nodes)
            .map_err(|e| WireFormatError(format!("Non-canonical StructuredValue: {e}")))
    }

    fn read_scalar(&mut self) -> Result<ScalarValue, WireFormatError> {
        match self.read_u8()? {
            0 => Ok(ScalarValue::NoneVal),
            1 => Ok(ScalarValue::BoolVal(self.read_bool()?)),
            2 => Ok(ScalarValue::S32Val(self.read_i32()?)),
            3 => Ok(ScalarValue::S64Val(self.read_i64()?)),
            4 => Ok(ScalarValue::U32Val(self.read_u32()?)),
            5 => Ok(ScalarValue::U64Val(self.read_u64()?)),
            6 => Ok(ScalarValue::F32Val(self.read_canonical_f32_bits()?)),
            7 => Ok(ScalarValue::F64Val(self.read_canonical_f64_bits()?)),
            8 => Ok(ScalarValue::StrVal(self.read_string(4 * 1024 * 1024)?)),
            9 => Ok(ScalarValue::BytesVal(
                self.read_length_prefixed_bytes(64 * 1024 * 1024)?,
            )),
            other => Err(WireFormatError(format!("Unknown ScalarKind {other}."))),
        }
    }

    pub fn read_domain_event(&mut self, max_arena_nodes: u32) -> Result<DomainEvent, WireFormatError> {
        Ok(DomainEvent {
            event_kind: self.read_string(4 * 1024 * 1024)?,
            payload: self.read_structured_value(max_arena_nodes)?,
        })
    }

    pub fn read_component_descriptor(&mut self) -> Result<ComponentDescriptor, WireFormatError> {
        Ok(ComponentDescriptor {
            game_id: self.read_string(4 * 1024 * 1024)?,
            logic_version: self.read_semver()?,
            state_schema_version: self.read_semver()?,
        })
    }

    pub fn read_guest_state_snapshot(
        &mut self,
        max_arena_nodes: u32,
    ) -> Result<GuestStateSnapshot, WireFormatError> {
        Ok(GuestStateSnapshot {
            schema_version: self.read_semver()?,
            tick: self.read_u64()?,
            schedule: self.read_event_schedule()?,
            state_digest: self.read_digest()?,
            structured_state: self.read_structured_value(max_arena_nodes)?,
            auxiliary_blob: self.read_length_prefixed_bytes(64 * 1024 * 1024)?,
        })
    }

    pub fn read_command_envelope(
        &mut self,
        max_arena_nodes: u32,
    ) -> Result<CommandEnvelope, WireFormatError> {
        let sequence = self.read_u64()?;
        let logical_tick = self.read_u64()?;
        let kind = QueueCommandKind::from_byte(self.read_u8()?).map_err(WireFormatError)?;

        let command = match kind {
            QueueCommandKind::InitSession => {
                let session_id = self.read_string(4 * 1024 * 1024)?;
                let initial_seed = self.read_u64()?;
                let profile = self.read_execution_profile()?;
                let params = self.read_structured_value(profile.max_value_arena_nodes)?;
                QueueCommandPayload::InitSession {
                    session_id,
                    initial_seed,
                    profile,
                    params,
                }
            }
            QueueCommandKind::LoadLogic => QueueCommandPayload::LoadLogic {
                logic_digest: self.read_digest()?,
            },
            QueueCommandKind::LoadStaticData => QueueCommandPayload::LoadStaticData {
                namespace: self.read_string(4 * 1024 * 1024)?,
                schema_version: self.read_semver()?,
                content_digest: self.read_digest()?,
                mode: DataLoadMode::from_byte(self.read_u8()?).map_err(WireFormatError)?,
            },
            QueueCommandKind::RemoveStaticData => QueueCommandPayload::RemoveStaticData {
                namespace: self.read_string(4 * 1024 * 1024)?,
            },
            QueueCommandKind::DomainCommand => QueueCommandPayload::DomainCommand {
                actor_id: self.read_optional_string()?,
                command_kind: self.read_string(4 * 1024 * 1024)?,
                payload: self.read_structured_value(max_arena_nodes)?,
            },
            QueueCommandKind::AdvanceClock => QueueCommandPayload::AdvanceClock,
            QueueCommandKind::UpgradeLogic => QueueCommandPayload::UpgradeLogic {
                target_logic_digest: self.read_digest()?,
                migration_params: self.read_structured_value(max_arena_nodes)?,
            },
            QueueCommandKind::CreateSnapshot => QueueCommandPayload::CreateSnapshot,
            QueueCommandKind::RestoreSnapshot => QueueCommandPayload::RestoreSnapshot {
                snapshot_digest: self.read_digest()?,
            },
            QueueCommandKind::AssertStateHash => QueueCommandPayload::AssertStateHash {
                expected_state_digest: self.read_digest()?,
            },
        };

        Ok(CommandEnvelope {
            sequence,
            logical_tick,
            command,
        })
    }

    pub fn read_response_envelope(
        &mut self,
        max_arena_nodes: u32,
    ) -> Result<ResponseEnvelope, WireFormatError> {
        let sequence = self.read_u64()?;
        let logical_tick = self.read_u64()?;
        let step_count = self.read_u32()?;
        let mut scheduled_steps = Vec::with_capacity(step_count as usize);
        for _ in 0..step_count {
            let tick = self.read_u64()?;
            let ev_count = self.read_u32()?;
            let mut events = Vec::with_capacity(ev_count as usize);
            for _ in 0..ev_count {
                events.push(self.read_domain_event(max_arena_nodes)?);
            }
            scheduled_steps.push(ScheduledEventStep { tick, events });
        }

        let status = OutcomeStatus::from_byte(self.read_u8()?).map_err(WireFormatError)?;
        let payload_kind = self.read_u8()?;
        let payload = match payload_kind {
            1 => ResponsePayload::ControlAck {
                acknowledged_command: QueueCommandKind::from_byte(self.read_u8()?)
                    .map_err(WireFormatError)?,
                component: if self.read_bool()? {
                    Some(self.read_component_descriptor()?)
                } else {
                    None
                },
                snapshot_digest: self.read_optional_digest()?,
            },
            2 => {
                let response = self.read_structured_value(max_arena_nodes)?;
                let ev_count = self.read_u32()?;
                let mut events = Vec::with_capacity(ev_count as usize);
                for _ in 0..ev_count {
                    events.push(self.read_domain_event(max_arena_nodes)?);
                }
                ResponsePayload::DomainApplied { response, events }
            }
            3 => ResponsePayload::DomainRejected {
                rejection: DomainRejection {
                    code: self.read_string(4 * 1024 * 1024)?,
                    message: self.read_string(4 * 1024 * 1024)?,
                    details: self.read_structured_value(max_arena_nodes)?,
                },
            },
            4 => ResponsePayload::LifecycleFault {
                failure: LifecycleFailure {
                    code: self.read_string(4 * 1024 * 1024)?,
                    message: self.read_string(4 * 1024 * 1024)?,
                },
                fault_tick: self.read_u64()?,
            },
            5 => ResponsePayload::TrapFault {
                trap_code: CanonicalTrapCode::from_byte(self.read_u8()?)
                    .map_err(WireFormatError)?,
                fault_tick: self.read_u64()?,
            },
            other => {
                return Err(WireFormatError(format!(
                    "Unknown ResponsePayloadKind {other}."
                )));
            }
        };

        let next_event_tick = self.read_optional_u64()?;
        let post_state_digest = self.read_optional_digest()?;
        let rolling_transcript_digest = self.read_digest()?;

        Ok(ResponseEnvelope {
            sequence,
            logical_tick,
            scheduled_steps,
            status,
            payload,
            next_event_tick,
            post_state_digest,
            rolling_transcript_digest,
        })
    }
}

/// Decoded Input Command Queue (`WGQI`) stream, optionally carrying self-contained bundled artifacts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedCommandQueue {
    pub bundled_artifacts: Vec<BundledArtifact>,
    pub commands: Vec<CommandEnvelope>,
}

/// Canonical wire codecs for `WGQI`, `WGQO`, `WGQS`, and `WGQV` streams,
/// bit-for-bit identical to `WasmGameQueue.Protocol.WireCodec`.
pub struct WireCodec;

impl WireCodec {
    pub fn encode_command_queue(
        commands: &[CommandEnvelope],
        bundled_artifacts: Option<&[BundledArtifact]>,
    ) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(1024);
        w.write_raw_bytes(WGQI_MAGIC);
        w.write_u16(SPEC_VERSION);

        let artifacts = bundled_artifacts.unwrap_or(&[]);
        w.write_u32(artifacts.len() as u32);
        for artifact in artifacts {
            w.write_u8(artifact.kind as u8);
            w.write_digest(artifact.digest);
            w.write_length_prefixed_bytes(&artifact.payload_bytes);
        }

        w.write_u32(commands.len() as u32);
        for cmd in commands {
            let mut fw = DeterministicBinaryWriter::with_capacity(128);
            fw.write_command_envelope(cmd);
            w.write_length_prefixed_bytes(fw.as_slice());
        }

        w.into_vec()
    }

    pub fn decode_command_queue(
        data: &[u8],
        max_arena_nodes: u32,
    ) -> Result<DecodedCommandQueue, WireFormatError> {
        let mut reader = DeterministicBinaryReader::new(data);
        verify_header(&mut reader, WGQI_MAGIC, "WGQI")?;

        let artifact_count = reader.read_u32()?;
        let mut bundled_artifacts = Vec::with_capacity(artifact_count as usize);
        for _ in 0..artifact_count {
            let kind = BundledArtifactKind::from_byte(reader.read_u8()?).map_err(WireFormatError)?;
            let digest = reader.read_digest()?;
            let payload_bytes = reader.read_length_prefixed_bytes(64 * 1024 * 1024)?;
            bundled_artifacts.push(BundledArtifact {
                kind,
                digest,
                payload_bytes,
            });
        }

        let cmd_count = reader.read_u32()?;
        let mut commands = Vec::with_capacity(cmd_count as usize);
        let mut active_max_nodes = max_arena_nodes;

        for i in 0..cmd_count {
            let frame_bytes = reader.read_length_prefixed_bytes(64 * 1024 * 1024)?;
            let mut frame_reader = DeterministicBinaryReader::new(&frame_bytes);
            let env = frame_reader.read_command_envelope(active_max_nodes)?;
            if frame_reader.remaining() != 0 {
                return Err(WireFormatError(format!(
                    "Trailing {} bytes in WGQI command frame {i}.",
                    frame_reader.remaining()
                )));
            }
            if let QueueCommandPayload::InitSession { ref profile, .. } = env.command {
                active_max_nodes = profile.max_value_arena_nodes;
            }
            commands.push(env);
        }

        if reader.remaining() != 0 {
            return Err(WireFormatError(format!(
                "Trailing {} bytes after WGQI stream.",
                reader.remaining()
            )));
        }

        Ok(DecodedCommandQueue {
            bundled_artifacts,
            commands,
        })
    }

    pub fn encode_response_queue(responses: &[ResponseEnvelope]) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(1024);
        w.write_raw_bytes(WGQO_MAGIC);
        w.write_u16(SPEC_VERSION);
        w.write_u32(responses.len() as u32);

        for resp in responses {
            let mut fw = DeterministicBinaryWriter::with_capacity(128);
            fw.write_response_body_without_transcript(
                resp.sequence,
                resp.logical_tick,
                &resp.scheduled_steps,
                resp.status,
                &resp.payload,
                resp.next_event_tick,
                resp.post_state_digest,
            );
            fw.write_digest(resp.rolling_transcript_digest);
            w.write_length_prefixed_bytes(fw.as_slice());
        }

        w.into_vec()
    }

    pub fn decode_response_queue(
        data: &[u8],
        max_arena_nodes: u32,
    ) -> Result<Vec<ResponseEnvelope>, WireFormatError> {
        let mut reader = DeterministicBinaryReader::new(data);
        verify_header(&mut reader, WGQO_MAGIC, "WGQO")?;

        let count = reader.read_u32()?;
        let mut responses = Vec::with_capacity(count as usize);
        for i in 0..count {
            let frame_bytes = reader.read_length_prefixed_bytes(64 * 1024 * 1024)?;
            let mut frame_reader = DeterministicBinaryReader::new(&frame_bytes);
            let resp = frame_reader.read_response_envelope(max_arena_nodes)?;
            if frame_reader.remaining() != 0 {
                return Err(WireFormatError(format!(
                    "Trailing {} bytes in WGQO response frame {i}.",
                    frame_reader.remaining()
                )));
            }
            responses.push(resp);
        }

        if reader.remaining() != 0 {
            return Err(WireFormatError(format!(
                "Trailing {} bytes after WGQO stream.",
                reader.remaining()
            )));
        }

        Ok(responses)
    }

    pub fn encode_snapshot(snapshot: &SnapshotEnvelope) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(512);
        w.write_raw_bytes(WGQS_MAGIC);
        w.write_u16(SPEC_VERSION);
        w.write_snapshot_body_without_outer_digest(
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
        w.write_digest(snapshot.snapshot_digest);
        w.into_vec()
    }

    pub fn decode_snapshot(data: &[u8]) -> Result<SnapshotEnvelope, WireFormatError> {
        let mut reader = DeterministicBinaryReader::new(data);
        verify_header(&mut reader, WGQS_MAGIC, "WGQS")?;

        let session_id = reader.read_string(4 * 1024 * 1024)?;
        let sequence = reader.read_u64()?;
        let logical_tick = reader.read_u64()?;
        let next_event_tick = reader.read_optional_u64()?;
        let execution_profile = reader.read_execution_profile()?;
        let rolling_transcript_digest = reader.read_digest()?;
        let logic_digest = reader.read_digest()?;
        let logic_version = reader.read_semver()?;

        let manifest_count = reader.read_u32()?;
        let mut static_data_manifest = Vec::with_capacity(manifest_count as usize);
        for _ in 0..manifest_count {
            static_data_manifest.push(StaticDataBindingEntry {
                namespace: reader.read_string(4 * 1024 * 1024)?,
                schema_version: reader.read_semver()?,
                mode: DataLoadMode::from_byte(reader.read_u8()?).map_err(WireFormatError)?,
                content_digest: reader.read_digest()?,
            });
        }

        let guest_snapshot =
            reader.read_guest_state_snapshot(execution_profile.max_value_arena_nodes)?;
        let snapshot_digest = reader.read_digest()?;

        if reader.remaining() != 0 {
            return Err(WireFormatError(format!(
                "Trailing {} bytes after WGQS snapshot.",
                reader.remaining()
            )));
        }

        let expected = CanonicalHasher::compute_snapshot_digest(
            &session_id,
            sequence,
            logical_tick,
            next_event_tick,
            &execution_profile,
            rolling_transcript_digest,
            logic_digest,
            logic_version,
            &static_data_manifest,
            &guest_snapshot,
        );

        if snapshot_digest != expected {
            return Err(WireFormatError(format!(
                "Snapshot integrity check failed: expected {expected}, found {snapshot_digest}."
            )));
        }

        Ok(SnapshotEnvelope {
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
            snapshot_digest,
        })
    }

    pub fn encode_structured_value_payload(value: &StructuredValue) -> Vec<u8> {
        let mut w = DeterministicBinaryWriter::with_capacity(128);
        w.write_structured_value(value);
        w.into_vec()
    }

    pub fn decode_structured_value_payload(
        bytes: &[u8],
        max_arena_nodes: u32,
    ) -> Result<StructuredValue, WireFormatError> {
        let mut reader = DeterministicBinaryReader::new(bytes);
        let value = reader.read_structured_value(max_arena_nodes)?;
        if reader.remaining() != 0 {
            return Err(WireFormatError(format!(
                "Trailing {} bytes after StructuredValue payload.",
                reader.remaining()
            )));
        }
        Ok(value)
    }
}

fn verify_header(
    reader: &mut DeterministicBinaryReader<'_>,
    expected_magic: &[u8; 4],
    name: &str,
) -> Result<(), WireFormatError> {
    let magic = reader.read_raw_bytes(4)?;
    if magic != expected_magic {
        return Err(WireFormatError(format!("Invalid {name} magic header.")));
    }
    let version = reader.read_u16()?;
    if version != SPEC_VERSION {
        return Err(WireFormatError(format!(
            "Unsupported {name} spec version {version} (expected {SPEC_VERSION})."
        )));
    }
    Ok(())
}
