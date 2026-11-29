use crate::primitives::{DataLoadMode, EventSchedule, LogicalClock, SemVer, Sha256Digest};
use crate::structured_value::StructuredValue;

/// Matches WIT `record session-init`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInit {
    pub session_id: String,
    pub initial_seed: u64,
    pub clock: LogicalClock,
    pub params: StructuredValue,
}

/// Matches WIT `record static-data-pack`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticDataPack {
    pub namespace: String,
    pub schema_version: SemVer,
    pub content_digest: Sha256Digest,
    pub mode: DataLoadMode,
    pub payload: StructuredValue,
}

/// Matches WIT `record domain-command`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainCommand {
    pub clock: LogicalClock,
    pub actor_id: Option<String>,
    pub command_kind: String,
    pub payload: StructuredValue,
}

/// Matches WIT `record domain-event`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainEvent {
    pub event_kind: String,
    pub payload: StructuredValue,
}

/// Matches WIT `record command-outcome`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    pub response: StructuredValue,
    pub events: Vec<DomainEvent>,
    pub schedule: EventSchedule,
}

/// Matches WIT `record tick-outcome`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickOutcome {
    pub events: Vec<DomainEvent>,
    pub schedule: EventSchedule,
}

/// Matches WIT `record domain-rejection`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainRejection {
    pub code: String,
    pub message: String,
    pub details: StructuredValue,
}

/// Matches WIT `record lifecycle-failure`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LifecycleFailure {
    pub code: String,
    pub message: String,
}

impl LifecycleFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Matches WIT `record state-snapshot`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuestStateSnapshot {
    pub schema_version: SemVer,
    pub tick: u64,
    pub schedule: EventSchedule,
    pub state_digest: Sha256Digest,
    pub structured_state: StructuredValue,
    pub auxiliary_blob: Vec<u8>,
}

/// Matches WIT `record component-descriptor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentDescriptor {
    pub game_id: String,
    pub logic_version: SemVer,
    pub state_schema_version: SemVer,
}
