use thiserror::Error;
use wasm_game_queue_protocol::{
    CanonicalTrapCode, CommandOutcome, ComponentDescriptor, DomainCommand, DomainRejection,
    EventSchedule, ExecutionProfile, GuestStateSnapshot, LifecycleFailure, LogicalClock, SemVer,
    SessionInit, Sha256Digest, StaticDataPack, StructuredValue, TickOutcome,
};

#[derive(Debug, Error)]
#[error("WASM trap ({trap_code:?}): {message}")]
pub struct ComponentTrapError {
    pub trap_code: CanonicalTrapCode,
    pub message: String,
}

impl ComponentTrapError {
    pub fn new(trap_code: CanonicalTrapCode, message: impl Into<String>) -> Self {
        Self {
            trap_code,
            message: message.into(),
        }
    }
}

/// Instantiated guest game logic component sandbox matching `wit/game-queue.wit`.
pub trait GameComponentInstance {
    fn describe(&mut self) -> Result<ComponentDescriptor, ComponentTrapError>;
    fn init_session(
        &mut self,
        config: &SessionInit,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError>;
    fn apply_static_data(
        &mut self,
        clock: LogicalClock,
        pack: &StaticDataPack,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError>;
    fn remove_static_data(
        &mut self,
        clock: LogicalClock,
        namespace: &str,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError>;
    fn step_next_event(
        &mut self,
        tick: u64,
    ) -> Result<Result<TickOutcome, LifecycleFailure>, ComponentTrapError>;
    fn apply_command(
        &mut self,
        cmd: &DomainCommand,
    ) -> Result<Result<CommandOutcome, DomainRejection>, ComponentTrapError>;
    fn compute_state_hash(&mut self) -> Result<Sha256Digest, ComponentTrapError>;
    fn export_state(
        &mut self,
        tick: u64,
    ) -> Result<Result<GuestStateSnapshot, LifecycleFailure>, ComponentTrapError>;
    fn import_state(
        &mut self,
        snapshot: &GuestStateSnapshot,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError>;
    fn migrate_state(
        &mut self,
        clock: LogicalClock,
        from_logic_version: SemVer,
        prior_state: &GuestStateSnapshot,
        migration_params: &StructuredValue,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError>;
}

/// Factory that validates and instantiates guest WASM components under an `ExecutionProfile`.
pub trait GameComponentSandboxFactory {
    fn create_instance(
        &self,
        component_bytes: &[u8],
        profile: &ExecutionProfile,
    ) -> Result<Box<dyn GameComponentInstance>, LifecycleFailure>;
}

impl<T: GameComponentSandboxFactory + ?Sized> GameComponentSandboxFactory for std::rc::Rc<T> {
    fn create_instance(
        &self,
        component_bytes: &[u8],
        profile: &ExecutionProfile,
    ) -> Result<Box<dyn GameComponentInstance>, LifecycleFailure> {
        (**self).create_instance(component_bytes, profile)
    }
}

impl<T: GameComponentSandboxFactory + ?Sized> GameComponentSandboxFactory for std::sync::Arc<T> {
    fn create_instance(
        &self,
        component_bytes: &[u8],
        profile: &ExecutionProfile,
    ) -> Result<Box<dyn GameComponentInstance>, LifecycleFailure> {
        (**self).create_instance(component_bytes, profile)
    }
}
