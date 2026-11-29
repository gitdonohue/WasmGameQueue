use crate::validation::WasmDeterministicValidator;
use thiserror::Error;
use wasm_game_queue_protocol::{
    CanonicalTrapCode, CommandOutcome, ComponentDescriptor, DataLoadMode, DomainCommand,
    DomainEvent, DomainRejection, EventSchedule, ExecutionProfile, FieldEntry, GuestStateSnapshot,
    LifecycleFailure, LogicalClock, ScalarValue, SemVer, SessionInit, Sha256Digest, StaticDataPack,
    StructuredValue, TaggedEntry, TickOutcome, ValueNode, WASM_PAGE_SIZE_BYTES,
};
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder, Trap};

mod bindings {
    wasmtime::component::bindgen!({
        path: "../../../../wit",
        world: "game-component",
    });
}

use bindings::wasm_game_queue::core::types as wit_types;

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

struct StoreState {
    limits: StoreLimits,
}

/// Production WebAssembly Component Model sandbox powered by native Rust `wasmtime`
/// with Cranelift NaN canonicalization, zero ambient host imports, memory/table caps, and fuel metering.
#[derive(Clone, Debug, Default)]
pub struct WasmtimeComponentSandboxFactory;

impl WasmtimeComponentSandboxFactory {
    pub fn new() -> Self {
        Self
    }

    pub fn create_deterministic_config(profile: &ExecutionProfile) -> Config {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.cranelift_nan_canonicalization(true);
        config.wasm_relaxed_simd(false);
        config.wasm_simd(profile.enable_simd);
        config.wasm_bulk_memory(true);
        config.wasm_multi_value(true);
        if profile.max_wasm_stack_bytes > 0 {
            config.max_wasm_stack(profile.max_wasm_stack_bytes as usize);
        }
        config.consume_fuel(profile.fuel_per_call.is_some());
        config
    }
}

impl GameComponentSandboxFactory for WasmtimeComponentSandboxFactory {
    fn create_instance(
        &self,
        component_bytes: &[u8],
        profile: &ExecutionProfile,
    ) -> Result<Box<dyn GameComponentInstance>, LifecycleFailure> {
        WasmDeterministicValidator::validate(component_bytes)?;

        let config = Self::create_deterministic_config(profile);
        let engine = Engine::new(&config).map_err(|e| {
            LifecycleFailure::new("ComponentInstantiationFailed", e.to_string())
        })?;
        let component = Component::from_binary(&engine, component_bytes).map_err(|e| {
            LifecycleFailure::new("ComponentInstantiationFailed", e.to_string())
        })?;

        // Zero-function-import linker: `GameComponent` defines zero host functions.
        let linker: Linker<StoreState> = Linker::new(&engine);

        let max_memory_bytes = (profile.max_linear_memory_pages as usize)
            .saturating_mul(WASM_PAGE_SIZE_BYTES);
        let limits = StoreLimitsBuilder::new()
            .memory_size(max_memory_bytes)
            .table_elements(profile.max_table_elements as usize)
            .instances(16)
            .tables(16)
            .memories(4)
            .build();

        let mut store = Store::new(&engine, StoreState { limits });
        store.limiter(|state| &mut state.limits);

        if let Some(initial_fuel) = profile.fuel_per_call {
            store.set_fuel(initial_fuel).map_err(|e| {
                LifecycleFailure::new("ComponentInstantiationFailed", e.to_string())
            })?;
        }

        let bindings = bindings::GameComponent::instantiate(&mut store, &component, &linker)
            .map_err(|e| {
                LifecycleFailure::new("ComponentInstantiationFailed", e.to_string())
            })?;

        Ok(Box::new(WasmtimeComponentInstance {
            store,
            bindings,
            profile: profile.clone(),
        }))
    }
}

struct WasmtimeComponentInstance {
    store: Store<StoreState>,
    bindings: bindings::GameComponent,
    profile: ExecutionProfile,
}

impl WasmtimeComponentInstance {
    fn refill_fuel(&mut self) -> Result<(), ComponentTrapError> {
        if let Some(fuel) = self.profile.fuel_per_call {
            self.store.set_fuel(fuel).map_err(|e| {
                ComponentTrapError::new(CanonicalTrapCode::UnknownTrap, e.to_string())
            })?;
        }
        Ok(())
    }

    fn map_err(err: wasmtime::Error) -> ComponentTrapError {
        if let Some(trap) = err.downcast_ref::<Trap>() {
            let code = match trap {
                Trap::UnreachableCodeReached => CanonicalTrapCode::Unreachable,
                Trap::MemoryOutOfBounds => CanonicalTrapCode::MemoryOutOfBounds,
                Trap::TableOutOfBounds => CanonicalTrapCode::TableOutOfBounds,
                Trap::StackOverflow => CanonicalTrapCode::StackOverflow,
                Trap::IntegerOverflow => CanonicalTrapCode::IntegerOverflow,
                Trap::IntegerDivisionByZero => CanonicalTrapCode::IntegerDivideByZero,
                Trap::BadConversionToInteger => CanonicalTrapCode::BadConversionToInteger,
                Trap::IndirectCallToNull | Trap::BadSignature => {
                    CanonicalTrapCode::IndirectCallFailure
                }
                Trap::OutOfFuel => CanonicalTrapCode::OutOfFuel,
                Trap::StringOutOfBounds | Trap::CannotEnterComponent => {
                    CanonicalTrapCode::ComponentAbiViolation
                }
                _ => CanonicalTrapCode::UnknownTrap,
            };
            return ComponentTrapError::new(code, err.to_string());
        }

        let msg = err.to_string();
        let lower = msg.to_ascii_lowercase();
        let code = if lower.contains("all fuel consumed") || lower.contains("out of fuel") {
            CanonicalTrapCode::OutOfFuel
        } else if lower.contains("unreachable") {
            CanonicalTrapCode::Unreachable
        } else if lower.contains("out of bounds memory") {
            CanonicalTrapCode::MemoryOutOfBounds
        } else if lower.contains("call stack exhausted") {
            CanonicalTrapCode::StackOverflow
        } else if lower.contains("integer divide by zero") {
            CanonicalTrapCode::IntegerDivideByZero
        } else if lower.contains("integer overflow") {
            CanonicalTrapCode::IntegerOverflow
        } else {
            CanonicalTrapCode::UnknownTrap
        };
        ComponentTrapError::new(code, msg)
    }
}

impl GameComponentInstance for WasmtimeComponentInstance {
    fn describe(&mut self) -> Result<ComponentDescriptor, ComponentTrapError> {
        self.refill_fuel()?;
        let desc = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_describe(&mut self.store)
            .map_err(Self::map_err)?;
        Ok(from_wit_descriptor(desc))
    }

    fn init_session(
        &mut self,
        config: &SessionInit,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let wit_cfg = to_wit_session_init(config);
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_init_session(&mut self.store, &wit_cfg)
            .map_err(Self::map_err)?;
        Ok(res.map(from_wit_schedule).map_err(from_wit_failure))
    }

    fn apply_static_data(
        &mut self,
        clock: LogicalClock,
        pack: &StaticDataPack,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let wit_clock = to_wit_clock(clock);
        let wit_pack = to_wit_static_data_pack(pack);
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_apply_static_data(&mut self.store, wit_clock, &wit_pack)
            .map_err(Self::map_err)?;
        Ok(res.map(from_wit_schedule).map_err(from_wit_failure))
    }

    fn remove_static_data(
        &mut self,
        clock: LogicalClock,
        namespace: &str,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_remove_static_data(&mut self.store, to_wit_clock(clock), namespace)
            .map_err(Self::map_err)?;
        Ok(res.map(from_wit_schedule).map_err(from_wit_failure))
    }

    fn step_next_event(
        &mut self,
        tick: u64,
    ) -> Result<Result<TickOutcome, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let max_nodes = self.profile.max_value_arena_nodes;
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_step_next_event(&mut self.store, tick)
            .map_err(Self::map_err)?;
        match res {
            Ok(out) => Ok(Ok(from_wit_tick_outcome(out, max_nodes)?)),
            Err(fail) => Ok(Err(from_wit_failure(fail))),
        }
    }

    fn apply_command(
        &mut self,
        cmd: &DomainCommand,
    ) -> Result<Result<CommandOutcome, DomainRejection>, ComponentTrapError> {
        self.refill_fuel()?;
        let max_nodes = self.profile.max_value_arena_nodes;
        let wit_cmd = to_wit_domain_command(cmd);
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_apply_command(&mut self.store, &wit_cmd)
            .map_err(Self::map_err)?;
        match res {
            Ok(out) => Ok(Ok(from_wit_command_outcome(out, max_nodes)?)),
            Err(rej) => Ok(Err(from_wit_rejection(rej, max_nodes)?)),
        }
    }

    fn compute_state_hash(&mut self) -> Result<Sha256Digest, ComponentTrapError> {
        self.refill_fuel()?;
        let d = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_compute_state_hash(&mut self.store)
            .map_err(Self::map_err)?;
        Ok(from_wit_digest(d))
    }

    fn export_state(
        &mut self,
        tick: u64,
    ) -> Result<Result<GuestStateSnapshot, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let max_nodes = self.profile.max_value_arena_nodes;
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_export_state(&mut self.store, tick)
            .map_err(Self::map_err)?;
        match res {
            Ok(snap) => Ok(Ok(from_wit_snapshot(snap, max_nodes)?)),
            Err(fail) => Ok(Err(from_wit_failure(fail))),
        }
    }

    fn import_state(
        &mut self,
        snapshot: &GuestStateSnapshot,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let wit_snap = to_wit_snapshot(snapshot);
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_import_state(&mut self.store, &wit_snap)
            .map_err(Self::map_err)?;
        Ok(res.map(from_wit_schedule).map_err(from_wit_failure))
    }

    fn migrate_state(
        &mut self,
        clock: LogicalClock,
        from_logic_version: SemVer,
        prior_state: &GuestStateSnapshot,
        migration_params: &StructuredValue,
    ) -> Result<Result<EventSchedule, LifecycleFailure>, ComponentTrapError> {
        self.refill_fuel()?;
        let wit_snap = to_wit_snapshot(prior_state);
        let wit_params = to_wit_structured_value(migration_params);
        let res = self
            .bindings
            .wasm_game_queue_core_guest_logic()
            .call_migrate_state(
                &mut self.store,
                to_wit_clock(clock),
                to_wit_semver(from_logic_version),
                &wit_snap,
                &wit_params,
            )
            .map_err(Self::map_err)?;
        Ok(res.map(from_wit_schedule).map_err(from_wit_failure))
    }
}

// --- WIT <-> Protocol Mappers ---

fn to_wit_digest(d: Sha256Digest) -> wit_types::Sha256Digest {
    wit_types::Sha256Digest {
        w0: d.w0,
        w1: d.w1,
        w2: d.w2,
        w3: d.w3,
    }
}

fn from_wit_digest(d: wit_types::Sha256Digest) -> Sha256Digest {
    Sha256Digest {
        w0: d.w0,
        w1: d.w1,
        w2: d.w2,
        w3: d.w3,
    }
}

fn to_wit_semver(v: SemVer) -> wit_types::Semver {
    wit_types::Semver {
        major: v.major,
        minor: v.minor,
        patch: v.patch,
    }
}

fn from_wit_semver(v: wit_types::Semver) -> SemVer {
    SemVer::new(v.major, v.minor, v.patch)
}

fn to_wit_clock(c: LogicalClock) -> wit_types::LogicalClock {
    wit_types::LogicalClock {
        tick: c.tick,
        sequence: c.sequence,
    }
}

fn to_wit_schedule(s: EventSchedule) -> wit_types::EventSchedule {
    match s {
        EventSchedule::NoneScheduled => wit_types::EventSchedule::NoneScheduled,
        EventSchedule::AfterTicks(d) => wit_types::EventSchedule::AfterTicks(d),
    }
}

fn from_wit_schedule(s: wit_types::EventSchedule) -> EventSchedule {
    match s {
        wit_types::EventSchedule::NoneScheduled => EventSchedule::NoneScheduled,
        wit_types::EventSchedule::AfterTicks(d) => EventSchedule::AfterTicks(d),
    }
}

fn to_wit_load_mode(m: DataLoadMode) -> wit_types::DataLoadMode {
    match m {
        DataLoadMode::ReplaceAll => wit_types::DataLoadMode::ReplaceAll,
        DataLoadMode::Overlay => wit_types::DataLoadMode::Overlay,
    }
}

fn to_wit_structured_value(v: &StructuredValue) -> wit_types::StructuredValue {
    let nodes = v
        .nodes
        .iter()
        .map(|node| match node {
            ValueNode::Scalar(s) => wit_types::ValueNode::Scalar(match s {
                ScalarValue::NoneVal => wit_types::ScalarValue::NoneVal,
                ScalarValue::BoolVal(b) => wit_types::ScalarValue::BoolVal(*b),
                ScalarValue::S32Val(x) => wit_types::ScalarValue::S32Val(*x),
                ScalarValue::S64Val(x) => wit_types::ScalarValue::S64Val(*x),
                ScalarValue::U32Val(x) => wit_types::ScalarValue::U32Val(*x),
                ScalarValue::U64Val(x) => wit_types::ScalarValue::U64Val(*x),
                ScalarValue::F32Val(bits) => wit_types::ScalarValue::F32Val(f32::from_bits(*bits)),
                ScalarValue::F64Val(bits) => wit_types::ScalarValue::F64Val(f64::from_bits(*bits)),
                ScalarValue::StrVal(st) => wit_types::ScalarValue::StrVal(st.clone()),
                ScalarValue::BytesVal(b) => wit_types::ScalarValue::BytesVal(b.clone()),
            }),
            ValueNode::Sequence(seq) => wit_types::ValueNode::Sequence(seq.clone()),
            ValueNode::Mapping(entries) => wit_types::ValueNode::Mapping(
                entries
                    .iter()
                    .map(|e| wit_types::FieldEntry {
                        key: e.key.clone(),
                        node_index: e.node_index,
                    })
                    .collect(),
            ),
            ValueNode::Tagged(t) => wit_types::ValueNode::Tagged(wit_types::TaggedEntry {
                tag: t.tag.clone(),
                payload_index: t.payload_index,
            }),
        })
        .collect();
    wit_types::StructuredValue { nodes }
}

fn from_wit_structured_value(
    v: wit_types::StructuredValue,
    max_nodes: u32,
) -> Result<StructuredValue, ComponentTrapError> {
    let nodes = v
        .nodes
        .into_iter()
        .map(|node| match node {
            wit_types::ValueNode::Scalar(s) => ValueNode::Scalar(match s {
                wit_types::ScalarValue::NoneVal => ScalarValue::NoneVal,
                wit_types::ScalarValue::BoolVal(b) => ScalarValue::BoolVal(b),
                wit_types::ScalarValue::S32Val(x) => ScalarValue::S32Val(x),
                wit_types::ScalarValue::S64Val(x) => ScalarValue::S64Val(x),
                wit_types::ScalarValue::U32Val(x) => ScalarValue::U32Val(x),
                wit_types::ScalarValue::U64Val(x) => ScalarValue::U64Val(x),
                wit_types::ScalarValue::F32Val(f) => ScalarValue::f32(f),
                wit_types::ScalarValue::F64Val(f) => ScalarValue::f64(f),
                wit_types::ScalarValue::StrVal(st) => ScalarValue::StrVal(st),
                wit_types::ScalarValue::BytesVal(b) => ScalarValue::BytesVal(b),
            }),
            wit_types::ValueNode::Sequence(seq) => ValueNode::Sequence(seq),
            wit_types::ValueNode::Mapping(entries) => ValueNode::Mapping(
                entries
                    .into_iter()
                    .map(|e| FieldEntry {
                        key: e.key,
                        node_index: e.node_index,
                    })
                    .collect(),
            ),
            wit_types::ValueNode::Tagged(t) => ValueNode::Tagged(TaggedEntry {
                tag: t.tag,
                payload_index: t.payload_index,
            }),
        })
        .collect();

    StructuredValue::new_validated(nodes, max_nodes)
        .map_err(|e| ComponentTrapError::new(CanonicalTrapCode::ComponentAbiViolation, e.to_string()))
}

fn to_wit_session_init(init: &SessionInit) -> wit_types::SessionInit {
    wit_types::SessionInit {
        session_id: init.session_id.clone(),
        initial_seed: init.initial_seed,
        clock: to_wit_clock(init.clock),
        params: to_wit_structured_value(&init.params),
    }
}

fn to_wit_static_data_pack(pack: &StaticDataPack) -> wit_types::StaticDataPack {
    wit_types::StaticDataPack {
        namespace: pack.namespace.clone(),
        schema_version: to_wit_semver(pack.schema_version),
        content_digest: to_wit_digest(pack.content_digest),
        mode: to_wit_load_mode(pack.mode),
        payload: to_wit_structured_value(&pack.payload),
    }
}

fn to_wit_domain_command(cmd: &DomainCommand) -> wit_types::DomainCommand {
    wit_types::DomainCommand {
        clock: to_wit_clock(cmd.clock),
        actor_id: cmd.actor_id.clone(),
        command_kind: cmd.command_kind.clone(),
        payload: to_wit_structured_value(&cmd.payload),
    }
}

fn from_wit_domain_event(
    ev: wit_types::DomainEvent,
    max_nodes: u32,
) -> Result<DomainEvent, ComponentTrapError> {
    Ok(DomainEvent {
        event_kind: ev.event_kind,
        payload: from_wit_structured_value(ev.payload, max_nodes)?,
    })
}

fn from_wit_command_outcome(
    out: wit_types::CommandOutcome,
    max_nodes: u32,
) -> Result<CommandOutcome, ComponentTrapError> {
    let response = from_wit_structured_value(out.response, max_nodes)?;
    let mut events = Vec::with_capacity(out.events.len());
    for ev in out.events {
        events.push(from_wit_domain_event(ev, max_nodes)?);
    }
    Ok(CommandOutcome {
        response,
        events,
        schedule: from_wit_schedule(out.schedule),
    })
}

fn from_wit_tick_outcome(
    out: wit_types::TickOutcome,
    max_nodes: u32,
) -> Result<TickOutcome, ComponentTrapError> {
    let mut events = Vec::with_capacity(out.events.len());
    for ev in out.events {
        events.push(from_wit_domain_event(ev, max_nodes)?);
    }
    Ok(TickOutcome {
        events,
        schedule: from_wit_schedule(out.schedule),
    })
}

fn from_wit_rejection(
    rej: wit_types::DomainRejection,
    max_nodes: u32,
) -> Result<DomainRejection, ComponentTrapError> {
    Ok(DomainRejection {
        code: rej.code,
        message: rej.message,
        details: from_wit_structured_value(rej.details, max_nodes)?,
    })
}

fn from_wit_failure(f: wit_types::LifecycleFailure) -> LifecycleFailure {
    LifecycleFailure {
        code: f.code,
        message: f.message,
    }
}

fn from_wit_descriptor(d: wit_types::ComponentDescriptor) -> ComponentDescriptor {
    ComponentDescriptor {
        game_id: d.game_id,
        logic_version: from_wit_semver(d.logic_version),
        state_schema_version: from_wit_semver(d.state_schema_version),
    }
}

fn to_wit_snapshot(s: &GuestStateSnapshot) -> wit_types::StateSnapshot {
    wit_types::StateSnapshot {
        schema_version: to_wit_semver(s.schema_version),
        tick: s.tick,
        schedule: to_wit_schedule(s.schedule),
        state_digest: to_wit_digest(s.state_digest),
        structured_state: to_wit_structured_value(&s.structured_state),
        auxiliary_blob: s.auxiliary_blob.clone(),
    }
}

fn from_wit_snapshot(
    s: wit_types::StateSnapshot,
    max_nodes: u32,
) -> Result<GuestStateSnapshot, ComponentTrapError> {
    Ok(GuestStateSnapshot {
        schema_version: from_wit_semver(s.schema_version),
        tick: s.tick,
        schedule: from_wit_schedule(s.schedule),
        state_digest: from_wit_digest(s.state_digest),
        structured_state: from_wit_structured_value(s.structured_state, max_nodes)?,
        auxiliary_blob: s.auxiliary_blob,
    })
}
