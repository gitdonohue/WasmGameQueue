#pragma once

#include <cstdint>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

#include "wgq/protocol.hpp"

namespace wgq {

constexpr std::uint16_t kSpecVersion = 1;

class WireFormatError : public std::runtime_error {
public:
    using std::runtime_error::runtime_error;
};

// Deterministic little-endian writer shared by the canonical hasher and the wire codecs. It is
// bit-for-bit identical to the Rust and .NET writers.
class BinaryWriter {
public:
    const std::vector<std::uint8_t>& bytes() const { return buf_; }
    std::vector<std::uint8_t> take() { return std::move(buf_); }

    void write_raw(std::span<const std::uint8_t> bytes);
    void write_raw(std::string_view text);
    void write_u8(std::uint8_t v) { buf_.push_back(v); }
    void write_bool(bool v) { write_u8(v ? 1 : 0); }
    void write_u16(std::uint16_t v);
    void write_i32(std::int32_t v) { write_u32(static_cast<std::uint32_t>(v)); }
    void write_u32(std::uint32_t v);
    void write_i64(std::int64_t v) { write_u64(static_cast<std::uint64_t>(v)); }
    void write_u64(std::uint64_t v);
    void write_length_prefixed(std::span<const std::uint8_t> bytes);
    void write_str(std::string_view s);
    void write_optional_str(const std::optional<std::string>& s);
    void write_optional_u64(std::optional<std::uint64_t> v);
    void write_digest(const Sha256Digest& d);
    void write_optional_digest(const std::optional<Sha256Digest>& d);
    void write_semver(const SemVer& v);
    void write_event_schedule(const EventSchedule& s);
    void write_execution_profile(const ExecutionProfile& p);
    void write_structured_value(const StructuredValue& value);
    void write_domain_event(const DomainEvent& ev);
    void write_component_descriptor(const ComponentDescriptor& desc);
    void write_guest_state_snapshot(const GuestStateSnapshot& snap);
    void write_command_envelope(const CommandEnvelope& env);
    void write_response_body_without_transcript(const ResponseEnvelope& response);
    void write_snapshot_body_without_outer_digest(const SnapshotEnvelope& snapshot);

private:
    std::vector<std::uint8_t> buf_;
};

class BinaryReader {
public:
    explicit BinaryReader(std::span<const std::uint8_t> data) : data_(data) {}

    std::size_t remaining() const { return data_.size(); }

    std::span<const std::uint8_t> read_raw(std::size_t count);
    std::uint8_t read_u8() { return read_raw(1)[0]; }
    bool read_bool();
    std::uint16_t read_u16();
    std::int32_t read_i32() { return static_cast<std::int32_t>(read_u32()); }
    std::uint32_t read_u32();
    std::int64_t read_i64() { return static_cast<std::int64_t>(read_u64()); }
    std::uint64_t read_u64();
    std::vector<std::uint8_t> read_length_prefixed(std::size_t max_bytes);
    std::string read_string(std::size_t max_bytes = 4 * 1024 * 1024);
    std::optional<std::string> read_optional_string();
    std::optional<std::uint64_t> read_optional_u64();
    Sha256Digest read_digest();
    std::optional<Sha256Digest> read_optional_digest();
    SemVer read_semver();
    EventSchedule read_event_schedule();
    ExecutionProfile read_execution_profile();
    StructuredValue read_structured_value(std::uint32_t max_arena_nodes);
    DomainEvent read_domain_event(std::uint32_t max_arena_nodes);
    ComponentDescriptor read_component_descriptor();
    GuestStateSnapshot read_guest_state_snapshot(std::uint32_t max_arena_nodes);
    CommandEnvelope read_command_envelope(std::uint32_t max_arena_nodes);
    ResponseEnvelope read_response_envelope(std::uint32_t max_arena_nodes);

private:
    ScalarValue read_scalar();

    std::span<const std::uint8_t> data_;
};

struct DecodedCommandQueue {
    std::vector<BundledArtifact> bundled_artifacts;
    std::vector<CommandEnvelope> commands;
};

// Domain-separated SHA-256 hashing (docs/architecture.md 6.4).
struct CanonicalHasher {
    static Sha256Digest hash_wasm_bytes(std::span<const std::uint8_t> wasm_bytes);
    static Sha256Digest hash_structured_value(const StructuredValue& value);
    static Sha256Digest hash_command(const CommandEnvelope& command);
    static Sha256Digest hash_response_body(const ResponseEnvelope& response);
    static Sha256Digest advance_transcript_digest(const Sha256Digest& previous, const Sha256Digest& command_digest,
                                                  const Sha256Digest& response_body_digest);
    static Sha256Digest compute_snapshot_digest(const SnapshotEnvelope& snapshot);
};

// Canonical wire codecs for WGQI, WGQO, WGQS and bare structured-value (WGQV) payloads.
struct WireCodec {
    static std::vector<std::uint8_t> encode_command_queue(std::span<const CommandEnvelope> commands,
                                                          std::span<const BundledArtifact> bundled_artifacts = {});
    static DecodedCommandQueue decode_command_queue(std::span<const std::uint8_t> data, std::uint32_t max_arena_nodes);

    static std::vector<std::uint8_t> encode_response_queue(std::span<const ResponseEnvelope> responses);
    static std::vector<ResponseEnvelope> decode_response_queue(std::span<const std::uint8_t> data,
                                                               std::uint32_t max_arena_nodes);

    static std::vector<std::uint8_t> encode_snapshot(const SnapshotEnvelope& snapshot);
    static SnapshotEnvelope decode_snapshot(std::span<const std::uint8_t> data);

    static std::vector<std::uint8_t> encode_structured_value_payload(const StructuredValue& value);
    static StructuredValue decode_structured_value_payload(std::span<const std::uint8_t> bytes,
                                                           std::uint32_t max_arena_nodes);
};

} // namespace wgq
