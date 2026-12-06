#pragma once

#include <array>
#include <compare>
#include <cstdint>
#include <optional>
#include <span>
#include <stdexcept>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

namespace wgq {

constexpr std::size_t kWasmPageSizeBytes = 65'536;

// ---------------------------------------------------------------------------------------------
// Primitives (wit/game-queue.wit `types`)
// ---------------------------------------------------------------------------------------------

// A SHA-256 digest stored as four little-endian 64-bit words (WIT `record sha256-digest`).
struct Sha256Digest {
    std::uint64_t w0 = 0, w1 = 0, w2 = 0, w3 = 0;

    static constexpr std::size_t kByteLength = 32;

    static Sha256Digest from_bytes(std::span<const std::uint8_t> bytes); // throws std::invalid_argument
    static Sha256Digest compute(std::span<const std::uint8_t> data);
    static Sha256Digest parse_hex(std::string_view hex); // throws std::invalid_argument

    std::array<std::uint8_t, 32> to_bytes() const;
    std::string to_hex() const;
    std::string short_hex(std::size_t length) const { return to_hex().substr(0, length); }

    bool operator==(const Sha256Digest&) const = default;
    bool operator<(const Sha256Digest& other) const { return to_bytes() < other.to_bytes(); }
};

struct SemVer {
    std::uint32_t major = 0, minor = 0, patch = 0;

    static SemVer parse(std::string_view text); // throws std::invalid_argument
    std::string to_string() const;
    auto operator<=>(const SemVer&) const = default;
};

struct LogicalClock {
    std::uint64_t tick = 0;
    std::uint64_t sequence = 0;
    bool operator==(const LogicalClock&) const = default;
};

// `variant event-schedule { none-scheduled, after-ticks(u64) }`.
struct EventSchedule {
    bool scheduled = false;
    std::uint64_t delta = 0;

    static EventSchedule none() { return {}; }
    static EventSchedule after(std::uint64_t delta) { return {true, delta}; }

    // Resolves the absolute tick of the next event. Returns false when `current_tick + delta` overflows.
    bool try_resolve_target_tick(std::uint64_t current_tick, std::optional<std::uint64_t>& out) const;
    bool operator==(const EventSchedule&) const = default;
};

enum class DataLoadMode : std::uint8_t { ReplaceAll = 0, Overlay = 1 };

std::string_view to_string(DataLoadMode mode);
DataLoadMode parse_data_load_mode(std::string_view text); // throws std::invalid_argument

struct ExecutionProfile {
    std::uint32_t max_linear_memory_pages = 1024;
    std::uint32_t max_table_elements = 16'384;
    std::uint32_t max_value_arena_nodes = 65'536;
    std::int32_t max_wasm_stack_bytes = 512 * 1024;
    std::uint32_t max_zero_tick_cascades = 64;
    std::uint32_t max_events_per_advance = 10'000;
    std::optional<std::uint64_t> fuel_per_call = 10'000'000;
    bool enable_simd = true;

    bool operator==(const ExecutionProfile&) const = default;
};

// ---------------------------------------------------------------------------------------------
// Structured values: a flat, forward-indexed node arena (root at nodes[0])
// ---------------------------------------------------------------------------------------------

constexpr std::uint32_t kCanonicalQuietNanF32Bits = 0x7fc00000u;
constexpr std::uint64_t kCanonicalQuietNanF64Bits = 0x7ff8000000000000ull;

std::uint32_t canonicalize_f32_bits(float value);
std::uint64_t canonicalize_f64_bits(double value);

struct ScalarValue {
    enum class Kind : std::uint8_t { None, Bool, S32, S64, U32, U64, F32, F64, Str, Bytes };

    Kind kind = Kind::None;
    // Payload of every numeric kind (floats as IEEE-754 bits, canonicalized for NaN) and of Bool.
    std::uint64_t bits = 0;
    std::string str;
    std::vector<std::uint8_t> bytes;

    static ScalarValue none() { return {}; }
    static ScalarValue boolean(bool v) { return {Kind::Bool, v ? 1u : 0u, {}, {}}; }
    static ScalarValue s32(std::int32_t v) { return {Kind::S32, static_cast<std::uint64_t>(static_cast<std::int64_t>(v)), {}, {}}; }
    static ScalarValue s64(std::int64_t v) { return {Kind::S64, static_cast<std::uint64_t>(v), {}, {}}; }
    static ScalarValue u32(std::uint32_t v) { return {Kind::U32, v, {}, {}}; }
    static ScalarValue u64(std::uint64_t v) { return {Kind::U64, v, {}, {}}; }
    static ScalarValue f32(float v) { return {Kind::F32, canonicalize_f32_bits(v), {}, {}}; }
    static ScalarValue f64(double v) { return {Kind::F64, canonicalize_f64_bits(v), {}, {}}; }
    static ScalarValue string(std::string v) { return {Kind::Str, 0, std::move(v), {}}; }
    static ScalarValue blob(std::vector<std::uint8_t> v) { return {Kind::Bytes, 0, {}, std::move(v)}; }

    bool operator==(const ScalarValue&) const = default;
};

struct FieldEntry {
    std::string key;
    std::uint32_t node_index = 0;
    bool operator==(const FieldEntry&) const = default;
};

struct TaggedEntry {
    std::string tag;
    std::optional<std::uint32_t> payload_index;
    bool operator==(const TaggedEntry&) const = default;
};

struct ValueNode {
    enum class Kind : std::uint8_t { Scalar, Sequence, Mapping, Tagged };

    Kind kind = Kind::Scalar;
    ScalarValue scalar;
    std::vector<std::uint32_t> sequence;
    std::vector<FieldEntry> mapping;
    TaggedEntry tagged;

    static ValueNode of_scalar(ScalarValue v) {
        ValueNode n;
        n.scalar = std::move(v);
        return n;
    }
    static ValueNode of_sequence(std::vector<std::uint32_t> items) {
        ValueNode n;
        n.kind = Kind::Sequence;
        n.sequence = std::move(items);
        return n;
    }
    static ValueNode of_mapping(std::vector<FieldEntry> entries) {
        ValueNode n;
        n.kind = Kind::Mapping;
        n.mapping = std::move(entries);
        return n;
    }
    static ValueNode of_tagged(TaggedEntry entry) {
        ValueNode n;
        n.kind = Kind::Tagged;
        n.tagged = std::move(entry);
        return n;
    }

    bool operator==(const ValueNode&) const = default;
};

class StructuredValue {
public:
    std::vector<ValueNode> nodes;

    static StructuredValue empty() { return {}; }
    static StructuredValue from_scalar(ScalarValue scalar);

    bool is_empty() const { return nodes.empty(); }

    // Checks the canonical invariants of docs/architecture.md 4.2 (node cap, forward order, every
    // non-root node referenced exactly once, strictly sorted unique map keys). Returns an error message.
    std::optional<std::string> validate_canonical(std::uint32_t max_arena_nodes) const;

    // Arena readers (the root is node 0). Missing or mistyped values read as absent.
    std::optional<std::uint32_t> get_field(std::uint32_t map_index, std::string_view key) const;
    std::optional<std::string_view> str_at(std::uint32_t index) const;
    std::optional<bool> bool_at(std::uint32_t index) const;
    std::optional<std::int32_t> s32_at(std::uint32_t index) const;
    std::optional<std::int64_t> s64_at(std::uint32_t index) const;
    std::optional<std::uint32_t> u32_at(std::uint32_t index) const;
    std::optional<std::uint64_t> u64_at(std::uint32_t index) const;
    std::optional<double> f64_at(std::uint32_t index) const;
    const std::vector<std::uint32_t>* seq_at(std::uint32_t index) const;

    std::optional<std::string_view> get_str(std::uint32_t map_index, std::string_view key) const;
    std::optional<bool> get_bool(std::uint32_t map_index, std::string_view key) const;
    std::optional<std::int32_t> get_s32(std::uint32_t map_index, std::string_view key) const;
    std::optional<std::uint32_t> get_u32(std::uint32_t map_index, std::string_view key) const;
    std::optional<std::uint64_t> get_u64(std::uint32_t map_index, std::string_view key) const;
    std::optional<double> get_f64(std::uint32_t map_index, std::string_view key) const;

    bool operator==(const StructuredValue&) const = default;
};

// Builder for canonical structured values; mapping keys are sorted in UTF-8 byte order on build().
class ValueTree {
public:
    static ValueTree none() { return scalar(ScalarValue::none()); }
    static ValueTree boolean(bool v) { return scalar(ScalarValue::boolean(v)); }
    static ValueTree s32(std::int32_t v) { return scalar(ScalarValue::s32(v)); }
    static ValueTree s64(std::int64_t v) { return scalar(ScalarValue::s64(v)); }
    static ValueTree u32(std::uint32_t v) { return scalar(ScalarValue::u32(v)); }
    static ValueTree u64(std::uint64_t v) { return scalar(ScalarValue::u64(v)); }
    static ValueTree f32(float v) { return scalar(ScalarValue::f32(v)); }
    static ValueTree f64(double v) { return scalar(ScalarValue::f64(v)); }
    static ValueTree string(std::string v) { return scalar(ScalarValue::string(std::move(v))); }
    static ValueTree blob(std::vector<std::uint8_t> v) { return scalar(ScalarValue::blob(std::move(v))); }
    static ValueTree scalar(ScalarValue v);
    static ValueTree sequence(std::vector<ValueTree> items);
    static ValueTree mapping(std::vector<std::pair<std::string, ValueTree>> entries);
    static ValueTree tagged(std::string tag, std::optional<ValueTree> payload = std::nullopt);

    StructuredValue build() const;

    // True for a mapping without entries (generated model codecs send such payloads as the empty value).
    bool is_empty_mapping() const { return kind_ == ValueNode::Kind::Mapping && children_.empty(); }

private:
    std::uint32_t emit(std::vector<ValueNode>& out) const;

    ValueNode::Kind kind_ = ValueNode::Kind::Scalar;
    ScalarValue scalar_;
    std::vector<ValueTree> children_;
    std::vector<std::string> keys_;
    std::string tag_;
    bool has_payload_ = false;
};

// ---------------------------------------------------------------------------------------------
// Guest contracts (WIT records)
// ---------------------------------------------------------------------------------------------

struct SessionInit {
    std::string session_id;
    std::uint64_t initial_seed = 0;
    LogicalClock clock;
    StructuredValue params;
    bool operator==(const SessionInit&) const = default;
};

struct StaticDataPack {
    std::string ns; // WIT `namespace`
    SemVer schema_version;
    Sha256Digest content_digest;
    DataLoadMode mode = DataLoadMode::ReplaceAll;
    StructuredValue payload;
    bool operator==(const StaticDataPack&) const = default;
};

struct DomainCommand {
    LogicalClock clock;
    std::optional<std::string> actor_id;
    std::string command_kind;
    StructuredValue payload;
    bool operator==(const DomainCommand&) const = default;
};

struct DomainEvent {
    std::string event_kind;
    StructuredValue payload;
    bool operator==(const DomainEvent&) const = default;
};

struct CommandOutcome {
    StructuredValue response;
    std::vector<DomainEvent> events;
    EventSchedule schedule;
    bool operator==(const CommandOutcome&) const = default;
};

struct TickOutcome {
    std::vector<DomainEvent> events;
    EventSchedule schedule;
    bool operator==(const TickOutcome&) const = default;
};

struct DomainRejection {
    std::string code;
    std::string message;
    StructuredValue details;
    bool operator==(const DomainRejection&) const = default;
};

struct LifecycleFailure {
    std::string code;
    std::string message;
    bool operator==(const LifecycleFailure&) const = default;
};

struct GuestStateSnapshot {
    SemVer schema_version;
    std::uint64_t tick = 0;
    EventSchedule schedule;
    Sha256Digest state_digest;
    StructuredValue structured_state;
    std::vector<std::uint8_t> auxiliary_blob;
    bool operator==(const GuestStateSnapshot&) const = default;
};

struct ComponentDescriptor {
    std::string game_id;
    SemVer logic_version;
    SemVer state_schema_version;
    bool operator==(const ComponentDescriptor&) const = default;
};

// ---------------------------------------------------------------------------------------------
// Queue envelopes (WGQI / WGQO / WGQS)
// ---------------------------------------------------------------------------------------------

enum class QueueCommandKind : std::uint8_t {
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
};

std::string_view to_string(QueueCommandKind kind);

struct InitSessionCmd {
    std::string session_id;
    std::uint64_t initial_seed = 0;
    ExecutionProfile profile;
    StructuredValue params;
    bool operator==(const InitSessionCmd&) const = default;
};
struct LoadLogicCmd {
    Sha256Digest logic_digest;
    bool operator==(const LoadLogicCmd&) const = default;
};
struct LoadStaticDataCmd {
    std::string ns;
    SemVer schema_version;
    Sha256Digest content_digest;
    DataLoadMode mode = DataLoadMode::ReplaceAll;
    bool operator==(const LoadStaticDataCmd&) const = default;
};
struct RemoveStaticDataCmd {
    std::string ns;
    bool operator==(const RemoveStaticDataCmd&) const = default;
};
struct DomainCmd {
    std::optional<std::string> actor_id;
    std::string command_kind;
    StructuredValue payload;
    bool operator==(const DomainCmd&) const = default;
};
struct AdvanceClockCmd {
    bool operator==(const AdvanceClockCmd&) const = default;
};
struct UpgradeLogicCmd {
    Sha256Digest target_logic_digest;
    StructuredValue migration_params;
    bool operator==(const UpgradeLogicCmd&) const = default;
};
struct CreateSnapshotCmd {
    bool operator==(const CreateSnapshotCmd&) const = default;
};
struct RestoreSnapshotCmd {
    Sha256Digest snapshot_digest;
    bool operator==(const RestoreSnapshotCmd&) const = default;
};
struct AssertStateHashCmd {
    Sha256Digest expected_state_digest;
    bool operator==(const AssertStateHashCmd&) const = default;
};

// The alternatives are ordered by QueueCommandKind, so index() + 1 is the wire discriminant.
using QueueCommandPayload =
    std::variant<InitSessionCmd, LoadLogicCmd, LoadStaticDataCmd, RemoveStaticDataCmd, DomainCmd, AdvanceClockCmd,
                 UpgradeLogicCmd, CreateSnapshotCmd, RestoreSnapshotCmd, AssertStateHashCmd>;

inline QueueCommandKind command_kind_of(const QueueCommandPayload& payload) {
    return static_cast<QueueCommandKind>(payload.index() + 1);
}

struct CommandEnvelope {
    std::uint64_t sequence = 0;
    std::uint64_t logical_tick = 0;
    QueueCommandPayload command;
    bool operator==(const CommandEnvelope&) const = default;
};

struct ScheduledEventStep {
    std::uint64_t tick = 0;
    std::vector<DomainEvent> events;
    bool operator==(const ScheduledEventStep&) const = default;
};

enum class CanonicalTrapCode : std::uint8_t {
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
};

std::string_view to_string(CanonicalTrapCode code);

enum class OutcomeStatus : std::uint8_t { Applied = 1, DomainRejected = 2, LifecycleFault = 3, TrapFault = 4 };

std::string_view to_string(OutcomeStatus status);

struct ControlAckPayload {
    QueueCommandKind acknowledged_command = QueueCommandKind::InitSession;
    std::optional<ComponentDescriptor> component;
    std::optional<Sha256Digest> snapshot_digest;
    bool operator==(const ControlAckPayload&) const = default;
};
struct DomainAppliedPayload {
    StructuredValue response;
    std::vector<DomainEvent> events;
    bool operator==(const DomainAppliedPayload&) const = default;
};
struct DomainRejectedPayload {
    DomainRejection rejection;
    bool operator==(const DomainRejectedPayload&) const = default;
};
struct LifecycleFaultPayload {
    LifecycleFailure failure;
    std::uint64_t fault_tick = 0;
    bool operator==(const LifecycleFaultPayload&) const = default;
};
struct TrapFaultPayload {
    CanonicalTrapCode trap_code = CanonicalTrapCode::UnknownTrap;
    std::uint64_t fault_tick = 0;
    bool operator==(const TrapFaultPayload&) const = default;
};

// The alternatives are ordered by the wire ResponsePayloadKind (index() + 1).
using ResponsePayload = std::variant<ControlAckPayload, DomainAppliedPayload, DomainRejectedPayload,
                                     LifecycleFaultPayload, TrapFaultPayload>;

struct ResponseEnvelope {
    std::uint64_t sequence = 0;
    std::uint64_t logical_tick = 0;
    std::vector<ScheduledEventStep> scheduled_steps;
    OutcomeStatus status = OutcomeStatus::Applied;
    ResponsePayload payload;
    std::optional<std::uint64_t> next_event_tick;
    std::optional<Sha256Digest> post_state_digest;
    Sha256Digest rolling_transcript_digest;
    bool operator==(const ResponseEnvelope&) const = default;
};

struct StaticDataBindingEntry {
    std::string ns;
    SemVer schema_version;
    DataLoadMode mode = DataLoadMode::ReplaceAll;
    Sha256Digest content_digest;
    bool operator==(const StaticDataBindingEntry&) const = default;
};

struct SnapshotEnvelope {
    std::string session_id;
    std::uint64_t sequence = 0;
    std::uint64_t logical_tick = 0;
    std::optional<std::uint64_t> next_event_tick;
    ExecutionProfile execution_profile;
    Sha256Digest rolling_transcript_digest;
    Sha256Digest logic_digest;
    SemVer logic_version;
    std::vector<StaticDataBindingEntry> static_data_manifest;
    GuestStateSnapshot guest_snapshot;
    Sha256Digest snapshot_digest;
    bool operator==(const SnapshotEnvelope&) const = default;
};

enum class BundledArtifactKind : std::uint8_t { WasmComponent = 1, StaticDataValue = 2, Snapshot = 3 };

struct BundledArtifact {
    BundledArtifactKind kind = BundledArtifactKind::WasmComponent;
    Sha256Digest digest;
    std::vector<std::uint8_t> payload_bytes;
    bool operator==(const BundledArtifact&) const = default;
};

// Thrown by a sandbox instance when the guest traps or breaks the Canonical ABI.
class ComponentTrapError : public std::runtime_error {
public:
    ComponentTrapError(CanonicalTrapCode code, const std::string& message)
        : std::runtime_error(message), trap_code(code) {}
    CanonicalTrapCode trap_code;
};

} // namespace wgq
