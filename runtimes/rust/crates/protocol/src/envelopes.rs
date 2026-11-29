use crate::guest_contracts::{
    ComponentDescriptor, DomainEvent, DomainRejection, GuestStateSnapshot, LifecycleFailure,
};
use crate::primitives::{DataLoadMode, ExecutionProfile, SemVer, Sha256Digest};
use crate::structured_value::StructuredValue;

/// Discriminant tag for commands in an Input Command Queue (`WGQI`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum QueueCommandKind {
    InitSession = 1,
    LoadLogic = 2,
    LoadStaticData = 3,
    RemoveStaticData = 4,
    DomainCommand = 5,
    AdvanceClock = 6,
    UpgradeLogic = 7,
    CreateSnapshot = 8,
    RestoreSnapshot = 9,
    AssertStateHash = 10,
}

impl QueueCommandKind {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            1 => Ok(Self::InitSession),
            2 => Ok(Self::LoadLogic),
            3 => Ok(Self::LoadStaticData),
            4 => Ok(Self::RemoveStaticData),
            5 => Ok(Self::DomainCommand),
            6 => Ok(Self::AdvanceClock),
            7 => Ok(Self::UpgradeLogic),
            8 => Ok(Self::CreateSnapshot),
            9 => Ok(Self::RestoreSnapshot),
            10 => Ok(Self::AssertStateHash),
            _ => Err(format!("Unknown QueueCommandKind {b}.")),
        }
    }
}

/// Ten host/domain command variants in `WGQI`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueCommandPayload {
    InitSession {
        session_id: String,
        initial_seed: u64,
        profile: ExecutionProfile,
        params: StructuredValue,
    },
    LoadLogic {
        logic_digest: Sha256Digest,
    },
    LoadStaticData {
        namespace: String,
        schema_version: SemVer,
        content_digest: Sha256Digest,
        mode: DataLoadMode,
    },
    RemoveStaticData {
        namespace: String,
    },
    DomainCommand {
        actor_id: Option<String>,
        command_kind: String,
        payload: StructuredValue,
    },
    AdvanceClock,
    UpgradeLogic {
        target_logic_digest: Sha256Digest,
        migration_params: StructuredValue,
    },
    CreateSnapshot,
    RestoreSnapshot {
        snapshot_digest: Sha256Digest,
    },
    AssertStateHash {
        expected_state_digest: Sha256Digest,
    },
}

impl QueueCommandPayload {
    pub fn kind(&self) -> QueueCommandKind {
        match self {
            Self::InitSession { .. } => QueueCommandKind::InitSession,
            Self::LoadLogic { .. } => QueueCommandKind::LoadLogic,
            Self::LoadStaticData { .. } => QueueCommandKind::LoadStaticData,
            Self::RemoveStaticData { .. } => QueueCommandKind::RemoveStaticData,
            Self::DomainCommand { .. } => QueueCommandKind::DomainCommand,
            Self::AdvanceClock => QueueCommandKind::AdvanceClock,
            Self::UpgradeLogic { .. } => QueueCommandKind::UpgradeLogic,
            Self::CreateSnapshot => QueueCommandKind::CreateSnapshot,
            Self::RestoreSnapshot { .. } => QueueCommandKind::RestoreSnapshot,
            Self::AssertStateHash { .. } => QueueCommandKind::AssertStateHash,
        }
    }
}

/// Input Command Queue (`WGQI`) record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEnvelope {
    pub sequence: u64,
    pub logical_tick: u64,
    pub command: QueueCommandPayload,
}

/// Batch of autonomous domain events emitted by `step-next-event` at `tick`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduledEventStep {
    pub tick: u64,
    pub events: Vec<DomainEvent>,
}

/// Runtime-independent trap classification hashed in `WGQO` fault envelopes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CanonicalTrapCode {
    Unreachable = 1,
    MemoryOutOfBounds = 2,
    TableOutOfBounds = 3,
    StackOverflow = 4,
    IntegerOverflow = 5,
    IntegerDivideByZero = 6,
    BadConversionToInteger = 7,
    IndirectCallFailure = 8,
    OutOfFuel = 9,
    ComponentAbiViolation = 10,
    UnknownTrap = 255,
}

impl CanonicalTrapCode {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            1 => Ok(Self::Unreachable),
            2 => Ok(Self::MemoryOutOfBounds),
            3 => Ok(Self::TableOutOfBounds),
            4 => Ok(Self::StackOverflow),
            5 => Ok(Self::IntegerOverflow),
            6 => Ok(Self::IntegerDivideByZero),
            7 => Ok(Self::BadConversionToInteger),
            8 => Ok(Self::IndirectCallFailure),
            9 => Ok(Self::OutOfFuel),
            10 => Ok(Self::ComponentAbiViolation),
            255 => Ok(Self::UnknownTrap),
            _ => Err(format!("Unknown CanonicalTrapCode {b}.")),
        }
    }
}

/// Outcome status of a processed `CommandEnvelope`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum OutcomeStatus {
    Applied = 1,
    DomainRejected = 2,
    LifecycleFault = 3,
    TrapFault = 4,
}

impl OutcomeStatus {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            1 => Ok(Self::Applied),
            2 => Ok(Self::DomainRejected),
            3 => Ok(Self::LifecycleFault),
            4 => Ok(Self::TrapFault),
            _ => Err(format!("Unknown OutcomeStatus {b}.")),
        }
    }
}

/// Discriminant for `ResponsePayload`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ResponsePayloadKind {
    ControlAck = 1,
    DomainApplied = 2,
    DomainRejected = 3,
    LifecycleFault = 4,
    TrapFault = 5,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResponsePayload {
    ControlAck {
        acknowledged_command: QueueCommandKind,
        component: Option<ComponentDescriptor>,
        snapshot_digest: Option<Sha256Digest>,
    },
    DomainApplied {
        response: StructuredValue,
        events: Vec<DomainEvent>,
    },
    DomainRejected {
        rejection: DomainRejection,
    },
    LifecycleFault {
        failure: LifecycleFailure,
        fault_tick: u64,
    },
    TrapFault {
        trap_code: CanonicalTrapCode,
        fault_tick: u64,
    },
}

impl ResponsePayload {
    pub fn kind(&self) -> ResponsePayloadKind {
        match self {
            Self::ControlAck { .. } => ResponsePayloadKind::ControlAck,
            Self::DomainApplied { .. } => ResponsePayloadKind::DomainApplied,
            Self::DomainRejected { .. } => ResponsePayloadKind::DomainRejected,
            Self::LifecycleFault { .. } => ResponsePayloadKind::LifecycleFault,
            Self::TrapFault { .. } => ResponsePayloadKind::TrapFault,
        }
    }
}

/// Output Response Queue (`WGQO`) record strictly 1:1 correlated with `CommandEnvelope.sequence`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseEnvelope {
    pub sequence: u64,
    pub logical_tick: u64,
    pub scheduled_steps: Vec<ScheduledEventStep>,
    pub status: OutcomeStatus,
    pub payload: ResponsePayload,
    pub next_event_tick: Option<u64>,
    pub post_state_digest: Option<Sha256Digest>,
    pub rolling_transcript_digest: Sha256Digest,
}

/// Entry in the ordered active static data manifest persisted inside snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticDataBindingEntry {
    pub namespace: String,
    pub schema_version: SemVer,
    pub mode: DataLoadMode,
    pub content_digest: Sha256Digest,
}

/// Self-describing State Snapshot (`WGQS`) envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotEnvelope {
    pub session_id: String,
    pub sequence: u64,
    pub logical_tick: u64,
    pub next_event_tick: Option<u64>,
    pub execution_profile: ExecutionProfile,
    pub rolling_transcript_digest: Sha256Digest,
    pub logic_digest: Sha256Digest,
    pub logic_version: SemVer,
    pub static_data_manifest: Vec<StaticDataBindingEntry>,
    pub guest_snapshot: GuestStateSnapshot,
    pub snapshot_digest: Sha256Digest,
}

/// Kind of inline artifact bundled in a self-contained `WGQI` replay archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum BundledArtifactKind {
    WasmComponent = 1,
    StaticDataValue = 2,
    Snapshot = 3,
}

impl BundledArtifactKind {
    pub fn from_byte(b: u8) -> Result<Self, String> {
        match b {
            1 => Ok(Self::WasmComponent),
            2 => Ok(Self::StaticDataValue),
            3 => Ok(Self::Snapshot),
            _ => Err(format!("Unknown BundledArtifactKind {b}.")),
        }
    }
}

/// Content-addressed artifact entry inside a self-contained `WGQI` archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundledArtifact {
    pub kind: BundledArtifactKind,
    pub digest: Sha256Digest,
    pub payload_bytes: Vec<u8>,
}
