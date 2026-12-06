#include "wgq/wire.hpp"

#include <format>

#include "wgq/sha256.hpp"

namespace wgq {

namespace {

constexpr std::string_view kCommandDomainPrefix("WGQ-CMD\x01", 8);
constexpr std::string_view kResponseDomainPrefix("WGQ-RSP\x01", 8);
constexpr std::string_view kValueDomainPrefix("WGQ-VAL\x01", 8);
constexpr std::string_view kSnapshotDomainPrefix("WGQ-SNP\x01", 8);
constexpr std::string_view kTranscriptDomainPrefix("WGQ-TRN\x01", 8);

constexpr std::string_view kWgqiMagic("WGQI");
constexpr std::string_view kWgqoMagic("WGQO");
constexpr std::string_view kWgqsMagic("WGQS");

constexpr std::size_t kMaxString = 4 * 1024 * 1024;
constexpr std::size_t kMaxBlob = 64 * 1024 * 1024;

std::span<const std::uint8_t> as_bytes(std::string_view s) {
    return {reinterpret_cast<const std::uint8_t*>(s.data()), s.size()};
}

bool is_valid_utf8(std::span<const std::uint8_t> raw) {
    std::size_t i = 0;
    while (i < raw.size()) {
        std::uint8_t c = raw[i];
        std::size_t extra;
        std::uint32_t cp;
        if (c < 0x80) {
            extra = 0;
            cp = c;
        } else if ((c >> 5) == 0x6) {
            extra = 1;
            cp = c & 0x1F;
        } else if ((c >> 4) == 0xE) {
            extra = 2;
            cp = c & 0x0F;
        } else if ((c >> 3) == 0x1E) {
            extra = 3;
            cp = c & 0x07;
        } else {
            return false;
        }
        if (i + extra >= raw.size() && extra > 0) return false;
        for (std::size_t k = 1; k <= extra; ++k) {
            if ((raw[i + k] & 0xC0) != 0x80) return false;
            cp = (cp << 6) | (raw[i + k] & 0x3F);
        }
        bool overlong = (extra == 1 && cp < 0x80) || (extra == 2 && cp < 0x800) || (extra == 3 && cp < 0x10000);
        if (overlong || cp > 0x10FFFF || (cp >= 0xD800 && cp <= 0xDFFF)) return false;
        i += extra + 1;
    }
    return true;
}

} // namespace

// --- BinaryWriter ------------------------------------------------------------------------------

void BinaryWriter::write_raw(std::span<const std::uint8_t> bytes) { buf_.insert(buf_.end(), bytes.begin(), bytes.end()); }
void BinaryWriter::write_raw(std::string_view text) { write_raw(as_bytes(text)); }

void BinaryWriter::write_u16(std::uint16_t v) {
    for (int i = 0; i < 2; ++i) buf_.push_back(static_cast<std::uint8_t>(v >> (8 * i)));
}
void BinaryWriter::write_u32(std::uint32_t v) {
    for (int i = 0; i < 4; ++i) buf_.push_back(static_cast<std::uint8_t>(v >> (8 * i)));
}
void BinaryWriter::write_u64(std::uint64_t v) {
    for (int i = 0; i < 8; ++i) buf_.push_back(static_cast<std::uint8_t>(v >> (8 * i)));
}

void BinaryWriter::write_length_prefixed(std::span<const std::uint8_t> bytes) {
    write_u32(static_cast<std::uint32_t>(bytes.size()));
    write_raw(bytes);
}

void BinaryWriter::write_str(std::string_view s) { write_length_prefixed(as_bytes(s)); }

void BinaryWriter::write_optional_str(const std::optional<std::string>& s) {
    write_bool(s.has_value());
    if (s) write_str(*s);
}

void BinaryWriter::write_optional_u64(std::optional<std::uint64_t> v) {
    write_bool(v.has_value());
    if (v) write_u64(*v);
}

void BinaryWriter::write_digest(const Sha256Digest& d) { write_raw(d.to_bytes()); }

void BinaryWriter::write_optional_digest(const std::optional<Sha256Digest>& d) {
    write_bool(d.has_value());
    if (d) write_digest(*d);
}

void BinaryWriter::write_semver(const SemVer& v) {
    write_u32(v.major);
    write_u32(v.minor);
    write_u32(v.patch);
}

void BinaryWriter::write_event_schedule(const EventSchedule& s) {
    write_bool(s.scheduled);
    if (s.scheduled) write_u64(s.delta);
}

void BinaryWriter::write_execution_profile(const ExecutionProfile& p) {
    write_u32(p.max_linear_memory_pages);
    write_u32(p.max_table_elements);
    write_u32(p.max_value_arena_nodes);
    write_i32(p.max_wasm_stack_bytes);
    write_u32(p.max_zero_tick_cascades);
    write_u32(p.max_events_per_advance);
    write_optional_u64(p.fuel_per_call);
    write_bool(p.enable_simd);
}

void BinaryWriter::write_structured_value(const StructuredValue& value) {
    write_u32(static_cast<std::uint32_t>(value.nodes.size()));
    for (const ValueNode& node : value.nodes) {
        switch (node.kind) {
        case ValueNode::Kind::Scalar: {
            write_u8(0);
            const ScalarValue& s = node.scalar;
            write_u8(static_cast<std::uint8_t>(s.kind));
            switch (s.kind) {
            case ScalarValue::Kind::None: break;
            case ScalarValue::Kind::Bool: write_bool(s.bits != 0); break;
            case ScalarValue::Kind::S32: write_i32(static_cast<std::int32_t>(s.bits)); break;
            case ScalarValue::Kind::S64: write_i64(static_cast<std::int64_t>(s.bits)); break;
            case ScalarValue::Kind::U32: write_u32(static_cast<std::uint32_t>(s.bits)); break;
            case ScalarValue::Kind::U64: write_u64(s.bits); break;
            case ScalarValue::Kind::F32: write_u32(static_cast<std::uint32_t>(s.bits)); break;
            case ScalarValue::Kind::F64: write_u64(s.bits); break;
            case ScalarValue::Kind::Str: write_str(s.str); break;
            case ScalarValue::Kind::Bytes: write_length_prefixed(s.bytes); break;
            }
            break;
        }
        case ValueNode::Kind::Sequence:
            write_u8(1);
            write_u32(static_cast<std::uint32_t>(node.sequence.size()));
            for (std::uint32_t index : node.sequence) write_u32(index);
            break;
        case ValueNode::Kind::Mapping:
            write_u8(2);
            write_u32(static_cast<std::uint32_t>(node.mapping.size()));
            for (const FieldEntry& entry : node.mapping) {
                write_str(entry.key);
                write_u32(entry.node_index);
            }
            break;
        case ValueNode::Kind::Tagged:
            write_u8(3);
            write_str(node.tagged.tag);
            write_bool(node.tagged.payload_index.has_value());
            if (node.tagged.payload_index) write_u32(*node.tagged.payload_index);
            break;
        }
    }
}

void BinaryWriter::write_domain_event(const DomainEvent& ev) {
    write_str(ev.event_kind);
    write_structured_value(ev.payload);
}

void BinaryWriter::write_component_descriptor(const ComponentDescriptor& desc) {
    write_str(desc.game_id);
    write_semver(desc.logic_version);
    write_semver(desc.state_schema_version);
}

void BinaryWriter::write_guest_state_snapshot(const GuestStateSnapshot& snap) {
    write_semver(snap.schema_version);
    write_u64(snap.tick);
    write_event_schedule(snap.schedule);
    write_digest(snap.state_digest);
    write_structured_value(snap.structured_state);
    write_length_prefixed(snap.auxiliary_blob);
}

void BinaryWriter::write_command_envelope(const CommandEnvelope& env) {
    write_u64(env.sequence);
    write_u64(env.logical_tick);
    write_u8(static_cast<std::uint8_t>(command_kind_of(env.command)));

    struct Visitor {
        BinaryWriter& w;
        void operator()(const InitSessionCmd& c) {
            w.write_str(c.session_id);
            w.write_u64(c.initial_seed);
            w.write_execution_profile(c.profile);
            w.write_structured_value(c.params);
        }
        void operator()(const LoadLogicCmd& c) { w.write_digest(c.logic_digest); }
        void operator()(const LoadStaticDataCmd& c) {
            w.write_str(c.ns);
            w.write_semver(c.schema_version);
            w.write_digest(c.content_digest);
            w.write_u8(static_cast<std::uint8_t>(c.mode));
        }
        void operator()(const RemoveStaticDataCmd& c) { w.write_str(c.ns); }
        void operator()(const DomainCmd& c) {
            w.write_optional_str(c.actor_id);
            w.write_str(c.command_kind);
            w.write_structured_value(c.payload);
        }
        void operator()(const AdvanceClockCmd&) {}
        void operator()(const UpgradeLogicCmd& c) {
            w.write_digest(c.target_logic_digest);
            w.write_structured_value(c.migration_params);
        }
        void operator()(const CreateSnapshotCmd&) {}
        void operator()(const RestoreSnapshotCmd& c) { w.write_digest(c.snapshot_digest); }
        void operator()(const AssertStateHashCmd& c) { w.write_digest(c.expected_state_digest); }
    };
    std::visit(Visitor{*this}, env.command);
}

void BinaryWriter::write_response_body_without_transcript(const ResponseEnvelope& r) {
    write_u64(r.sequence);
    write_u64(r.logical_tick);
    write_u32(static_cast<std::uint32_t>(r.scheduled_steps.size()));
    for (const ScheduledEventStep& step : r.scheduled_steps) {
        write_u64(step.tick);
        write_u32(static_cast<std::uint32_t>(step.events.size()));
        for (const DomainEvent& ev : step.events) write_domain_event(ev);
    }

    write_u8(static_cast<std::uint8_t>(r.status));
    write_u8(static_cast<std::uint8_t>(r.payload.index() + 1));

    struct Visitor {
        BinaryWriter& w;
        void operator()(const ControlAckPayload& p) {
            w.write_u8(static_cast<std::uint8_t>(p.acknowledged_command));
            w.write_bool(p.component.has_value());
            if (p.component) w.write_component_descriptor(*p.component);
            w.write_optional_digest(p.snapshot_digest);
        }
        void operator()(const DomainAppliedPayload& p) {
            w.write_structured_value(p.response);
            w.write_u32(static_cast<std::uint32_t>(p.events.size()));
            for (const DomainEvent& ev : p.events) w.write_domain_event(ev);
        }
        void operator()(const DomainRejectedPayload& p) {
            w.write_str(p.rejection.code);
            w.write_str(p.rejection.message);
            w.write_structured_value(p.rejection.details);
        }
        void operator()(const LifecycleFaultPayload& p) {
            w.write_str(p.failure.code);
            w.write_str(p.failure.message);
            w.write_u64(p.fault_tick);
        }
        void operator()(const TrapFaultPayload& p) {
            w.write_u8(static_cast<std::uint8_t>(p.trap_code));
            w.write_u64(p.fault_tick);
        }
    };
    std::visit(Visitor{*this}, r.payload);

    write_optional_u64(r.next_event_tick);
    write_optional_digest(r.post_state_digest);
}

void BinaryWriter::write_snapshot_body_without_outer_digest(const SnapshotEnvelope& s) {
    write_str(s.session_id);
    write_u64(s.sequence);
    write_u64(s.logical_tick);
    write_optional_u64(s.next_event_tick);
    write_execution_profile(s.execution_profile);
    write_digest(s.rolling_transcript_digest);
    write_digest(s.logic_digest);
    write_semver(s.logic_version);
    write_u32(static_cast<std::uint32_t>(s.static_data_manifest.size()));
    for (const StaticDataBindingEntry& entry : s.static_data_manifest) {
        write_str(entry.ns);
        write_semver(entry.schema_version);
        write_u8(static_cast<std::uint8_t>(entry.mode));
        write_digest(entry.content_digest);
    }
    write_guest_state_snapshot(s.guest_snapshot);
}

// --- BinaryReader ------------------------------------------------------------------------------

std::span<const std::uint8_t> BinaryReader::read_raw(std::size_t count) {
    if (data_.size() < count) {
        throw WireFormatError(
            std::format("Unexpected end of stream reading {} bytes (remaining {}).", count, data_.size()));
    }
    auto head = data_.first(count);
    data_ = data_.subspan(count);
    return head;
}

bool BinaryReader::read_bool() {
    std::uint8_t b = read_u8();
    if (b > 1) throw WireFormatError(std::format("Invalid boolean byte 0x{:02X}.", b));
    return b == 1;
}

std::uint16_t BinaryReader::read_u16() {
    auto raw = read_raw(2);
    return static_cast<std::uint16_t>(raw[0] | (raw[1] << 8));
}

std::uint32_t BinaryReader::read_u32() {
    auto raw = read_raw(4);
    std::uint32_t v = 0;
    for (int i = 3; i >= 0; --i) v = (v << 8) | raw[i];
    return v;
}

std::uint64_t BinaryReader::read_u64() {
    auto raw = read_raw(8);
    std::uint64_t v = 0;
    for (int i = 7; i >= 0; --i) v = (v << 8) | raw[i];
    return v;
}

std::vector<std::uint8_t> BinaryReader::read_length_prefixed(std::size_t max_bytes) {
    std::size_t len = read_u32();
    if (len > max_bytes) throw WireFormatError(std::format("Byte slice length {} exceeds limit {}.", len, max_bytes));
    auto raw = read_raw(len);
    return {raw.begin(), raw.end()};
}

std::string BinaryReader::read_string(std::size_t max_bytes) {
    std::size_t len = read_u32();
    if (len > max_bytes) throw WireFormatError(std::format("String byte length {} exceeds limit {}.", len, max_bytes));
    auto raw = read_raw(len);
    if (!is_valid_utf8(raw)) throw WireFormatError("Invalid UTF-8 string bytes.");
    return {reinterpret_cast<const char*>(raw.data()), raw.size()};
}

std::optional<std::string> BinaryReader::read_optional_string() {
    if (read_bool()) return read_string(kMaxString);
    return std::nullopt;
}

std::optional<std::uint64_t> BinaryReader::read_optional_u64() {
    if (read_bool()) return read_u64();
    return std::nullopt;
}

Sha256Digest BinaryReader::read_digest() { return Sha256Digest::from_bytes(read_raw(Sha256Digest::kByteLength)); }

std::optional<Sha256Digest> BinaryReader::read_optional_digest() {
    if (read_bool()) return read_digest();
    return std::nullopt;
}

SemVer BinaryReader::read_semver() {
    SemVer v;
    v.major = read_u32();
    v.minor = read_u32();
    v.patch = read_u32();
    return v;
}

EventSchedule BinaryReader::read_event_schedule() {
    if (read_bool()) return EventSchedule::after(read_u64());
    return EventSchedule::none();
}

ExecutionProfile BinaryReader::read_execution_profile() {
    ExecutionProfile p;
    p.max_linear_memory_pages = read_u32();
    p.max_table_elements = read_u32();
    p.max_value_arena_nodes = read_u32();
    p.max_wasm_stack_bytes = read_i32();
    p.max_zero_tick_cascades = read_u32();
    p.max_events_per_advance = read_u32();
    p.fuel_per_call = read_optional_u64();
    p.enable_simd = read_bool();
    return p;
}

ScalarValue BinaryReader::read_scalar() {
    switch (read_u8()) {
    case 0: return ScalarValue::none();
    case 1: return ScalarValue::boolean(read_bool());
    case 2: return ScalarValue::s32(read_i32());
    case 3: return ScalarValue::s64(read_i64());
    case 4: return ScalarValue::u32(read_u32());
    case 5: return ScalarValue::u64(read_u64());
    case 6: {
        ScalarValue v;
        v.kind = ScalarValue::Kind::F32;
        std::uint32_t bits = read_u32();
        v.bits = canonicalize_f32_bits(std::bit_cast<float>(bits));
        return v;
    }
    case 7: {
        ScalarValue v;
        v.kind = ScalarValue::Kind::F64;
        std::uint64_t bits = read_u64();
        v.bits = canonicalize_f64_bits(std::bit_cast<double>(bits));
        return v;
    }
    case 8: return ScalarValue::string(read_string(kMaxString));
    case 9: return ScalarValue::blob(read_length_prefixed(kMaxBlob));
    default: throw WireFormatError("Unknown ScalarKind.");
    }
}

StructuredValue BinaryReader::read_structured_value(std::uint32_t max_arena_nodes) {
    std::uint32_t count = read_u32();
    if (count > max_arena_nodes) {
        throw WireFormatError(std::format("StructuredValue node count {} exceeds limit {}.", count, max_arena_nodes));
    }
    StructuredValue value;
    value.nodes.reserve(count);
    for (std::uint32_t i = 0; i < count; ++i) {
        switch (read_u8()) {
        case 0: value.nodes.push_back(ValueNode::of_scalar(read_scalar())); break;
        case 1: {
            std::uint32_t len = read_u32();
            if (len > max_arena_nodes) throw WireFormatError(std::format("Sequence length {} exceeds {}.", len, max_arena_nodes));
            std::vector<std::uint32_t> items;
            items.reserve(len);
            for (std::uint32_t k = 0; k < len; ++k) items.push_back(read_u32());
            value.nodes.push_back(ValueNode::of_sequence(std::move(items)));
            break;
        }
        case 2: {
            std::uint32_t len = read_u32();
            if (len > max_arena_nodes) throw WireFormatError(std::format("Mapping length {} exceeds {}.", len, max_arena_nodes));
            std::vector<FieldEntry> entries;
            entries.reserve(len);
            for (std::uint32_t k = 0; k < len; ++k) {
                FieldEntry entry;
                entry.key = read_string(kMaxString);
                entry.node_index = read_u32();
                entries.push_back(std::move(entry));
            }
            value.nodes.push_back(ValueNode::of_mapping(std::move(entries)));
            break;
        }
        case 3: {
            TaggedEntry entry;
            entry.tag = read_string(kMaxString);
            if (read_bool()) entry.payload_index = read_u32();
            value.nodes.push_back(ValueNode::of_tagged(std::move(entry)));
            break;
        }
        default: throw WireFormatError("Unknown ValueNodeKind.");
        }
    }
    if (auto err = value.validate_canonical(max_arena_nodes)) {
        throw WireFormatError("Non-canonical StructuredValue: " + *err);
    }
    return value;
}

DomainEvent BinaryReader::read_domain_event(std::uint32_t max_arena_nodes) {
    DomainEvent ev;
    ev.event_kind = read_string(kMaxString);
    ev.payload = read_structured_value(max_arena_nodes);
    return ev;
}

ComponentDescriptor BinaryReader::read_component_descriptor() {
    ComponentDescriptor d;
    d.game_id = read_string(kMaxString);
    d.logic_version = read_semver();
    d.state_schema_version = read_semver();
    return d;
}

GuestStateSnapshot BinaryReader::read_guest_state_snapshot(std::uint32_t max_arena_nodes) {
    GuestStateSnapshot s;
    s.schema_version = read_semver();
    s.tick = read_u64();
    s.schedule = read_event_schedule();
    s.state_digest = read_digest();
    s.structured_state = read_structured_value(max_arena_nodes);
    s.auxiliary_blob = read_length_prefixed(kMaxBlob);
    return s;
}

CommandEnvelope BinaryReader::read_command_envelope(std::uint32_t max_arena_nodes) {
    CommandEnvelope env;
    env.sequence = read_u64();
    env.logical_tick = read_u64();
    std::uint8_t kind = read_u8();

    switch (static_cast<QueueCommandKind>(kind)) {
    case QueueCommandKind::InitSession: {
        InitSessionCmd c;
        c.session_id = read_string(kMaxString);
        c.initial_seed = read_u64();
        c.profile = read_execution_profile();
        c.params = read_structured_value(c.profile.max_value_arena_nodes);
        env.command = std::move(c);
        break;
    }
    case QueueCommandKind::LoadLogic: env.command = LoadLogicCmd{read_digest()}; break;
    case QueueCommandKind::LoadStaticData: {
        LoadStaticDataCmd c;
        c.ns = read_string(kMaxString);
        c.schema_version = read_semver();
        c.content_digest = read_digest();
        std::uint8_t mode = read_u8();
        if (mode > 1) throw WireFormatError(std::format("Invalid DataLoadMode byte {}.", mode));
        c.mode = static_cast<DataLoadMode>(mode);
        env.command = std::move(c);
        break;
    }
    case QueueCommandKind::RemoveStaticData: env.command = RemoveStaticDataCmd{read_string(kMaxString)}; break;
    case QueueCommandKind::DomainCommand: {
        DomainCmd c;
        c.actor_id = read_optional_string();
        c.command_kind = read_string(kMaxString);
        c.payload = read_structured_value(max_arena_nodes);
        env.command = std::move(c);
        break;
    }
    case QueueCommandKind::AdvanceClock: env.command = AdvanceClockCmd{}; break;
    case QueueCommandKind::UpgradeLogic: {
        UpgradeLogicCmd c;
        c.target_logic_digest = read_digest();
        c.migration_params = read_structured_value(max_arena_nodes);
        env.command = std::move(c);
        break;
    }
    case QueueCommandKind::CreateSnapshot: env.command = CreateSnapshotCmd{}; break;
    case QueueCommandKind::RestoreSnapshot: env.command = RestoreSnapshotCmd{read_digest()}; break;
    case QueueCommandKind::AssertStateHash: env.command = AssertStateHashCmd{read_digest()}; break;
    default: throw WireFormatError(std::format("Unknown QueueCommandKind {}.", kind));
    }
    return env;
}

ResponseEnvelope BinaryReader::read_response_envelope(std::uint32_t max_arena_nodes) {
    ResponseEnvelope r;
    r.sequence = read_u64();
    r.logical_tick = read_u64();
    std::uint32_t step_count = read_u32();
    for (std::uint32_t i = 0; i < step_count; ++i) {
        ScheduledEventStep step;
        step.tick = read_u64();
        std::uint32_t ev_count = read_u32();
        for (std::uint32_t k = 0; k < ev_count; ++k) step.events.push_back(read_domain_event(max_arena_nodes));
        r.scheduled_steps.push_back(std::move(step));
    }

    std::uint8_t status = read_u8();
    if (status < 1 || status > 4) throw WireFormatError(std::format("Unknown OutcomeStatus {}.", status));
    r.status = static_cast<OutcomeStatus>(status);

    switch (std::uint8_t payload_kind = read_u8()) {
    case 1: {
        ControlAckPayload p;
        std::uint8_t ack = read_u8();
        if (ack < 1 || ack > 10) throw WireFormatError(std::format("Unknown QueueCommandKind {}.", ack));
        p.acknowledged_command = static_cast<QueueCommandKind>(ack);
        if (read_bool()) p.component = read_component_descriptor();
        p.snapshot_digest = read_optional_digest();
        r.payload = std::move(p);
        break;
    }
    case 2: {
        DomainAppliedPayload p;
        p.response = read_structured_value(max_arena_nodes);
        std::uint32_t ev_count = read_u32();
        for (std::uint32_t k = 0; k < ev_count; ++k) p.events.push_back(read_domain_event(max_arena_nodes));
        r.payload = std::move(p);
        break;
    }
    case 3: {
        DomainRejectedPayload p;
        p.rejection.code = read_string(kMaxString);
        p.rejection.message = read_string(kMaxString);
        p.rejection.details = read_structured_value(max_arena_nodes);
        r.payload = std::move(p);
        break;
    }
    case 4: {
        LifecycleFaultPayload p;
        p.failure.code = read_string(kMaxString);
        p.failure.message = read_string(kMaxString);
        p.fault_tick = read_u64();
        r.payload = std::move(p);
        break;
    }
    case 5: {
        TrapFaultPayload p;
        p.trap_code = static_cast<CanonicalTrapCode>(read_u8());
        p.fault_tick = read_u64();
        r.payload = std::move(p);
        break;
    }
    default: throw WireFormatError(std::format("Unknown ResponsePayloadKind {}.", payload_kind));
    }

    r.next_event_tick = read_optional_u64();
    r.post_state_digest = read_optional_digest();
    r.rolling_transcript_digest = read_digest();
    return r;
}

// --- CanonicalHasher ---------------------------------------------------------------------------

Sha256Digest CanonicalHasher::hash_wasm_bytes(std::span<const std::uint8_t> wasm_bytes) {
    return Sha256Digest::compute(wasm_bytes);
}

Sha256Digest CanonicalHasher::hash_structured_value(const StructuredValue& value) {
    BinaryWriter w;
    w.write_raw(kValueDomainPrefix);
    w.write_structured_value(value);
    return Sha256Digest::compute(w.bytes());
}

Sha256Digest CanonicalHasher::hash_command(const CommandEnvelope& command) {
    BinaryWriter w;
    w.write_raw(kCommandDomainPrefix);
    w.write_command_envelope(command);
    return Sha256Digest::compute(w.bytes());
}

Sha256Digest CanonicalHasher::hash_response_body(const ResponseEnvelope& response) {
    BinaryWriter w;
    w.write_raw(kResponseDomainPrefix);
    w.write_response_body_without_transcript(response);
    return Sha256Digest::compute(w.bytes());
}

Sha256Digest CanonicalHasher::advance_transcript_digest(const Sha256Digest& previous, const Sha256Digest& command_digest,
                                                        const Sha256Digest& response_body_digest) {
    BinaryWriter w;
    w.write_raw(kTranscriptDomainPrefix);
    w.write_digest(previous);
    w.write_digest(command_digest);
    w.write_digest(response_body_digest);
    return Sha256Digest::compute(w.bytes());
}

Sha256Digest CanonicalHasher::compute_snapshot_digest(const SnapshotEnvelope& snapshot) {
    BinaryWriter w;
    w.write_raw(kSnapshotDomainPrefix);
    w.write_snapshot_body_without_outer_digest(snapshot);
    return Sha256Digest::compute(w.bytes());
}

// --- WireCodec ---------------------------------------------------------------------------------

namespace {

void verify_header(BinaryReader& reader, std::string_view expected_magic) {
    auto magic = reader.read_raw(4);
    if (std::string_view(reinterpret_cast<const char*>(magic.data()), 4) != expected_magic) {
        throw WireFormatError(std::format("Invalid {} magic header.", expected_magic));
    }
    std::uint16_t version = reader.read_u16();
    if (version != kSpecVersion) {
        throw WireFormatError(
            std::format("Unsupported {} spec version {} (expected {}).", expected_magic, version, kSpecVersion));
    }
}

} // namespace

std::vector<std::uint8_t> WireCodec::encode_command_queue(std::span<const CommandEnvelope> commands,
                                                          std::span<const BundledArtifact> bundled_artifacts) {
    BinaryWriter w;
    w.write_raw(kWgqiMagic);
    w.write_u16(kSpecVersion);

    w.write_u32(static_cast<std::uint32_t>(bundled_artifacts.size()));
    for (const BundledArtifact& artifact : bundled_artifacts) {
        w.write_u8(static_cast<std::uint8_t>(artifact.kind));
        w.write_digest(artifact.digest);
        w.write_length_prefixed(artifact.payload_bytes);
    }

    w.write_u32(static_cast<std::uint32_t>(commands.size()));
    for (const CommandEnvelope& cmd : commands) {
        BinaryWriter frame;
        frame.write_command_envelope(cmd);
        w.write_length_prefixed(frame.bytes());
    }
    return w.take();
}

DecodedCommandQueue WireCodec::decode_command_queue(std::span<const std::uint8_t> data, std::uint32_t max_arena_nodes) {
    BinaryReader reader(data);
    verify_header(reader, kWgqiMagic);

    DecodedCommandQueue out;
    std::uint32_t artifact_count = reader.read_u32();
    for (std::uint32_t i = 0; i < artifact_count; ++i) {
        BundledArtifact artifact;
        std::uint8_t kind = reader.read_u8();
        if (kind < 1 || kind > 3) throw WireFormatError(std::format("Unknown BundledArtifactKind {}.", kind));
        artifact.kind = static_cast<BundledArtifactKind>(kind);
        artifact.digest = reader.read_digest();
        artifact.payload_bytes = reader.read_length_prefixed(kMaxBlob);
        out.bundled_artifacts.push_back(std::move(artifact));
    }

    std::uint32_t command_count = reader.read_u32();
    std::uint32_t active_max_nodes = max_arena_nodes;
    for (std::uint32_t i = 0; i < command_count; ++i) {
        std::vector<std::uint8_t> frame_bytes = reader.read_length_prefixed(kMaxBlob);
        BinaryReader frame(frame_bytes);
        CommandEnvelope env = frame.read_command_envelope(active_max_nodes);
        if (frame.remaining() != 0) {
            throw WireFormatError(std::format("Trailing {} bytes in WGQI command frame {}.", frame.remaining(), i));
        }
        if (auto* init = std::get_if<InitSessionCmd>(&env.command)) {
            active_max_nodes = init->profile.max_value_arena_nodes;
        }
        out.commands.push_back(std::move(env));
    }

    if (reader.remaining() != 0) {
        throw WireFormatError(std::format("Trailing {} bytes after WGQI stream.", reader.remaining()));
    }
    return out;
}

std::vector<std::uint8_t> WireCodec::encode_response_queue(std::span<const ResponseEnvelope> responses) {
    BinaryWriter w;
    w.write_raw(kWgqoMagic);
    w.write_u16(kSpecVersion);
    w.write_u32(static_cast<std::uint32_t>(responses.size()));
    for (const ResponseEnvelope& resp : responses) {
        BinaryWriter frame;
        frame.write_response_body_without_transcript(resp);
        frame.write_digest(resp.rolling_transcript_digest);
        w.write_length_prefixed(frame.bytes());
    }
    return w.take();
}

std::vector<ResponseEnvelope> WireCodec::decode_response_queue(std::span<const std::uint8_t> data,
                                                               std::uint32_t max_arena_nodes) {
    BinaryReader reader(data);
    verify_header(reader, kWgqoMagic);
    std::uint32_t count = reader.read_u32();
    std::vector<ResponseEnvelope> responses;
    for (std::uint32_t i = 0; i < count; ++i) {
        std::vector<std::uint8_t> frame_bytes = reader.read_length_prefixed(kMaxBlob);
        BinaryReader frame(frame_bytes);
        responses.push_back(frame.read_response_envelope(max_arena_nodes));
        if (frame.remaining() != 0) {
            throw WireFormatError(std::format("Trailing {} bytes in WGQO response frame {}.", frame.remaining(), i));
        }
    }
    if (reader.remaining() != 0) {
        throw WireFormatError(std::format("Trailing {} bytes after WGQO stream.", reader.remaining()));
    }
    return responses;
}

std::vector<std::uint8_t> WireCodec::encode_snapshot(const SnapshotEnvelope& snapshot) {
    BinaryWriter w;
    w.write_raw(kWgqsMagic);
    w.write_u16(kSpecVersion);
    w.write_snapshot_body_without_outer_digest(snapshot);
    w.write_digest(snapshot.snapshot_digest);
    return w.take();
}

SnapshotEnvelope WireCodec::decode_snapshot(std::span<const std::uint8_t> data) {
    BinaryReader reader(data);
    verify_header(reader, kWgqsMagic);

    SnapshotEnvelope s;
    s.session_id = reader.read_string();
    s.sequence = reader.read_u64();
    s.logical_tick = reader.read_u64();
    s.next_event_tick = reader.read_optional_u64();
    s.execution_profile = reader.read_execution_profile();
    s.rolling_transcript_digest = reader.read_digest();
    s.logic_digest = reader.read_digest();
    s.logic_version = reader.read_semver();

    std::uint32_t manifest_count = reader.read_u32();
    for (std::uint32_t i = 0; i < manifest_count; ++i) {
        StaticDataBindingEntry entry;
        entry.ns = reader.read_string();
        entry.schema_version = reader.read_semver();
        std::uint8_t mode = reader.read_u8();
        if (mode > 1) throw WireFormatError(std::format("Invalid DataLoadMode byte {}.", mode));
        entry.mode = static_cast<DataLoadMode>(mode);
        entry.content_digest = reader.read_digest();
        s.static_data_manifest.push_back(std::move(entry));
    }

    s.guest_snapshot = reader.read_guest_state_snapshot(s.execution_profile.max_value_arena_nodes);
    s.snapshot_digest = reader.read_digest();

    if (reader.remaining() != 0) {
        throw WireFormatError(std::format("Trailing {} bytes after WGQS snapshot.", reader.remaining()));
    }

    Sha256Digest expected = CanonicalHasher::compute_snapshot_digest(s);
    if (s.snapshot_digest != expected) {
        throw WireFormatError(std::format("Snapshot integrity check failed: expected {}, found {}.", expected.to_hex(),
                                          s.snapshot_digest.to_hex()));
    }
    return s;
}

std::vector<std::uint8_t> WireCodec::encode_structured_value_payload(const StructuredValue& value) {
    BinaryWriter w;
    w.write_structured_value(value);
    return w.take();
}

StructuredValue WireCodec::decode_structured_value_payload(std::span<const std::uint8_t> bytes,
                                                           std::uint32_t max_arena_nodes) {
    BinaryReader reader(bytes);
    StructuredValue value = reader.read_structured_value(max_arena_nodes);
    if (reader.remaining() != 0) {
        throw WireFormatError(std::format("Trailing {} bytes after StructuredValue payload.", reader.remaining()));
    }
    return value;
}

} // namespace wgq
