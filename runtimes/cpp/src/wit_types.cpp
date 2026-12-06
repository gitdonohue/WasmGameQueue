#include "wit_types.hpp"

#include <bit>

namespace wgq::wit {

using abi::Ty;
using abi::Val;

namespace {

[[noreturn]] void malformed(const char* what = "malformed value") {
    throw ComponentTrapError(CanonicalTrapCode::ComponentAbiViolation, std::string("The guest returned a ") + what + ".");
}

const std::vector<Val>& fields_of(const Val& v, std::size_t count) {
    if (v.items.size() != count) malformed("value with an unexpected shape");
    return v.items;
}

const Val& payload_of(const Val& v) {
    if (!v.has_payload()) malformed("variant without a payload");
    return v.items[0];
}

Ty scalar_value() {
    return Ty::variant({Ty::of(Ty::Kind::Unit), Ty::of(Ty::Kind::Bool), Ty::of(Ty::Kind::S32), Ty::of(Ty::Kind::S64),
                        Ty::of(Ty::Kind::U32), Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::F32), Ty::of(Ty::Kind::F64),
                        Ty::of(Ty::Kind::String), Ty::list(Ty::of(Ty::Kind::U8))},
                       {"none-val", "bool-val", "s32-val", "s64-val", "u32-val", "u64-val", "f32-val", "f64-val", "str-val",
                        "bytes-val"});
}

Ty value_node() {
    return Ty::variant({
        scalar_value(),
        Ty::list(Ty::of(Ty::Kind::U32)),
        Ty::list(Ty::record({Ty::of(Ty::Kind::String), Ty::of(Ty::Kind::U32)}, {"key", "node-index"})),
        Ty::record({Ty::of(Ty::Kind::String), Ty::option(Ty::of(Ty::Kind::U32))}, {"tag", "payload-index"}),
    },
                       {"scalar", "sequence", "mapping", "tagged"});
}

Ty domain_event() { return Ty::record({Ty::of(Ty::Kind::String), structured_value()}, {"event-kind", "payload"}); }

std::uint32_t u32_of(const Val& v) { return static_cast<std::uint32_t>(v.num); }
std::uint64_t u64_of(const Val& v) { return v.num; }

const std::string& string_of(const Val& v) { return v.str; }

Val to_schedule(const EventSchedule& s) {
    return s.scheduled ? Val::case_of(1, Val::number(s.delta)) : Val::unit_case(0);
}

SemVer from_semver(const Val& v) {
    auto& f = fields_of(v, 3);
    return {u32_of(f[0]), u32_of(f[1]), u32_of(f[2])};
}

ScalarValue from_scalar(const Val& v) {
    switch (v.disc) {
    case 0: return ScalarValue::none();
    case 1: return ScalarValue::boolean(payload_of(v).num != 0);
    case 2: return ScalarValue::s32(static_cast<std::int32_t>(payload_of(v).num));
    case 3: return ScalarValue::s64(static_cast<std::int64_t>(payload_of(v).num));
    case 4: return ScalarValue::u32(static_cast<std::uint32_t>(payload_of(v).num));
    case 5: return ScalarValue::u64(payload_of(v).num);
    case 6: return ScalarValue::f32(std::bit_cast<float>(static_cast<std::uint32_t>(payload_of(v).num)));
    case 7: return ScalarValue::f64(std::bit_cast<double>(payload_of(v).num));
    case 8: return ScalarValue::string(payload_of(v).str);
    case 9: return ScalarValue::blob(payload_of(v).bytes);
    default: malformed();
    }
}

StructuredValue from_structured(const Val& v, std::uint32_t max_arena_nodes) {
    auto& f = fields_of(v, 1);
    StructuredValue out;
    for (const Val& node : f[0].items) {
        const Val& p = payload_of(node);
        switch (node.disc) {
        case 0: out.nodes.push_back(ValueNode::of_scalar(from_scalar(p))); break;
        case 1: {
            std::vector<std::uint32_t> items;
            for (const Val& item : p.items) items.push_back(u32_of(item));
            out.nodes.push_back(ValueNode::of_sequence(std::move(items)));
            break;
        }
        case 2: {
            std::vector<FieldEntry> entries;
            for (const Val& e : p.items) {
                auto& ef = fields_of(e, 2);
                entries.push_back({string_of(ef[0]), u32_of(ef[1])});
            }
            out.nodes.push_back(ValueNode::of_mapping(std::move(entries)));
            break;
        }
        case 3: {
            auto& tf = fields_of(p, 2);
            TaggedEntry entry;
            entry.tag = string_of(tf[0]);
            if (tf[1].disc == 1) entry.payload_index = u32_of(payload_of(tf[1]));
            out.nodes.push_back(ValueNode::of_tagged(std::move(entry)));
            break;
        }
        default: malformed();
        }
    }
    if (auto err = out.validate_canonical(max_arena_nodes)) {
        throw ComponentTrapError(CanonicalTrapCode::ComponentAbiViolation, *err);
    }
    return out;
}

std::vector<DomainEvent> from_events(const Val& v, std::uint32_t max_arena_nodes) {
    std::vector<DomainEvent> out;
    for (const Val& e : v.items) {
        auto& f = fields_of(e, 2);
        out.push_back({string_of(f[0]), from_structured(f[1], max_arena_nodes)});
    }
    return out;
}

} // namespace

Ty digest() {
    return Ty::record({Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::U64)},
                      {"w0", "w1", "w2", "w3"});
}
Ty semver() { return Ty::record({Ty::of(Ty::Kind::U32), Ty::of(Ty::Kind::U32), Ty::of(Ty::Kind::U32)}, {"major", "minor", "patch"}); }
Ty structured_value() { return Ty::record({Ty::list(value_node())}, {"nodes"}); }
Ty logical_clock() { return Ty::record({Ty::of(Ty::Kind::U64), Ty::of(Ty::Kind::U64)}, {"tick", "sequence"}); }
Ty event_schedule() { return Ty::variant({Ty::of(Ty::Kind::Unit), Ty::of(Ty::Kind::U64)}, {"none-scheduled", "after-ticks"}); }

Ty session_init() {
    return Ty::record({Ty::of(Ty::Kind::String), Ty::of(Ty::Kind::U64), logical_clock(), structured_value()},
                      {"session-id", "initial-seed", "clock", "params"});
}

Ty static_data_pack() {
    return Ty::record({Ty::of(Ty::Kind::String), semver(), digest(), Ty::enumeration({"replace-all", "overlay"}), structured_value()},
                      {"namespace", "schema-version", "content-digest", "mode", "payload"});
}

Ty domain_command() {
    return Ty::record({logical_clock(), Ty::option(Ty::of(Ty::Kind::String)), Ty::of(Ty::Kind::String), structured_value()},
                      {"clock", "actor-id", "command-kind", "payload"});
}

Ty command_outcome() {
    return Ty::record({structured_value(), Ty::list(domain_event()), event_schedule()}, {"response", "events", "schedule"});
}
Ty tick_outcome() { return Ty::record({Ty::list(domain_event()), event_schedule()}, {"events", "schedule"}); }

Ty domain_rejection() {
    return Ty::record({Ty::of(Ty::Kind::String), Ty::of(Ty::Kind::String), structured_value()}, {"code", "message", "details"});
}

Ty lifecycle_failure() { return Ty::record({Ty::of(Ty::Kind::String), Ty::of(Ty::Kind::String)}, {"code", "message"}); }

Ty state_snapshot() {
    return Ty::record({semver(), Ty::of(Ty::Kind::U64), event_schedule(), digest(), structured_value(), Ty::list(Ty::of(Ty::Kind::U8))},
                      {"schema-version", "tick", "schedule", "state-digest", "structured-state", "auxiliary-blob"});
}

Ty component_descriptor() {
    return Ty::record({Ty::of(Ty::Kind::String), semver(), semver()}, {"game-id", "logic-version", "state-schema-version"});
}

Val to_semver(const SemVer& v) { return Val::record({Val::number(v.major), Val::number(v.minor), Val::number(v.patch)}); }

Val to_clock(const LogicalClock& c) { return Val::record({Val::number(c.tick), Val::number(c.sequence)}); }

static Val to_digest(const Sha256Digest& d) {
    return Val::record({Val::number(d.w0), Val::number(d.w1), Val::number(d.w2), Val::number(d.w3)});
}

Val to_structured_value(const StructuredValue& v) {
    std::vector<Val> nodes;
    nodes.reserve(v.nodes.size());
    for (const ValueNode& node : v.nodes) {
        switch (node.kind) {
        case ValueNode::Kind::Scalar: {
            const ScalarValue& s = node.scalar;
            Val scalar;
            switch (s.kind) {
            case ScalarValue::Kind::None: scalar = Val::unit_case(0); break;
            case ScalarValue::Kind::Bool: scalar = Val::case_of(1, Val::boolean(s.bits != 0)); break;
            case ScalarValue::Kind::S32: scalar = Val::case_of(2, Val::number(s.bits & 0xffffffffu)); break;
            case ScalarValue::Kind::S64: scalar = Val::case_of(3, Val::number(s.bits)); break;
            case ScalarValue::Kind::U32: scalar = Val::case_of(4, Val::number(s.bits)); break;
            case ScalarValue::Kind::U64: scalar = Val::case_of(5, Val::number(s.bits)); break;
            case ScalarValue::Kind::F32: scalar = Val::case_of(6, Val::number(s.bits)); break;
            case ScalarValue::Kind::F64: scalar = Val::case_of(7, Val::number(s.bits)); break;
            case ScalarValue::Kind::Str: scalar = Val::case_of(8, Val::string(s.str)); break;
            case ScalarValue::Kind::Bytes: scalar = Val::case_of(9, Val::blob(s.bytes)); break;
            }
            nodes.push_back(Val::case_of(0, std::move(scalar)));
            break;
        }
        case ValueNode::Kind::Sequence: {
            std::vector<Val> items;
            for (std::uint32_t i : node.sequence) items.push_back(Val::number(i));
            nodes.push_back(Val::case_of(1, Val::list(std::move(items))));
            break;
        }
        case ValueNode::Kind::Mapping: {
            std::vector<Val> entries;
            for (const FieldEntry& e : node.mapping) {
                entries.push_back(Val::record({Val::string(e.key), Val::number(e.node_index)}));
            }
            nodes.push_back(Val::case_of(2, Val::list(std::move(entries))));
            break;
        }
        case ValueNode::Kind::Tagged: {
            Val payload = node.tagged.payload_index ? Val::case_of(1, Val::number(*node.tagged.payload_index))
                                                    : Val::unit_case(0);
            nodes.push_back(Val::case_of(3, Val::record({Val::string(node.tagged.tag), std::move(payload)})));
            break;
        }
        }
    }
    return Val::record({Val::list(std::move(nodes))});
}

Val to_session_init(const SessionInit& init) {
    return Val::record({Val::string(init.session_id), Val::number(init.initial_seed), to_clock(init.clock),
                        to_structured_value(init.params)});
}

Val to_static_data_pack(const StaticDataPack& pack) {
    return Val::record({Val::string(pack.ns), to_semver(pack.schema_version), to_digest(pack.content_digest),
                        Val::unit_case(pack.mode == DataLoadMode::Overlay ? 1 : 0), to_structured_value(pack.payload)});
}

Val to_domain_command(const DomainCommand& cmd) {
    Val actor = cmd.actor_id ? Val::case_of(1, Val::string(*cmd.actor_id)) : Val::unit_case(0);
    return Val::record({to_clock(cmd.clock), std::move(actor), Val::string(cmd.command_kind), to_structured_value(cmd.payload)});
}

Val to_snapshot(const GuestStateSnapshot& s) {
    return Val::record({to_semver(s.schema_version), Val::number(s.tick), to_schedule(s.schedule), to_digest(s.state_digest),
                        to_structured_value(s.structured_state), Val::blob(s.auxiliary_blob)});
}

Sha256Digest from_digest(const Val& v) {
    auto& f = fields_of(v, 4);
    return {u64_of(f[0]), u64_of(f[1]), u64_of(f[2]), u64_of(f[3])};
}

EventSchedule from_schedule(const Val& v) {
    if (v.disc == 0 && !v.has_payload()) return EventSchedule::none();
    if (v.disc == 1) return EventSchedule::after(u64_of(payload_of(v)));
    malformed();
}

LifecycleFailure from_failure(const Val& v) {
    auto& f = fields_of(v, 2);
    return {string_of(f[0]), string_of(f[1])};
}

ComponentDescriptor from_descriptor(const Val& v) {
    auto& f = fields_of(v, 3);
    return {string_of(f[0]), from_semver(f[1]), from_semver(f[2])};
}

CommandOutcome from_command_outcome(const Val& v, std::uint32_t max_arena_nodes) {
    auto& f = fields_of(v, 3);
    return {from_structured(f[0], max_arena_nodes), from_events(f[1], max_arena_nodes), from_schedule(f[2])};
}

TickOutcome from_tick_outcome(const Val& v, std::uint32_t max_arena_nodes) {
    auto& f = fields_of(v, 2);
    return {from_events(f[0], max_arena_nodes), from_schedule(f[1])};
}

DomainRejection from_rejection(const Val& v, std::uint32_t max_arena_nodes) {
    auto& f = fields_of(v, 3);
    return {string_of(f[0]), string_of(f[1]), from_structured(f[2], max_arena_nodes)};
}

GuestStateSnapshot from_snapshot(const Val& v, std::uint32_t max_arena_nodes) {
    auto& f = fields_of(v, 6);
    GuestStateSnapshot s;
    s.schema_version = from_semver(f[0]);
    s.tick = u64_of(f[1]);
    s.schedule = from_schedule(f[2]);
    s.state_digest = from_digest(f[3]);
    s.structured_state = from_structured(f[4], max_arena_nodes);
    s.auxiliary_blob = f[5].bytes;
    return s;
}

bool split_result(const Val& v, const Val*& payload) {
    if (v.disc > 1 || !v.has_payload()) malformed("result with an unexpected shape");
    payload = &v.items[0];
    return v.disc == 0;
}

} // namespace wgq::wit
