//! Canonical ABI types of `wit/game-queue.wit` and conversions to and from the protocol types.

use crate::abi::{Ty, Val};
use wasm_game_queue_protocol::{
    CommandOutcome, ComponentDescriptor, DataLoadMode, DomainCommand, DomainEvent,
    DomainRejection, EventSchedule, FieldEntry, GuestStateSnapshot, LifecycleFailure, LogicalClock,
    ScalarValue, SemVer, SessionInit, Sha256Digest, StaticDataPack, StructuredValue, TaggedEntry,
    TickOutcome, ValueNode,
};

pub fn digest() -> Ty {
    Ty::Record(vec![Ty::U64, Ty::U64, Ty::U64, Ty::U64])
}

pub fn semver() -> Ty {
    Ty::Record(vec![Ty::U32, Ty::U32, Ty::U32])
}

fn scalar_value() -> Ty {
    Ty::Variant(vec![
        None,
        Some(Ty::Bool),
        Some(Ty::S32),
        Some(Ty::S64),
        Some(Ty::U32),
        Some(Ty::U64),
        Some(Ty::F32),
        Some(Ty::F64),
        Some(Ty::String),
        Some(Ty::list(Ty::U8)),
    ])
}

fn value_node() -> Ty {
    Ty::Variant(vec![
        Some(scalar_value()),
        Some(Ty::list(Ty::U32)),
        Some(Ty::list(Ty::Record(vec![Ty::String, Ty::U32]))),
        Some(Ty::Record(vec![Ty::String, Ty::option(Ty::U32)])),
    ])
}

pub fn structured_value() -> Ty {
    Ty::Record(vec![Ty::list(value_node())])
}

pub fn logical_clock() -> Ty {
    Ty::Record(vec![Ty::U64, Ty::U64])
}

pub fn event_schedule() -> Ty {
    Ty::Variant(vec![None, Some(Ty::U64)])
}

pub fn session_init() -> Ty {
    Ty::Record(vec![Ty::String, Ty::U64, logical_clock(), structured_value()])
}

pub fn static_data_pack() -> Ty {
    Ty::Record(vec![
        Ty::String,
        semver(),
        digest(),
        Ty::enumeration(2),
        structured_value(),
    ])
}

pub fn domain_command() -> Ty {
    Ty::Record(vec![
        logical_clock(),
        Ty::option(Ty::String),
        Ty::String,
        structured_value(),
    ])
}

fn domain_event() -> Ty {
    Ty::Record(vec![Ty::String, structured_value()])
}

pub fn command_outcome() -> Ty {
    Ty::Record(vec![structured_value(), Ty::list(domain_event()), event_schedule()])
}

pub fn tick_outcome() -> Ty {
    Ty::Record(vec![Ty::list(domain_event()), event_schedule()])
}

pub fn domain_rejection() -> Ty {
    Ty::Record(vec![Ty::String, Ty::String, structured_value()])
}

pub fn lifecycle_failure() -> Ty {
    Ty::Record(vec![Ty::String, Ty::String])
}

pub fn state_snapshot() -> Ty {
    Ty::Record(vec![
        semver(),
        Ty::U64,
        event_schedule(),
        digest(),
        structured_value(),
        Ty::list(Ty::U8),
    ])
}

pub fn component_descriptor() -> Ty {
    Ty::Record(vec![Ty::String, semver(), semver()])
}

/// Error raised when a lifted value does not have the shape its type promised.
#[derive(Debug)]
pub struct ShapeError;

type Lifted<T> = Result<T, ShapeError>;

fn fields(v: Val) -> Lifted<Vec<Val>> {
    match v {
        Val::Record(f) => Ok(f),
        _ => Err(ShapeError),
    }
}

fn string(v: Val) -> Lifted<String> {
    match v {
        Val::String(s) => Ok(s),
        _ => Err(ShapeError),
    }
}

fn u32_of(v: Val) -> Lifted<u32> {
    match v {
        Val::U32(x) => Ok(x),
        _ => Err(ShapeError),
    }
}

fn u64_of(v: Val) -> Lifted<u64> {
    match v {
        Val::U64(x) => Ok(x),
        _ => Err(ShapeError),
    }
}

fn list(v: Val) -> Lifted<Vec<Val>> {
    match v {
        Val::List(items) => Ok(items),
        _ => Err(ShapeError),
    }
}

fn bytes(v: Val) -> Lifted<Vec<u8>> {
    match v {
        Val::Bytes(b) => Ok(b),
        _ => Err(ShapeError),
    }
}

fn variant(v: Val) -> Lifted<(u32, Option<Val>)> {
    match v {
        Val::Variant(i, p) => Ok((i, p.map(|b| *b))),
        _ => Err(ShapeError),
    }
}

fn payload(p: Option<Val>) -> Lifted<Val> {
    p.ok_or(ShapeError)
}

fn take<const N: usize>(v: Val) -> Lifted<[Val; N]> {
    fields(v)?.try_into().map_err(|_| ShapeError)
}

/// Splits a lifted `result<T, E>` into `Ok(T)` / `Err(E)` values.
pub fn result(v: Val) -> Lifted<Result<Val, Val>> {
    match variant(v)? {
        (0, Some(ok)) => Ok(Ok(ok)),
        (1, Some(err)) => Ok(Err(err)),
        _ => Err(ShapeError),
    }
}

pub fn to_digest(d: Sha256Digest) -> Val {
    Val::Record(vec![
        Val::U64(d.w0),
        Val::U64(d.w1),
        Val::U64(d.w2),
        Val::U64(d.w3),
    ])
}

pub fn from_digest(v: Val) -> Lifted<Sha256Digest> {
    let [w0, w1, w2, w3] = take(v)?;
    Ok(Sha256Digest {
        w0: u64_of(w0)?,
        w1: u64_of(w1)?,
        w2: u64_of(w2)?,
        w3: u64_of(w3)?,
    })
}

pub fn to_semver(v: SemVer) -> Val {
    Val::Record(vec![Val::U32(v.major), Val::U32(v.minor), Val::U32(v.patch)])
}

fn from_semver(v: Val) -> Lifted<SemVer> {
    let [major, minor, patch] = take(v)?;
    Ok(SemVer::new(u32_of(major)?, u32_of(minor)?, u32_of(patch)?))
}

pub fn to_clock(c: LogicalClock) -> Val {
    Val::Record(vec![Val::U64(c.tick), Val::U64(c.sequence)])
}

fn to_schedule(s: EventSchedule) -> Val {
    match s {
        EventSchedule::NoneScheduled => Val::unit_case(0),
        EventSchedule::AfterTicks(d) => Val::case(1, Val::U64(d)),
    }
}

pub fn from_schedule(v: Val) -> Lifted<EventSchedule> {
    match variant(v)? {
        (0, None) => Ok(EventSchedule::NoneScheduled),
        (1, p) => Ok(EventSchedule::AfterTicks(u64_of(payload(p)?)?)),
        _ => Err(ShapeError),
    }
}

pub fn to_structured_value(v: &StructuredValue) -> Val {
    let nodes = v
        .nodes
        .iter()
        .map(|node| match node {
            ValueNode::Scalar(s) => Val::case(
                0,
                match s {
                    ScalarValue::NoneVal => Val::unit_case(0),
                    ScalarValue::BoolVal(b) => Val::case(1, Val::Bool(*b)),
                    ScalarValue::S32Val(x) => Val::case(2, Val::S32(*x)),
                    ScalarValue::S64Val(x) => Val::case(3, Val::S64(*x)),
                    ScalarValue::U32Val(x) => Val::case(4, Val::U32(*x)),
                    ScalarValue::U64Val(x) => Val::case(5, Val::U64(*x)),
                    ScalarValue::F32Val(bits) => Val::case(6, Val::F32(*bits)),
                    ScalarValue::F64Val(bits) => Val::case(7, Val::F64(*bits)),
                    ScalarValue::StrVal(s) => Val::case(8, Val::String(s.clone())),
                    ScalarValue::BytesVal(b) => Val::case(9, Val::Bytes(b.clone())),
                },
            ),
            ValueNode::Sequence(seq) => {
                Val::case(1, Val::List(seq.iter().map(|i| Val::U32(*i)).collect()))
            }
            ValueNode::Mapping(entries) => Val::case(
                2,
                Val::List(
                    entries
                        .iter()
                        .map(|e| Val::Record(vec![Val::String(e.key.clone()), Val::U32(e.node_index)]))
                        .collect(),
                ),
            ),
            ValueNode::Tagged(t) => Val::case(
                3,
                Val::Record(vec![
                    Val::String(t.tag.clone()),
                    match t.payload_index {
                        None => Val::unit_case(0),
                        Some(i) => Val::case(1, Val::U32(i)),
                    },
                ]),
            ),
        })
        .collect();
    Val::Record(vec![Val::List(nodes)])
}

fn from_scalar(v: Val) -> Lifted<ScalarValue> {
    let (index, p) = variant(v)?;
    Ok(match (index, p) {
        (0, None) => ScalarValue::NoneVal,
        (1, Some(Val::Bool(b))) => ScalarValue::BoolVal(b),
        (2, Some(Val::S32(x))) => ScalarValue::S32Val(x),
        (3, Some(Val::S64(x))) => ScalarValue::S64Val(x),
        (4, Some(Val::U32(x))) => ScalarValue::U32Val(x),
        (5, Some(Val::U64(x))) => ScalarValue::U64Val(x),
        (6, Some(Val::F32(bits))) => ScalarValue::f32(f32::from_bits(bits)),
        (7, Some(Val::F64(bits))) => ScalarValue::f64(f64::from_bits(bits)),
        (8, Some(Val::String(s))) => ScalarValue::StrVal(s),
        (9, Some(Val::Bytes(b))) => ScalarValue::BytesVal(b),
        _ => return Err(ShapeError),
    })
}

/// Lifts the node arena without validating it (`StructuredValue::new_validated` does that).
pub fn from_structured_nodes(v: Val) -> Lifted<Vec<ValueNode>> {
    let [nodes] = take(v)?;
    list(nodes)?
        .into_iter()
        .map(|node| {
            let (index, p) = variant(node)?;
            let p = payload(p)?;
            Ok(match index {
                0 => ValueNode::Scalar(from_scalar(p)?),
                1 => ValueNode::Sequence(list(p)?.into_iter().map(u32_of).collect::<Lifted<_>>()?),
                2 => ValueNode::Mapping(
                    list(p)?
                        .into_iter()
                        .map(|e| {
                            let [key, node_index] = take(e)?;
                            Ok(FieldEntry {
                                key: string(key)?,
                                node_index: u32_of(node_index)?,
                            })
                        })
                        .collect::<Lifted<_>>()?,
                ),
                3 => {
                    let [tag, payload_index] = take(p)?;
                    ValueNode::Tagged(TaggedEntry {
                        tag: string(tag)?,
                        payload_index: match variant(payload_index)? {
                            (0, None) => None,
                            (1, Some(i)) => Some(u32_of(i)?),
                            _ => return Err(ShapeError),
                        },
                    })
                }
                _ => return Err(ShapeError),
            })
        })
        .collect()
}

pub fn to_session_init(init: &SessionInit) -> Val {
    Val::Record(vec![
        Val::String(init.session_id.clone()),
        Val::U64(init.initial_seed),
        to_clock(init.clock),
        to_structured_value(&init.params),
    ])
}

pub fn to_static_data_pack(pack: &StaticDataPack) -> Val {
    Val::Record(vec![
        Val::String(pack.namespace.clone()),
        to_semver(pack.schema_version),
        to_digest(pack.content_digest),
        Val::unit_case(match pack.mode {
            DataLoadMode::ReplaceAll => 0,
            DataLoadMode::Overlay => 1,
        }),
        to_structured_value(&pack.payload),
    ])
}

pub fn to_domain_command(cmd: &DomainCommand) -> Val {
    Val::Record(vec![
        to_clock(cmd.clock),
        match &cmd.actor_id {
            None => Val::unit_case(0),
            Some(a) => Val::case(1, Val::String(a.clone())),
        },
        Val::String(cmd.command_kind.clone()),
        to_structured_value(&cmd.payload),
    ])
}

pub fn to_snapshot(s: &GuestStateSnapshot) -> Val {
    Val::Record(vec![
        to_semver(s.schema_version),
        Val::U64(s.tick),
        to_schedule(s.schedule),
        to_digest(s.state_digest),
        to_structured_value(&s.structured_state),
        Val::Bytes(s.auxiliary_blob.clone()),
    ])
}

pub fn from_failure(v: Val) -> Lifted<LifecycleFailure> {
    let [code, message] = take(v)?;
    Ok(LifecycleFailure {
        code: string(code)?,
        message: string(message)?,
    })
}

pub fn from_descriptor(v: Val) -> Lifted<ComponentDescriptor> {
    let [game_id, logic_version, state_schema_version] = take(v)?;
    Ok(ComponentDescriptor {
        game_id: string(game_id)?,
        logic_version: from_semver(logic_version)?,
        state_schema_version: from_semver(state_schema_version)?,
    })
}

/// Lifted structured values are validated by the caller, which knows the arena node limit.
pub type Validate<'a> = &'a dyn Fn(Vec<ValueNode>) -> Result<StructuredValue, String>;

#[derive(Debug)]
pub enum LiftError {
    Shape,
    Invalid(String),
}

impl From<ShapeError> for LiftError {
    fn from(_: ShapeError) -> Self {
        LiftError::Shape
    }
}

fn structured(v: Val, validate: Validate) -> Result<StructuredValue, LiftError> {
    validate(from_structured_nodes(v)?).map_err(LiftError::Invalid)
}

fn events(v: Val, validate: Validate) -> Result<Vec<DomainEvent>, LiftError> {
    list(v)?
        .into_iter()
        .map(|e| {
            let [event_kind, payload] = take(e)?;
            Ok(DomainEvent {
                event_kind: string(event_kind)?,
                payload: structured(payload, validate)?,
            })
        })
        .collect()
}

pub fn from_command_outcome(v: Val, validate: Validate) -> Result<CommandOutcome, LiftError> {
    let [response, evs, schedule] = take(v)?;
    Ok(CommandOutcome {
        response: structured(response, validate)?,
        events: events(evs, validate)?,
        schedule: from_schedule(schedule)?,
    })
}

pub fn from_tick_outcome(v: Val, validate: Validate) -> Result<TickOutcome, LiftError> {
    let [evs, schedule] = take(v)?;
    Ok(TickOutcome {
        events: events(evs, validate)?,
        schedule: from_schedule(schedule)?,
    })
}

pub fn from_rejection(v: Val, validate: Validate) -> Result<DomainRejection, LiftError> {
    let [code, message, details] = take(v)?;
    Ok(DomainRejection {
        code: string(code)?,
        message: string(message)?,
        details: structured(details, validate)?,
    })
}

pub fn from_snapshot(v: Val, validate: Validate) -> Result<GuestStateSnapshot, LiftError> {
    let [schema_version, tick, schedule, state_digest, structured_state, auxiliary_blob] = take(v)?;
    Ok(GuestStateSnapshot {
        schema_version: from_semver(schema_version)?,
        tick: u64_of(tick)?,
        schedule: from_schedule(schedule)?,
        state_digest: from_digest(state_digest)?,
        structured_state: structured(structured_state, validate)?,
        auxiliary_blob: bytes(auxiliary_blob)?,
    })
}
