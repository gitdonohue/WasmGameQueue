#include "wgq/protocol.hpp"

#include <algorithm>
#include <bit>
#include <charconv>
#include <cmath>
#include <format>

#include "wgq/sha256.hpp"

namespace wgq {

// --- Sha256Digest ------------------------------------------------------------------------------

namespace {

std::uint64_t read_u64_le(const std::uint8_t* p) {
    std::uint64_t v = 0;
    for (int i = 7; i >= 0; --i) v = (v << 8) | p[i];
    return v;
}

void write_u64_le(std::uint8_t* p, std::uint64_t v) {
    for (int i = 0; i < 8; ++i) p[i] = static_cast<std::uint8_t>(v >> (8 * i));
}

int decode_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    throw std::invalid_argument(std::format("Invalid hex character '{}'.", c));
}

} // namespace

Sha256Digest Sha256Digest::from_bytes(std::span<const std::uint8_t> bytes) {
    if (bytes.size() != kByteLength) {
        throw std::invalid_argument(
            std::format("SHA-256 digest must be exactly {} bytes, got {}.", kByteLength, bytes.size()));
    }
    return {read_u64_le(bytes.data()), read_u64_le(bytes.data() + 8), read_u64_le(bytes.data() + 16),
            read_u64_le(bytes.data() + 24)};
}

Sha256Digest Sha256Digest::compute(std::span<const std::uint8_t> data) {
    auto hash = Sha256::hash(data);
    return from_bytes(hash);
}

std::array<std::uint8_t, 32> Sha256Digest::to_bytes() const {
    std::array<std::uint8_t, 32> out{};
    write_u64_le(out.data(), w0);
    write_u64_le(out.data() + 8, w1);
    write_u64_le(out.data() + 16, w2);
    write_u64_le(out.data() + 24, w3);
    return out;
}

std::string Sha256Digest::to_hex() const {
    static constexpr char kHex[] = "0123456789abcdef";
    std::string out;
    out.reserve(64);
    for (std::uint8_t b : to_bytes()) {
        out.push_back(kHex[b >> 4]);
        out.push_back(kHex[b & 0x0f]);
    }
    return out;
}

Sha256Digest Sha256Digest::parse_hex(std::string_view hex) {
    if (hex.size() != 64) {
        throw std::invalid_argument(std::format("Expected 64 hex characters for SHA-256 digest, got {}.", hex.size()));
    }
    std::array<std::uint8_t, 32> bytes{};
    for (std::size_t i = 0; i < 32; ++i) {
        bytes[i] = static_cast<std::uint8_t>((decode_nibble(hex[i * 2]) << 4) | decode_nibble(hex[i * 2 + 1]));
    }
    return from_bytes(bytes);
}

// --- SemVer / EventSchedule / enums -----------------------------------------------------------

SemVer SemVer::parse(std::string_view text) {
    std::uint32_t parts[3] = {};
    std::size_t start = 0;
    for (int i = 0; i < 3; ++i) {
        std::size_t end = (i < 2) ? text.find('.', start) : text.size();
        if (end == std::string_view::npos || end == start) {
            throw std::invalid_argument(std::format("Invalid semantic version '{}'.", text));
        }
        auto piece = text.substr(start, end - start);
        auto [ptr, ec] = std::from_chars(piece.data(), piece.data() + piece.size(), parts[i]);
        if (ec != std::errc() || ptr != piece.data() + piece.size()) {
            throw std::invalid_argument(std::format("Invalid semantic version '{}'.", text));
        }
        start = end + 1;
    }
    return {parts[0], parts[1], parts[2]};
}

std::string SemVer::to_string() const { return std::format("{}.{}.{}", major, minor, patch); }

bool EventSchedule::try_resolve_target_tick(std::uint64_t current_tick, std::optional<std::uint64_t>& out) const {
    if (!scheduled) {
        out = std::nullopt;
        return true;
    }
    if (delta > UINT64_MAX - current_tick) return false;
    out = current_tick + delta;
    return true;
}

std::string_view to_string(DataLoadMode mode) { return mode == DataLoadMode::Overlay ? "overlay" : "replace-all"; }

DataLoadMode parse_data_load_mode(std::string_view text) {
    if (text == "replace-all") return DataLoadMode::ReplaceAll;
    if (text == "overlay") return DataLoadMode::Overlay;
    throw std::invalid_argument(std::format("Unknown DataLoadMode '{}'.", text));
}

std::string_view to_string(QueueCommandKind kind) {
    switch (kind) {
    case QueueCommandKind::InitSession: return "InitSession";
    case QueueCommandKind::LoadLogic: return "LoadLogic";
    case QueueCommandKind::LoadStaticData: return "LoadStaticData";
    case QueueCommandKind::RemoveStaticData: return "RemoveStaticData";
    case QueueCommandKind::DomainCommand: return "DomainCommand";
    case QueueCommandKind::AdvanceClock: return "AdvanceClock";
    case QueueCommandKind::UpgradeLogic: return "UpgradeLogic";
    case QueueCommandKind::CreateSnapshot: return "CreateSnapshot";
    case QueueCommandKind::RestoreSnapshot: return "RestoreSnapshot";
    case QueueCommandKind::AssertStateHash: return "AssertStateHash";
    }
    return "Unknown";
}

std::string_view to_string(CanonicalTrapCode code) {
    switch (code) {
    case CanonicalTrapCode::Unreachable: return "Unreachable";
    case CanonicalTrapCode::MemoryOutOfBounds: return "MemoryOutOfBounds";
    case CanonicalTrapCode::TableOutOfBounds: return "TableOutOfBounds";
    case CanonicalTrapCode::StackOverflow: return "StackOverflow";
    case CanonicalTrapCode::IntegerOverflow: return "IntegerOverflow";
    case CanonicalTrapCode::IntegerDivideByZero: return "IntegerDivideByZero";
    case CanonicalTrapCode::BadConversionToInteger: return "BadConversionToInteger";
    case CanonicalTrapCode::IndirectCallFailure: return "IndirectCallFailure";
    case CanonicalTrapCode::OutOfFuel: return "OutOfFuel";
    case CanonicalTrapCode::ComponentAbiViolation: return "ComponentAbiViolation";
    case CanonicalTrapCode::UnknownTrap: return "UnknownTrap";
    }
    return "UnknownTrap";
}

std::string_view to_string(OutcomeStatus status) {
    switch (status) {
    case OutcomeStatus::Applied: return "Applied";
    case OutcomeStatus::DomainRejected: return "DomainRejected";
    case OutcomeStatus::LifecycleFault: return "LifecycleFault";
    case OutcomeStatus::TrapFault: return "TrapFault";
    }
    return "Unknown";
}

// --- Floats ------------------------------------------------------------------------------------

std::uint32_t canonicalize_f32_bits(float value) {
    return std::isnan(value) ? kCanonicalQuietNanF32Bits : std::bit_cast<std::uint32_t>(value);
}

std::uint64_t canonicalize_f64_bits(double value) {
    return std::isnan(value) ? kCanonicalQuietNanF64Bits : std::bit_cast<std::uint64_t>(value);
}

// --- StructuredValue ---------------------------------------------------------------------------

StructuredValue StructuredValue::from_scalar(ScalarValue scalar) {
    StructuredValue v;
    v.nodes.push_back(ValueNode::of_scalar(std::move(scalar)));
    return v;
}

namespace {

std::optional<std::string> record_child_ref(std::uint32_t parent, std::uint32_t child, std::vector<std::uint32_t>& refs) {
    if (child <= parent) {
        return std::format("Topological order violation: node {} references child {} (must satisfy child > parent).",
                           parent, child);
    }
    if (child >= refs.size()) {
        return std::format("Out-of-bounds child reference: node {} references child {} (arena length {}).", parent,
                           child, refs.size());
    }
    if (++refs[child] > 1) {
        return std::format("Aliasing violation: node {} is referenced multiple times.", child);
    }
    return std::nullopt;
}

} // namespace

std::optional<std::string> StructuredValue::validate_canonical(std::uint32_t max_arena_nodes) const {
    if (nodes.empty()) return std::nullopt;
    if (nodes.size() > max_arena_nodes) {
        return std::format("StructuredValue node count {} exceeds maximum {}.", nodes.size(), max_arena_nodes);
    }

    std::vector<std::uint32_t> refs(nodes.size(), 0);
    refs[0] = 1;

    for (std::uint32_t i = 0; i < nodes.size(); ++i) {
        const ValueNode& node = nodes[i];
        switch (node.kind) {
        case ValueNode::Kind::Scalar: break;
        case ValueNode::Kind::Sequence:
            for (std::uint32_t child : node.sequence) {
                if (auto err = record_child_ref(i, child, refs)) return err;
            }
            break;
        case ValueNode::Kind::Mapping:
            for (std::size_t k = 0; k < node.mapping.size(); ++k) {
                const FieldEntry& entry = node.mapping[k];
                if (k > 0 && node.mapping[k - 1].key >= entry.key) {
                    return std::format(
                        "Mapping keys at node {} must be strictly sorted and unique in UTF-8 order ('{}' vs '{}').", i,
                        node.mapping[k - 1].key, entry.key);
                }
                if (auto err = record_child_ref(i, entry.node_index, refs)) return err;
            }
            break;
        case ValueNode::Kind::Tagged:
            if (node.tagged.payload_index) {
                if (auto err = record_child_ref(i, *node.tagged.payload_index, refs)) return err;
            }
            break;
        }
    }

    for (std::size_t i = 0; i < refs.size(); ++i) {
        if (refs[i] != 1) {
            return std::format("Canonical tree violation at node {}: expected reference count 1, actual {}.", i,
                               refs[i]);
        }
    }
    return std::nullopt;
}

std::optional<std::uint32_t> StructuredValue::get_field(std::uint32_t map_index, std::string_view key) const {
    if (map_index >= nodes.size() || nodes[map_index].kind != ValueNode::Kind::Mapping) return std::nullopt;
    const auto& entries = nodes[map_index].mapping;
    auto it = std::lower_bound(entries.begin(), entries.end(), key,
                               [](const FieldEntry& e, std::string_view k) { return std::string_view(e.key) < k; });
    if (it == entries.end() || it->key != key) return std::nullopt;
    return it->node_index;
}

namespace {

const ScalarValue* scalar_at(const StructuredValue& v, std::uint32_t index, ScalarValue::Kind kind) {
    if (index >= v.nodes.size()) return nullptr;
    const ValueNode& node = v.nodes[index];
    if (node.kind != ValueNode::Kind::Scalar || node.scalar.kind != kind) return nullptr;
    return &node.scalar;
}

} // namespace

std::optional<std::string_view> StructuredValue::str_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::Str)) return std::string_view(s->str);
    return std::nullopt;
}
std::optional<bool> StructuredValue::bool_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::Bool)) return s->bits != 0;
    return std::nullopt;
}
std::optional<std::int32_t> StructuredValue::s32_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::S32)) return static_cast<std::int32_t>(s->bits);
    return std::nullopt;
}
std::optional<std::int64_t> StructuredValue::s64_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::S64)) return static_cast<std::int64_t>(s->bits);
    return std::nullopt;
}
std::optional<std::uint32_t> StructuredValue::u32_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::U32)) return static_cast<std::uint32_t>(s->bits);
    return std::nullopt;
}
std::optional<std::uint64_t> StructuredValue::u64_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::U64)) return s->bits;
    return std::nullopt;
}
std::optional<double> StructuredValue::f64_at(std::uint32_t index) const {
    if (auto* s = scalar_at(*this, index, ScalarValue::Kind::F64)) return std::bit_cast<double>(s->bits);
    return std::nullopt;
}
const std::vector<std::uint32_t>* StructuredValue::seq_at(std::uint32_t index) const {
    if (index >= nodes.size() || nodes[index].kind != ValueNode::Kind::Sequence) return nullptr;
    return &nodes[index].sequence;
}

std::optional<std::string_view> StructuredValue::get_str(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? str_at(*f) : std::nullopt;
}
std::optional<bool> StructuredValue::get_bool(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? bool_at(*f) : std::nullopt;
}
std::optional<std::int32_t> StructuredValue::get_s32(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? s32_at(*f) : std::nullopt;
}
std::optional<std::uint32_t> StructuredValue::get_u32(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? u32_at(*f) : std::nullopt;
}
std::optional<std::uint64_t> StructuredValue::get_u64(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? u64_at(*f) : std::nullopt;
}
std::optional<double> StructuredValue::get_f64(std::uint32_t map_index, std::string_view key) const {
    auto f = get_field(map_index, key);
    return f ? f64_at(*f) : std::nullopt;
}

// --- ValueTree ---------------------------------------------------------------------------------

ValueTree ValueTree::scalar(ScalarValue v) {
    ValueTree t;
    t.scalar_ = std::move(v);
    return t;
}

ValueTree ValueTree::sequence(std::vector<ValueTree> items) {
    ValueTree t;
    t.kind_ = ValueNode::Kind::Sequence;
    t.children_ = std::move(items);
    return t;
}

ValueTree ValueTree::mapping(std::vector<std::pair<std::string, ValueTree>> entries) {
    std::stable_sort(entries.begin(), entries.end(), [](const auto& a, const auto& b) { return a.first < b.first; });
    ValueTree t;
    t.kind_ = ValueNode::Kind::Mapping;
    for (auto& [key, value] : entries) {
        t.keys_.push_back(std::move(key));
        t.children_.push_back(std::move(value));
    }
    return t;
}

ValueTree ValueTree::tagged(std::string tag, std::optional<ValueTree> payload) {
    ValueTree t;
    t.kind_ = ValueNode::Kind::Tagged;
    t.tag_ = std::move(tag);
    if (payload) {
        t.has_payload_ = true;
        t.children_.push_back(std::move(*payload));
    }
    return t;
}

std::uint32_t ValueTree::emit(std::vector<ValueNode>& out) const {
    std::uint32_t index = static_cast<std::uint32_t>(out.size());
    out.emplace_back();
    switch (kind_) {
    case ValueNode::Kind::Scalar: out[index] = ValueNode::of_scalar(scalar_); break;
    case ValueNode::Kind::Sequence: {
        std::vector<std::uint32_t> items;
        for (const auto& child : children_) items.push_back(child.emit(out));
        out[index] = ValueNode::of_sequence(std::move(items));
        break;
    }
    case ValueNode::Kind::Mapping: {
        std::vector<FieldEntry> fields;
        for (std::size_t i = 0; i < children_.size(); ++i) {
            fields.push_back({keys_[i], children_[i].emit(out)});
        }
        out[index] = ValueNode::of_mapping(std::move(fields));
        break;
    }
    case ValueNode::Kind::Tagged: {
        TaggedEntry entry{tag_, std::nullopt};
        if (has_payload_) entry.payload_index = children_[0].emit(out);
        out[index] = ValueNode::of_tagged(std::move(entry));
        break;
    }
    }
    return index;
}

StructuredValue ValueTree::build() const {
    StructuredValue value;
    emit(value.nodes);
    if (auto err = value.validate_canonical(65'536)) {
        throw std::logic_error("ValueTree must always build a canonical StructuredValue: " + *err);
    }
    return value;
}

} // namespace wgq
